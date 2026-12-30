//! Independent, bounded 2D stage scene and CPU preview renderer.
//! No SDL or fighting-runtime state is required. Coordinates are stage-local.
use crate::{
    catalog::{Def, Section, unquote},
    preview_disk::Pixels,
    scene::{Animation, Frame, SpriteId, StageBlend, animations},
    sprite_decode::dimensions,
    sprite_file::Id,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};

pub const SCENE_BYTES: usize = 16 * 1024 * 1024;
pub const BATTLE_STAGE_BYTES: usize = 32 * 1024 * 1024;
pub const BATTLE_SIZE: (u32, u32) = (320, 240);
const MAX_LAYERS: usize = 128;
const MAX_SPRITES: usize = 256;
const MAX_CONTROLLERS: usize = 256;
const MAX_ACTION_FRAMES: usize = 8192;
const MAX_WARNINGS: usize = 16;
type Pair = (f32, f32);

fn key<'a>(s: &'a Section, name: &str) -> Option<&'a str> {
    s.lines
        .iter()
        .rev()
        .filter_map(|(_, line)| line.split_once('='))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case(name))
        .map(|(_, v)| unquote(v))
}
fn number(s: &str) -> Option<f32> {
    s.trim()
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(-1_000_000., 1_000_000.))
}
fn scalar(v: Option<&str>, default: f32) -> f32 {
    v.and_then(number).unwrap_or(default)
}
fn vector(v: Option<&str>, default: Pair) -> Pair {
    let Some(v) = v else { return default };
    let mut parts = v.split(',');
    (
        parts.next().and_then(number).unwrap_or(default.0),
        parts.next().and_then(number).unwrap_or(default.1),
    )
}
fn ints(v: Option<&str>) -> Vec<i32> {
    v.into_iter()
        .flat_map(|v| v.split(','))
        .take(MAX_LAYERS)
        .filter_map(|v| v.trim().parse().ok())
        .collect()
}
fn integer(v: Option<&str>, default: i32) -> i32 {
    v.and_then(|v| v.trim().parse().ok()).unwrap_or(default)
}
fn sprite(v: Option<&str>) -> Option<Id> {
    let mut fields = v?.split(',');
    Some(Id(
        fields.next()?.trim().parse().ok()?,
        fields.next()?.trim().parse().ok()?,
    ))
}
fn sine(v: Option<&str>) -> [f32; 3] {
    let mut output = [0.; 3];
    for (i, part) in v.into_iter().flat_map(|v| v.split(',')).take(3).enumerate() {
        output[i] = number(part).unwrap_or(0.);
    }
    output
}
fn warn(warnings: &mut Vec<String>, warning: String) {
    if warnings.len() < MAX_WARNINGS {
        warnings.push(warning);
    }
}
fn oscillation(spec: [f32; 3], tick: u64) -> f32 {
    if spec[1] <= 0. {
        return 0.;
    }
    let phase = (tick as f64 % spec[1] as f64) / spec[1] as f64 + spec[2] as f64 / 360.;
    spec[0] * (phase * std::f64::consts::TAU).sin() as f32
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Source {
    Sprite(Id),
    Action(i32),
}
#[derive(Clone, Copy, Debug)]
struct Parallax {
    xscale: Pair,
    width: Option<Pair>,
    ystart: f32,
    ydelta: f32,
}
#[derive(Clone, Copy, Debug)]
struct Clip {
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    centered: bool,
}
#[derive(Debug)]
struct Layer {
    id: i32,
    source: Source,
    front: bool,
    start: Pair,
    delta: Pair,
    velocity: Pair,
    sine_x: [f32; 3],
    sine_y: [f32; 3],
    tile: (i32, i32),
    spacing: Pair,
    mask: bool,
    blend: StageBlend,
    parallax: Option<Parallax>,
    scale: Pair,
    clip: Option<Clip>,
    clip_delta: Pair,
    zoom_delta: f32,
    position_link: bool,
}
#[derive(Clone, Copy, Debug)]
enum ControlKind {
    PositionSet,
    PositionAdd,
    VelocitySet,
    VelocityAdd,
    Visible,
    Enable,
    Action,
    SineX,
    SineY,
}
#[derive(Debug)]
struct Controller {
    ids: Vec<i32>,
    kind: ControlKind,
    from: u64,
    to: u64,
    cycle: u64,
    x: Option<f32>,
    y: Option<f32>,
    value: i32,
    sine: [f32; 3],
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub x: f32,
    pub y: f32,
    pub zoom: f32,
}
pub struct StageDefinition {
    pub localcoord: Pair,
    pub camera: Camera,
    zoffset: f32,
    background: [u8; 3],
    hires: f32,
    layers: Vec<Layer>,
    actions: BTreeMap<i32, Animation>,
    controllers: Vec<Controller>,
    warnings: Vec<String>,
}
impl StageDefinition {
    pub fn parse(def: &Def) -> Self {
        let local = vector(def.get("stageinfo", "localcoord"), (320., 240.));
        let local = (local.0.clamp(64., 4096.), local.1.clamp(64., 4096.));
        let mut warnings = Vec::new();
        let camera = Camera {
            x: scalar(def.get("camera", "startx"), 0.),
            y: scalar(def.get("camera", "starty"), 0.),
            zoom: scalar(def.get("camera", "startzoom"), 1.).clamp(0.25, 4.),
        };
        let bg = ints(def.get("bgdef", "bgclearcolor"));
        let background =
            std::array::from_fn(|i| bg.get(i).copied().unwrap_or(0).clamp(0, 255) as u8);
        let hires = if integer(def.get("stageinfo", "hires"), 0) != 0 {
            0.5
        } else {
            1.
        };
        if hires != 1. {
            warn(
                &mut warnings,
                "Legacy hires rounding and custom scaling are approximate".into(),
            );
        }
        if def.get("stageinfo", "zoffsetlink").is_some() {
            warn(&mut warnings, "zoffsetlink is not yet simulated".into());
        }
        let mut layers = Vec::new();
        let mut controllers = Vec::new();
        let mut ctrl_ids = Vec::new();
        let mut ctrl_cycle = 0;
        for s in &def.sections {
            if s.name == "bgctrldef" || s.name.starts_with("bgctrldef ") {
                ctrl_ids = ints(key(s, "ctrlid"));
                ctrl_cycle = integer(key(s, "looptime"), 0).max(0) as u64;
                continue;
            }
            if s.name == "bgctrl" || s.name.starts_with("bgctrl ") {
                if controllers.len() >= MAX_CONTROLLERS {
                    warn(&mut warnings, "Controller limit reached".into());
                    continue;
                }
                let kind = match key(s, "type").unwrap_or("").to_ascii_lowercase().as_str() {
                    "posset" => ControlKind::PositionSet,
                    "posadd" => ControlKind::PositionAdd,
                    "velset" => ControlKind::VelocitySet,
                    "veladd" => ControlKind::VelocityAdd,
                    "visible" => ControlKind::Visible,
                    "enable" => ControlKind::Enable,
                    "anim" => ControlKind::Action,
                    "sinx" => ControlKind::SineX,
                    "siny" => ControlKind::SineY,
                    "null" | "" => continue,
                    other => {
                        warn(&mut warnings, format!("Unsupported BG controller {other}"));
                        continue;
                    }
                };
                let time = ints(key(s, "time"));
                let from = time.first().copied().unwrap_or(0).max(0) as u64;
                let to = time.get(1).copied().unwrap_or(from as i32).max(0) as u64;
                let cycle = time.get(2).map_or(ctrl_cycle, |v| (*v).max(0) as u64);
                let ids = key(s, "ctrlid").map_or_else(|| ctrl_ids.clone(), |v| ints(Some(v)));
                controllers.push(Controller {
                    ids,
                    kind,
                    from,
                    to: to.max(from),
                    cycle,
                    x: key(s, "x").and_then(number),
                    y: key(s, "y").and_then(number),
                    value: integer(key(s, "value"), 0),
                    sine: sine(key(s, "value")),
                });
                continue;
            }
            if s.name != "bg" && !s.name.starts_with("bg ") {
                continue;
            }
            if layers.len() >= MAX_LAYERS {
                warn(&mut warnings, "Layer limit reached".into());
                continue;
            }
            let kind = key(s, "type").unwrap_or("normal").to_ascii_lowercase();
            if kind == "dummy" {
                continue;
            }
            let is_anim = kind == "anim";
            if !matches!(kind.as_str(), "normal" | "anim" | "parallax") {
                warn(&mut warnings, format!("Unsupported BG type {kind}"));
                continue;
            }
            let source = if is_anim || key(s, "actionno").is_some() {
                key(s, "actionno")
                    .and_then(|v| v.parse().ok())
                    .map(Source::Action)
            } else {
                sprite(key(s, "spriteno")).map(Source::Sprite)
            };
            let Some(source) = source else {
                warn(&mut warnings, format!("{} has no sprite/action", s.name));
                continue;
            };
            let blend = match key(s, "trans")
                .unwrap_or("none")
                .to_ascii_lowercase()
                .as_str()
            {
                "add" => StageBlend::Add(256, 256),
                "add1" => StageBlend::Add(256, 128),
                "addalpha" => {
                    let v = vector(key(s, "alpha"), (256., 0.));
                    StageBlend::Add(v.0.clamp(0., 256.) as u16, v.1.clamp(0., 256.) as u16)
                }
                "sub" => StageBlend::Sub,
                "none" | "" => StageBlend::Normal,
                other => {
                    warn(&mut warnings, format!("Unsupported transparency {other}"));
                    StageBlend::Normal
                }
            };
            let parallax = (kind == "parallax").then(|| Parallax {
                xscale: vector(key(s, "xscale"), (1., 1.)),
                width: key(s, "width").map(|v| vector(Some(v), (1., 1.))),
                ystart: scalar(key(s, "yscalestart"), 100.) / 100.,
                ydelta: scalar(key(s, "yscaledelta"), 0.) / 100.,
            });
            let tile = ints(key(s, "tile"));
            let centered = key(s, "maskwindow").is_some();
            let clip = key(s, "maskwindow")
                .or_else(|| key(s, "window"))
                .and_then(|v| {
                    let nums: Vec<_> = v.split(',').take(4).map(number).collect::<Option<_>>()?;
                    Some(Clip {
                        x1: *nums.first()?,
                        y1: *nums.get(1)?,
                        x2: *nums.get(2)?,
                        y2: *nums.get(3)?,
                        centered,
                    })
                });
            let scale = vector(key(s, "scalestart"), (1., 1.));
            for k in ["scaledelta", "zoomscaledelta", "xangle", "yangle", "angle"] {
                if key(s, k).is_some() {
                    warn(&mut warnings, format!("{}: {k} is not simulated", s.name));
                }
            }
            layers.push(Layer {
                id: integer(key(s, "id"), 0),
                source,
                front: integer(key(s, "layerno"), 0) > 0,
                start: vector(key(s, "start"), (0., 0.)),
                delta: vector(key(s, "delta"), (1., 1.)),
                velocity: vector(key(s, "velocity"), (0., 0.)),
                sine_x: sine(key(s, "sin.x")),
                sine_y: sine(key(s, "sin.y")),
                tile: (
                    tile.first().copied().unwrap_or(0).clamp(0, 256),
                    tile.get(1).copied().unwrap_or(0).clamp(0, 256),
                ),
                spacing: vector(key(s, "tilespacing"), (0., 0.)),
                mask: integer(key(s, "mask"), i32::from(is_anim)) != 0,
                blend,
                parallax,
                scale,
                clip,
                clip_delta: vector(key(s, "windowdelta"), (0., 0.)),
                zoom_delta: scalar(key(s, "zoomdelta"), 1.).clamp(-4., 4.),
                position_link: integer(key(s, "positionlink"), 0) != 0,
            });
        }
        // Only keep actions reachable from layers or animation controllers.
        let mut needed: BTreeSet<_> = layers
            .iter()
            .filter_map(|l| match l.source {
                Source::Action(a) => Some(a),
                _ => None,
            })
            .collect();
        needed.extend(
            controllers
                .iter()
                .filter(|c| matches!(c.kind, ControlKind::Action))
                .map(|c| c.value),
        );
        let mut actions = animations(def);
        actions.retain(|k, _| needed.contains(k));
        let mut frames = 0;
        actions.retain(|_, a| {
            frames += a.frames.len();
            frames <= MAX_ACTION_FRAMES
        });
        if frames > MAX_ACTION_FRAMES {
            warn(&mut warnings, "Stage action frame limit reached".into());
        }
        for id in needed {
            if !actions.contains_key(&id) {
                warn(&mut warnings, format!("Missing action {id}"));
            }
        }
        Self {
            localcoord: local,
            camera,
            zoffset: scalar(def.get("stageinfo", "zoffset"), local.1),
            background,
            hires,
            layers,
            actions,
            controllers,
            warnings,
        }
    }
}

enum BitmapData {
    Indexed(Vec<u8>, Vec<[u8; 4]>),
    Rgba(Vec<u8>),
}
static NEXT_BITMAP_ID: AtomicU64 = AtomicU64::new(1);
pub struct Bitmap {
    pub palette_source: Option<crate::sprite_file::Id>,
    identity: u64,
    w: u32,
    h: u32,
    axis: (i16, i16),
    data: BitmapData,
}
impl Bitmap {
    pub fn indexed(
        w: u32,
        h: u32,
        axis: (i16, i16),
        indices: Vec<u8>,
        palette: Vec<[u8; 4]>,
    ) -> Result<Self, String> {
        if indices.len() != dimensions(w as usize, h as usize)? || palette.len() != 256 {
            return Err("Invalid indexed stage bitmap".into());
        }
        Ok(Self {
            palette_source: None,
            identity: NEXT_BITMAP_ID.fetch_add(1, Ordering::Relaxed),
            w,
            h,
            axis,
            data: BitmapData::Indexed(indices, palette),
        })
    }
    pub fn rgba(w: u32, h: u32, axis: (i16, i16), rgba: Vec<u8>) -> Result<Self, String> {
        if rgba.len() != dimensions(w as usize, h as usize)? * 4 {
            return Err("Invalid RGBA stage bitmap".into());
        }
        Ok(Self {
            palette_source: None,
            identity: NEXT_BITMAP_ID.fetch_add(1, Ordering::Relaxed),
            w,
            h,
            axis,
            data: BitmapData::Rgba(rgba),
        })
    }
    pub fn bytes(&self) -> usize {
        match &self.data {
            BitmapData::Indexed(p, c) => p.capacity() + c.capacity() * 4,
            BitmapData::Rgba(p) => p.capacity(),
        }
    }
    /// Unique identity even after an evicted allocation address is reused.
    pub fn cache_id(&self) -> u64 {
        self.identity
    }
    pub fn size(&self) -> (u32, u32) {
        (self.w, self.h)
    }
    pub fn axis(&self) -> (i16, i16) {
        self.axis
    }
    pub(crate) fn palette_index(&self, x: usize, y: usize) -> Option<u8> {
        match &self.data {
            BitmapData::Indexed(p, _) => Some(p[y * self.w as usize + x]),
            BitmapData::Rgba(_) => None,
        }
    }
    fn actor_pixel(&self, x: usize, y: usize, palette: Option<&[[u8; 4]]>) -> [u8; 4] {
        if let (Some(p), Some(i)) = (palette, self.palette_index(x, y)) {
            if let Some(color) = p.get(i as usize) {
                let mut c = *color;
                if i == 0 {
                    c[3] = 0;
                }
                return c;
            }
        }
        self.pixel(x, y, true)
    }
    /// Expand original pixels only when creating a native texture. Palette
    /// replacements and index-zero masking obey the CPU reader.
    pub fn native_rgba(&self, mask: bool, palette: Option<&[[u8; 4]]>) -> Vec<u8> {
        if let BitmapData::Rgba(pixels) = &self.data {
            return pixels.clone();
        }
        let mut rgba = Vec::with_capacity(self.w as usize * self.h as usize * 4);
        for y in 0..self.h as usize {
            for x in 0..self.w as usize {
                let c = if palette.is_some() {
                    self.actor_pixel(x, y, palette)
                } else {
                    self.pixel(x, y, mask)
                };
                rgba.extend_from_slice(&c);
            }
        }
        rgba
    }
    pub(crate) fn pixel(&self, x: usize, y: usize, mask: bool) -> [u8; 4] {
        let i = y * self.w as usize + x;
        match &self.data {
            BitmapData::Indexed(p, c) => {
                let ix = p[i] as usize;
                let mut col = c[ix];
                if ix == 0 {
                    col[3] = if mask { 0 } else { 255 };
                }
                col
            }
            BitmapData::Rgba(p) => p[i * 4..i * 4 + 4].try_into().unwrap(),
        }
    }
}

pub struct StageScene {
    definition: StageDefinition,
    sprites: BTreeMap<Id, Bitmap>,
    bytes: usize,
    warnings: Vec<String>,
    animated: bool,
    // Static prefix in painter order, cached only at the fixed preview camera.
    prefix: usize,
    battle_prefix: usize,
    preview_base: OnceLock<Pixels>,
}
impl StageScene {
    /// The caller owns the archive and can cancel between individual sprite reads.
    pub fn load(
        definition: StageDefinition,
        decode: impl FnMut(Id) -> Result<Bitmap, String>,
        cancelled: impl FnMut() -> bool,
    ) -> Result<Self, String> {
        Self::load_bounded(definition, decode, cancelled, SCENE_BYTES, MAX_SPRITES)
    }

    /// Match workbench permits a larger asset budget than a thumbnail scene.
    pub fn load_battle(
        definition: StageDefinition,
        decode: impl FnMut(Id) -> Result<Bitmap, String>,
        cancelled: impl FnMut() -> bool,
    ) -> Result<Self, String> {
        Self::load_bounded(definition, decode, cancelled, BATTLE_STAGE_BYTES, 512)
    }

    fn load_bounded(
        definition: StageDefinition,
        mut decode: impl FnMut(Id) -> Result<Bitmap, String>,
        mut cancelled: impl FnMut() -> bool,
        budget: usize,
        sprite_limit: usize,
    ) -> Result<Self, String> {
        let mut ids = BTreeSet::new();
        // Prioritize actual layer sprites ahead of secondary animation frames.
        let mut ordered = Vec::new();
        let mut add = |id| {
            if ids.insert(id) {
                ordered.push(id);
            }
        };
        for l in &definition.layers {
            match l.source {
                Source::Sprite(id) => add(id),
                Source::Action(a) => {
                    if let Some(f) = definition
                        .actions
                        .get(&a)
                        .and_then(|a| a.frames.iter().find_map(|f| f.sprite))
                    {
                        add(Id(f.0, f.1));
                    }
                }
            }
        }
        for action in definition.actions.values() {
            for f in &action.frames {
                if let Some(id) = f.sprite {
                    add(Id(id.0, id.1));
                }
            }
        }
        let mut warnings = definition.warnings.clone();
        let mut sprites = BTreeMap::new();
        let mut bytes = 0;
        if ordered.len() > sprite_limit {
            warn(&mut warnings, "Stage sprite count limit reached".into());
        }
        for id in ordered.into_iter().take(sprite_limit) {
            if cancelled() {
                return Err("Cancelled".into());
            }
            match decode(id) {
                Ok(bitmap) if bytes + bitmap.bytes() <= budget => {
                    bytes += bitmap.bytes();
                    sprites.insert(id, bitmap);
                }
                Ok(_) => warn(
                    &mut warnings,
                    format!("Stage decoded-pixel budget reached at {},{}", id.0, id.1),
                ),
                Err(e) => warn(&mut warnings, format!("Sprite {},{}: {e}", id.0, id.1)),
            }
        }
        if sprites.is_empty() {
            return Err(format!(
                "No compositable stage sprites: {}",
                warnings.first().map_or("empty stage", String::as_str)
            ));
        }
        let animated = !definition.controllers.is_empty()
            || definition.layers.iter().any(|l| {
                matches!(l.source, Source::Action(_))
                    || l.velocity != (0., 0.)
                    || l.sine_x[0] != 0.
                    || l.sine_y[0] != 0.
            });
        // A controller or an inherited moving parent makes a layer dynamic.
        // Only the leading static painter-order run is safe to flatten onto
        // the opaque background: later layers can depend on earlier blends.
        let mut dynamic = Vec::with_capacity(definition.layers.len());
        let mut parent_dynamic = false;
        for layer in &definition.layers {
            let moving = matches!(layer.source, Source::Action(_))
                || layer.velocity != (0., 0.)
                || layer.sine_x[0] != 0.
                || layer.sine_y[0] != 0.
                || (layer.position_link && parent_dynamic)
                || definition
                    .controllers
                    .iter()
                    .any(|c| c.ids.is_empty() || c.ids.contains(&-1) || c.ids.contains(&layer.id));
            dynamic.push(moving);
            parent_dynamic = moving;
        }
        let prefix = if animated {
            [false, true]
                .into_iter()
                .flat_map(|front| {
                    definition
                        .layers
                        .iter()
                        .enumerate()
                        .filter(move |(_, l)| l.front == front)
                        .map(|(i, _)| i)
                })
                .take_while(|&i| !dynamic[i])
                .count()
        } else {
            0
        };
        // Only backgrounds may be flattened before the fighter draw pass.
        // Even a completely static foreground must stay above the fighters.
        let battle_prefix = definition
            .layers
            .iter()
            .enumerate()
            .filter(|(_, l)| !l.front)
            .take_while(|(i, _)| !dynamic[*i])
            .count();
        Ok(Self {
            definition,
            sprites,
            bytes,
            warnings,
            animated,
            prefix,
            battle_prefix,
            preview_base: OnceLock::new(),
        })
    }
    pub fn bytes(&self) -> usize {
        // Account for the cached base even before it is populated.
        let (w, h) = self.preview_size((256, 192));
        self.bytes
            + if self.prefix != 0 {
                w as usize * h as usize * 4
            } else {
                0
            }
    }
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }
    pub fn animated(&self) -> bool {
        self.animated
    }
    pub fn layer_count(&self) -> usize {
        self.definition.layers.len()
    }
    pub fn sprite_count(&self) -> usize {
        self.sprites.len()
    }
    pub fn camera(&self) -> Camera {
        self.definition.camera
    }
    pub fn localcoord(&self) -> (f32, f32) {
        self.definition.localcoord
    }
    pub fn ground(&self) -> f32 {
        self.definition.zoffset
    }
    pub fn preview_size(&self, limit: (u32, u32)) -> (u32, u32) {
        let (w, h) = self.definition.localcoord;
        let s = (limit.0 as f32 / w).min(limit.1 as f32 / h);
        (
            (w * s).round().clamp(1., limit.0 as f32) as u32,
            (h * s).round().clamp(1., limit.1 as f32) as u32,
        )
    }
}
#[derive(Clone, Debug)]
struct LayerState {
    source: Source,
    position: Pair,
    velocity: Pair,
    sine_x: [f32; 3],
    sine_y: [f32; 3],
    visible: bool,
    enabled: bool,
    tick: u64,
}
/// Legacy 8.8 fixed-point color transform. Alpha is never modified.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ColorFx {
    pub add: [i32; 3],
    pub mul: [i32; 3],
    pub color: i32,
    pub invert: bool,
}
impl Default for ColorFx {
    fn default() -> Self {
        Self {
            add: [0; 3],
            mul: [256; 3],
            color: 256,
            invert: false,
        }
    }
}
impl ColorFx {
    pub fn apply(self, mut pixel: [u8; 4]) -> [u8; 4] {
        if self == Self::default() || pixel[3] == 0 {
            return pixel;
        }
        let gray =
            (5 * i32::from(pixel[0]) + 7 * i32::from(pixel[1]) + 4 * i32::from(pixel[2])) >> 4;
        let color = self.color.clamp(0, 256);
        for n in 0..3 {
            let mut v = (i32::from(pixel[n]) * color + gray * (256 - color)) >> 8;
            if self.invert {
                v = 255 - v;
            }
            v = v.saturating_add(self.add[n]);
            // Match the sprite palette conversion: clamp after the signed multiply.
            pixel[n] = ((i64::from(v) * i64::from(self.mul[n]) >> 8).clamp(0, 255)) as u8;
        }
        pixel
    }
}
pub struct StageInstance {
    pub brightness: u8,
    pub color_fx: ColorFx,
    pub all_fx: ColorFx,
    pub env_color: Option<([u8; 3], bool)>,
    pub shake_y: f32,
    pub cinematic_base: Option<Camera>,
    pub hidden_layers: [bool; 2],
    tick: u64,
    layers: Vec<LayerState>,
}
impl StageInstance {
    pub fn new(scene: &StageScene) -> Self {
        let mut s = Self {
            brightness: 255,
            color_fx: ColorFx::default(),
            all_fx: ColorFx::default(),
            env_color: None,
            shake_y: 0.,
            cinematic_base: None,
            hidden_layers: [false; 2],
            tick: 0,
            layers: scene
                .definition
                .layers
                .iter()
                .map(|l| LayerState {
                    source: l.source,
                    position: (0., 0.),
                    velocity: l.velocity,
                    sine_x: l.sine_x,
                    sine_y: l.sine_y,
                    visible: true,
                    enabled: true,
                    tick: 0,
                })
                .collect(),
        };
        s.controls(scene);
        s
    }
    pub fn tick(&self) -> u64 {
        self.tick
    }
    fn controls(&mut self, scene: &StageScene) {
        for c in &scene.definition.controllers {
            let tick = if c.cycle > 0 {
                self.tick % c.cycle
            } else {
                self.tick
            };
            if tick < c.from || tick > c.to {
                continue;
            }
            for (i, l) in self.layers.iter_mut().enumerate() {
                if !c.ids.is_empty()
                    && !c.ids.contains(&-1)
                    && !c.ids.contains(&scene.definition.layers[i].id)
                {
                    continue;
                }
                match c.kind {
                    ControlKind::PositionSet => {
                        if let Some(x) = c.x {
                            l.position.0 = x;
                        }
                        if let Some(y) = c.y {
                            l.position.1 = y;
                        }
                    }
                    ControlKind::PositionAdd => {
                        l.position.0 += c.x.unwrap_or(0.);
                        l.position.1 += c.y.unwrap_or(0.);
                    }
                    ControlKind::VelocitySet => {
                        if let Some(x) = c.x {
                            l.velocity.0 = x;
                        }
                        if let Some(y) = c.y {
                            l.velocity.1 = y;
                        }
                    }
                    ControlKind::VelocityAdd => {
                        l.velocity.0 += c.x.unwrap_or(0.);
                        l.velocity.1 += c.y.unwrap_or(0.);
                    }
                    ControlKind::Visible => l.visible = c.value != 0,
                    ControlKind::Enable => l.enabled = c.value != 0,
                    ControlKind::Action => {
                        if scene.definition.actions.contains_key(&c.value) {
                            l.source = Source::Action(c.value);
                            l.tick = 0;
                        }
                    }
                    ControlKind::SineX => l.sine_x = c.sine,
                    ControlKind::SineY => l.sine_y = c.sine,
                }
            }
        }
    }
    pub fn advance(&mut self, scene: &StageScene, ticks: u32) {
        for _ in 0..ticks.min(120) {
            self.tick = self.tick.saturating_add(1);
            for l in &mut self.layers {
                if l.enabled {
                    l.position.0 = (l.position.0 + l.velocity.0).clamp(-1e9, 1e9);
                    l.position.1 = (l.position.1 + l.velocity.1).clamp(-1e9, 1e9);
                    l.tick = l.tick.saturating_add(1);
                }
            }
            self.controls(scene);
        }
    }
}

fn blend(dst: &mut [u8], src: [u8; 4], mode: StageBlend) {
    let a = src[3] as i32;
    if a == 0 {
        return;
    }
    if a == 255 && mode == StageBlend::Normal {
        dst[..3].copy_from_slice(&src[..3]);
        return;
    }
    for i in 0..3 {
        let s = src[i] as i32;
        let d = dst[i] as i32;
        let v = match mode {
            StageBlend::Normal => (s * a + d * (255 - a) + 127) / 255,
            StageBlend::Add(sf, df) => {
                (s * a * sf as i32 + d * ((255 - a) * 256 + a * df as i32) + 32640) / 65280
            }
            StageBlend::Sub => d - (s * a + 127) / 255,
        };
        dst[i] = v.clamp(0, 255) as u8;
    }
}
/// Inverse mapping: a tiled layer costs at most one sample per output pixel,
/// even for tiny tile steps. Finite repeats extend right/down from the origin.
fn sample_axis(
    p: f32,
    origin: f32,
    scale: f32,
    size: u32,
    tile: i32,
    step: f32,
    flip: bool,
) -> Option<usize> {
    if scale <= 0. || !scale.is_finite() || !p.is_finite() || !origin.is_finite() {
        return None;
    }
    let mut local = (p - origin) / scale;
    if tile != 0 && step > 0. {
        if tile > 1 && (local < 0. || local >= step * tile as f32) {
            return None;
        }
        local = local.rem_euclid(step);
    }
    if local < 0. || local >= size as f32 {
        return None;
    }
    let index = local.floor() as usize;
    Some(if flip {
        size as usize - 1 - index
    } else {
        index
    })
}
fn tile_step(size: u32, spacing: f32, action: bool) -> f32 {
    if action {
        spacing.max(0.)
    } else {
        (size as f32 + spacing).max(0.)
    }
}

/// One actor draw from a native sprite, in stage-world coordinate units.
/// Positive facing is right. AIR offsets and the selected sprite axis remain
/// in character-local pixels, then pass through the same scale/camera as the stage.
#[derive(Clone, Copy)]
pub struct WorldSprite<'a> {
    pub brightness: u8,
    pub color_fx: ColorFx,
    pub all_fx: ColorFx,
    pub bitmap: &'a Bitmap,
    pub frame: Frame,
    pub position: (f32, f32),
    pub scale: (f32, f32),
    pub facing: i8,
    pub palette: Option<&'a [[u8; 4]]>,
    pub ontop: bool,
    pub angle: f32, // authored degrees, positive anticlockwise
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpriteProjection {
    pub origin: (f32, f32),
    pub rect: (f32, f32, f32, f32),
    pub flip_x: bool,
    pub flip_y: bool,
}

pub fn project_origin(
    local: (f32, f32),
    ground: f32,
    camera: Camera,
    position: (f32, f32),
) -> (f32, f32) {
    let zoom = camera.zoom.clamp(0.25, 4.);
    (
        local.0 * 0.5 + (position.0 - camera.x) * zoom,
        ground + (position.1 - camera.y) * zoom,
    )
}

impl WorldSprite<'_> {
    pub fn project(&self, local: (f32, f32), ground: f32, camera: Camera) -> SpriteProjection {
        let origin = project_origin(local, ground, camera, self.position);
        let zoom = camera.zoom.clamp(0.25, 4.);
        let sx = (self.scale.0.abs() * zoom).clamp(0.01, 64.);
        let sy = (self.scale.1.abs() * zoom).clamp(0.01, 64.);
        let b = self.bitmap;
        let facing_left = self.facing < 0;
        let flip_x = self.frame.flip_x ^ facing_left;
        let flip_y = self.frame.flip_y;
        let ax = if flip_x {
            b.w as f32 - b.axis.0 as f32
        } else {
            b.axis.0 as f32
        };
        let ay = if flip_y {
            b.h as f32 - b.axis.1 as f32
        } else {
            b.axis.1 as f32
        };
        let ox = self.frame.x as f32 * sx * if facing_left { -1. } else { 1. };
        let oy = self.frame.y as f32 * sy;
        SpriteProjection {
            origin,
            rect: (
                origin.0 + ox - ax * sx,
                origin.1 + oy - ay * sy,
                b.w as f32 * sx,
                b.h as f32 * sy,
            ),
            flip_x,
            flip_y,
        }
    }
}

fn rotation(actor: &WorldSprite<'_>, p: SpriteProjection) -> Option<[f32; 3]> {
    let angle = -actor.angle * f32::from(actor.facing);
    // The outer rotation is around the translated SFF axis, not the
    // character anchor. AIR offsets are already mirrored and scaled in rect.
    let b = actor.bitmap;
    let ax = if p.flip_x {
        b.w as f32 - b.axis.0 as f32
    } else {
        b.axis.0 as f32
    };
    let ay = if p.flip_y {
        b.h as f32 - b.axis.1 as f32
    } else {
        b.axis.1 as f32
    };
    let pivot = [
        p.rect.0 + ax * p.rect.2 / b.w.max(1) as f32,
        p.rect.1 + ay * p.rect.3 / b.h.max(1) as f32,
    ];
    (angle != 0. && angle.is_finite()).then_some([pivot[0], pivot[1], angle.to_radians()])
}
pub fn rotate_point(x: f32, y: f32, rotation: [f32; 3]) -> (f32, f32) {
    let [ox, oy, radians] = rotation;
    let (sin, cos) = radians.sin_cos();
    let (dx, dy) = (x - ox, y - oy);
    (ox + dx * cos - dy * sin, oy + dx * sin + dy * cos)
}
fn shade(mut pixel: [u8; 4], brightness: u8) -> [u8; 4] {
    if brightness != 255 {
        for c in &mut pixel[..3] {
            *c = ((u16::from(*c) * u16::from(brightness) + 127) / 255) as u8;
        }
    }
    pixel
}
fn actor_pixel(actor: &WorldSprite<'_>, x: usize, y: usize) -> [u8; 4] {
    actor.all_fx.apply(actor.color_fx.apply(shade(
        actor.bitmap.actor_pixel(x, y, actor.palette),
        actor.brightness,
    )))
}
fn stage_pixel(state: &StageInstance, pixel: [u8; 4]) -> [u8; 4] {
    state
        .all_fx
        .apply(state.color_fx.apply(shade(pixel, state.brightness)))
}
fn draw_world_sprite(
    output: &mut [u8],
    size: (u32, u32),
    local: (f32, f32),
    ground: f32,
    camera: Camera,
    actor: &WorldSprite<'_>,
) {
    let p = actor.project(local, ground, camera);
    let (x, y, dw, dh) = p.rect;
    if ![x, y, dw, dh].into_iter().all(f32::is_finite) || dw <= 0. || dh <= 0. {
        return;
    }
    let (w, h) = size;
    let (sx, sy) = (local.0 / w as f32, local.1 / h as f32);
    let (bw, bh) = actor.bitmap.size();
    let mode = actor.frame.stage_blend.unwrap_or(StageBlend::Normal);
    if let Some(rot) = rotation(actor, p) {
        // Clip the rotated bounding box, then inverse-map pixel centers.
        let corners = [(x, y), (x + dw, y), (x + dw, y + dh), (x, y + dh)]
            .map(|(x, y)| rotate_point(x, y, rot));
        let (mut minx, mut miny, mut maxx, mut maxy) = (
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        );
        for (x, y) in corners {
            minx = minx.min(x);
            maxx = maxx.max(x);
            miny = miny.min(y);
            maxy = maxy.max(y);
        }
        let x0 = (minx / sx).floor().clamp(0., w as f32) as usize;
        let x1 = (maxx / sx).ceil().clamp(0., w as f32) as usize;
        let y0 = (miny / sy).floor().clamp(0., h as f32) as usize;
        let y1 = (maxy / sy).ceil().clamp(0., h as f32) as usize;
        let (sin, cos) = (-rot[2]).sin_cos();
        for iy in y0..y1 {
            let dy = (iy as f32 + 0.5) * sy - rot[1];
            for ix in x0..x1 {
                let dx = (ix as f32 + 0.5) * sx - rot[0];
                let u = rot[0] + dx * cos - dy * sin;
                let v = rot[1] + dx * sin + dy * cos;
                let Some(src_x) = sample_axis(u, x, dw / bw as f32, bw, 0, 0., p.flip_x) else {
                    continue;
                };
                let Some(src_y) = sample_axis(v, y, dh / bh as f32, bh, 0, 0., p.flip_y) else {
                    continue;
                };
                let at = (iy * w as usize + ix) * 4;
                blend(
                    &mut output[at..at + 4],
                    actor_pixel(actor, src_x, src_y),
                    mode,
                );
            }
        }
        return;
    }
    let x0 = (x / sx).floor().clamp(0., w as f32) as usize;
    let x1 = ((x + dw) / sx).ceil().clamp(0., w as f32) as usize;
    let y0 = (y / sy).floor().clamp(0., h as f32) as usize;
    let y1 = ((y + dh) / sy).ceil().clamp(0., h as f32) as usize;
    let mut xs = [None; BATTLE_SIZE.0 as usize];
    for (ix, sample) in xs.iter_mut().enumerate().take(x1).skip(x0) {
        *sample = sample_axis(
            (ix as f32 + 0.5) * sx,
            x,
            dw / bw as f32,
            bw,
            0,
            0.,
            p.flip_x,
        );
    }
    for iy in y0..y1 {
        let Some(src_y) = sample_axis(
            (iy as f32 + 0.5) * sy,
            y,
            dh / bh as f32,
            bh,
            0,
            0.,
            p.flip_y,
        ) else {
            continue;
        };
        let row = &mut output[(iy * w as usize + x0) * 4..(iy * w as usize + x1) * 4];
        for (dst, ix) in row.chunks_exact_mut(4).zip(&xs[x0..x1]) {
            if let Some(src_x) = *ix {
                blend(dst, actor_pixel(actor, src_x, src_y), mode);
            }
        }
    }
}

#[derive(Clone, Copy)]
struct ProjectedLayer<'a> {
    order: usize,
    front: bool,
    bitmap: &'a Bitmap,
    px: f32,
    ax: f32,
    origin_y: f32,
    scale_x: f32,
    scale_y: f32,
    step_x: f32,
    step_y: f32,
    tile: (i32, i32),
    parallax: Option<Parallax>,
    flip_x: bool,
    flip_y: bool,
    mode: StageBlend,
    mask: bool,
    clip: Option<(f32, f32, f32, f32)>,
}
/// Native drawing commands never contain resampled pixels. Rectangles and UVs
/// are clipped together in stage-local coordinates; each group shares a texture.
pub const MAX_NATIVE_QUADS: usize = 16_384;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NativeQuad {
    pub rect: [f32; 4],             // left, top, right, bottom
    pub uv: [f32; 4],               // corresponding texture coordinates (may be reversed)
    pub rotation: Option<[f32; 3]>, // pivot and radians; renderer clips viewport
}
pub struct NativeDraw<'a> {
    pub brightness: u8,
    pub color_fx: ColorFx,
    pub bitmap: &'a Bitmap,
    pub palette: Option<&'a [[u8; 4]]>,
    pub mask: bool,
    pub mode: StageBlend,
    pub quads: Vec<NativeQuad>,
}
#[derive(Clone, Copy)]
struct AxisSpan {
    a: f32,
    b: f32,
    u: f32,
    v: f32,
}
/// Match the CPU inverse sampler: repeated tiles with negative spacing take
/// only the visible prefix of each tile, never blend an overlapping duplicate.
fn axis_spans(
    origin: f32,
    scale: f32,
    size: u32,
    tile: i32,
    step: f32,
    flip: bool,
    lo: f32,
    hi: f32,
    limit: usize,
) -> Result<Vec<AxisSpan>, String> {
    if ![origin, scale, step, lo, hi].iter().all(|v| v.is_finite()) || scale <= 0. || hi <= lo {
        return Ok(Vec::new());
    }
    let extent = size as f64 * scale as f64;
    let step = step as f64 * scale as f64;
    let origin = origin as f64;
    let (lo, hi) = (lo as f64, hi as f64);
    let repeat = tile != 0 && step > 0.;
    let (first, last, visible) = if repeat {
        let first = ((lo - origin) / step).floor();
        let last = ((hi - origin) / step).ceil() - 1.;
        let (first, last) = if tile > 1 {
            (first.max(0.), last.min((tile - 1) as f64))
        } else {
            (first, last)
        };
        (first, last, extent.min(step))
    } else {
        (0., 0., extent)
    };
    if last < first {
        return Ok(Vec::new());
    }
    let count = last - first + 1.;
    if count > limit as f64 || first.abs() > 1e14 || last.abs() > 1e14 {
        return Err("Native tile geometry budget exceeded".into());
    }
    let mut out = Vec::with_capacity(count as usize);
    for i in 0..count as usize {
        let start = origin
            + if repeat {
                (first + i as f64) * step
            } else {
                0.
            };
        let a = start.max(lo);
        let b = (start + visible).min(hi);
        if a >= b {
            continue;
        }
        let uv = |x: f64| {
            let u = ((x - start) / extent).clamp(0., 1.) as f32;
            if flip { 1. - u } else { u }
        };
        out.push(AxisSpan {
            a: a as f32,
            b: b as f32,
            u: uv(a),
            v: uv(b),
        });
    }
    Ok(out)
}
fn append_quads(
    quads: &mut Vec<NativeQuad>,
    xs: &[AxisSpan],
    ys: &[AxisSpan],
    remaining: usize,
) -> Result<(), String> {
    if xs
        .len()
        .saturating_mul(ys.len())
        .saturating_add(quads.len())
        > remaining
    {
        return Err("Native frame geometry budget exceeded".into());
    }
    for y in ys {
        for x in xs {
            quads.push(NativeQuad {
                rotation: None,
                rect: [x.a, y.a, x.b, y.b],
                uv: [x.u, y.u, x.v, y.v],
            });
        }
    }
    Ok(())
}
impl ProjectedLayer<'_> {
    fn native_quads(&self, local: Pair, remaining: usize) -> Result<Vec<NativeQuad>, String> {
        let (x0, y0, x1, y1) = self.clip.unwrap_or((0., 0., local.0, local.1));
        let (x0, y0, x1, y1) = (x0.max(0.), y0.max(0.), x1.min(local.0), y1.min(local.1));
        let b = self.bitmap;
        let xs = |scale: f32| {
            axis_spans(
                self.px - self.ax * scale,
                scale,
                b.w,
                self.tile.0,
                self.step_x,
                self.flip_x,
                x0,
                x1,
                remaining,
            )
        };
        let mut quads = Vec::new();
        let ys = axis_spans(
            self.origin_y,
            self.scale_y,
            b.h,
            if self.parallax.is_some() {
                0
            } else {
                self.tile.1
            },
            self.step_y,
            self.flip_y,
            y0,
            y1,
            remaining,
        )?;
        if let Some(p) = self.parallax {
            // Native texture scan strips. One strip per source row (clipped
            // to view); matches the row scale in the CPU reference renderer.
            // A maliciously wide repeated strip is bounded by remaining quads.
            let pair = p
                .width
                .map_or(p.xscale, |v| (v.0 / b.w as f32, v.1 / b.w as f32));
            for y in ys {
                let start = ((y.a - self.origin_y) / self.scale_y)
                    .floor()
                    .clamp(0., b.h as f32) as u32;
                let end = ((y.b - self.origin_y) / self.scale_y)
                    .ceil()
                    .clamp(0., b.h as f32) as u32;
                if end.saturating_sub(start) as usize > MAX_NATIVE_QUADS {
                    return Err("Native parallax strip limit exceeded".into());
                }
                for row in start..end {
                    let a = (self.origin_y + row as f32 * self.scale_y).max(y.a);
                    let e = (self.origin_y + (row + 1) as f32 * self.scale_y).min(y.b);
                    if e <= a {
                        continue;
                    }
                    let iy = if self.flip_y { b.h - 1 - row } else { row };
                    let t = iy as f32 / b.h.saturating_sub(1).max(1) as f32;
                    let scale = (self.scale_x * (pair.0 + (pair.1 - pair.0) * t)).clamp(0.01, 64.);
                    let uv = |p: f32| {
                        let v = ((p - self.origin_y) / (self.scale_y * b.h as f32)).clamp(0., 1.);
                        if self.flip_y { 1. - v } else { v }
                    };
                    let row = AxisSpan {
                        a,
                        b: e,
                        u: uv(a),
                        v: uv(e),
                    };
                    append_quads(&mut quads, &xs(scale)?, &[row], remaining)?;
                }
            }
        } else {
            append_quads(&mut quads, &xs(self.scale_x)?, &ys, remaining)?;
        }
        Ok(quads)
    }
}
impl StageScene {
    /// Back layers, actors, then front layers in the same order as CPU. GPU
    /// consumers scale these commands into the window, not a 320x240 bitmap.
    pub fn native_draws<'a>(
        &'a self,
        state: &StageInstance,
        camera: Camera,
        actors: &[WorldSprite<'a>],
    ) -> Result<Vec<NativeDraw<'a>>, String> {
        let projected = self.project_layers(state, camera)?;
        let local = self.localcoord();
        let mut remaining = MAX_NATIVE_QUADS;
        let mut out = Vec::new();
        for pass in 0..3 {
            let front = pass == 1;
            if pass != 0 {
                for actor in actors.iter().filter(|actor| actor.ontop == (pass == 2)) {
                    let p = actor.project(local, self.ground() + state.shake_y, camera);
                    let (x, y, w, h) = p.rect;
                    let (bw, bh) = actor.bitmap.size();
                    if let Some(rotation) = rotation(actor, p) {
                        if remaining == 0 {
                            return Err("Native quad budget exceeded".into());
                        }
                        if w > 0. && h > 0. {
                            let [u0, u1] = if p.flip_x { [1., 0.] } else { [0., 1.] };
                            let [v0, v1] = if p.flip_y { [1., 0.] } else { [0., 1.] };
                            out.push(NativeDraw {
                                bitmap: actor.bitmap,
                                brightness: actor.brightness,
                                color_fx: actor.color_fx,
                                palette: actor.palette,
                                mask: true,
                                mode: actor.frame.stage_blend.unwrap_or(StageBlend::Normal),
                                quads: vec![NativeQuad {
                                    rect: [x, y, x + w, y + h],
                                    uv: [u0, v0, u1, v1],
                                    rotation: Some(rotation),
                                }],
                            });
                            remaining -= 1;
                        }
                        continue;
                    }
                    let xs = axis_spans(
                        x,
                        w / bw as f32,
                        bw,
                        0,
                        0.,
                        p.flip_x,
                        0.,
                        local.0,
                        remaining,
                    )?;
                    let ys = axis_spans(
                        y,
                        h / bh as f32,
                        bh,
                        0,
                        0.,
                        p.flip_y,
                        0.,
                        local.1,
                        remaining,
                    )?;
                    let mut quads = Vec::new();
                    append_quads(&mut quads, &xs, &ys, remaining)?;
                    remaining -= quads.len();
                    if !quads.is_empty() {
                        out.push(NativeDraw {
                            bitmap: actor.bitmap,
                            brightness: actor.brightness,
                            color_fx: actor.color_fx,
                            palette: actor.palette,
                            mask: true,
                            mode: actor.frame.stage_blend.unwrap_or(StageBlend::Normal),
                            quads,
                        });
                    }
                }
            }
            for layer in projected.iter().filter(|l| pass != 2 && l.front == front) {
                let quads = layer.native_quads(local, remaining)?;
                remaining -= quads.len();
                if !quads.is_empty() {
                    out.push(NativeDraw {
                        bitmap: layer.bitmap,
                        brightness: state.brightness,
                        color_fx: state.color_fx,
                        palette: None,
                        mask: layer.mask,
                        mode: layer.mode,
                        quads,
                    });
                }
            }
        }
        Ok(out)
    }
}

/// Independent match framebuffer cache. Camera changes invalidate only the
/// flattened static background, not the stage's sprite data or animation.
pub struct BattleSurface<S: std::borrow::Borrow<StageScene>> {
    scene: S,
    camera: Option<Camera>,
    brightness: u8,
    effect_key: (
        ColorFx,
        ColorFx,
        Option<([u8; 3], bool)>,
        f32,
        Option<Camera>,
        [bool; 2],
    ),
    base: Option<Pixels>,
}
impl<S: std::borrow::Borrow<StageScene>> BattleSurface<S> {
    pub fn new(scene: S) -> Self {
        Self {
            scene,
            camera: None,
            brightness: 255,
            effect_key: (
                ColorFx::default(),
                ColorFx::default(),
                None,
                0.,
                None,
                [false; 2],
            ),
            base: None,
        }
    }
    pub fn render(
        &mut self,
        state: &StageInstance,
        camera: Camera,
        actors: &[WorldSprite<'_>],
    ) -> Result<Pixels, String> {
        let scene = self.scene.borrow();
        let (w, h) = scene.preview_size(BATTLE_SIZE);
        let effects = (
            state.color_fx,
            state.all_fx,
            state.env_color,
            state.shake_y,
            state.cinematic_base,
            state.hidden_layers,
        );
        if self.camera != Some(camera)
            || self.brightness != state.brightness
            || self.effect_key != effects
        {
            self.effect_key = effects;
            self.base = None;
            self.camera = Some(camera);
            self.brightness = state.brightness;
        }
        if scene.battle_prefix > 0 && self.base.is_none() {
            self.base = Some(scene.render_range(
                state,
                camera,
                w,
                h,
                0..scene.battle_prefix,
                None,
                None,
            )?);
        }
        scene.render_range(
            state,
            camera,
            w,
            h,
            scene.battle_prefix..usize::MAX,
            self.base.as_ref(),
            Some(actors),
        )
    }
}

impl StageScene {
    fn project_layers(
        &self,
        state: &StageInstance,
        camera: Camera,
    ) -> Result<Vec<ProjectedLayer<'_>>, String> {
        if state.layers.len() != self.definition.layers.len() {
            return Err("Stage instance mismatch".into());
        }
        if !camera.x.is_finite() || !camera.y.is_finite() || !camera.zoom.is_finite() {
            return Err("Invalid stage camera".into());
        }
        let d = &self.definition;
        let lw = d.localcoord.0;
        let base = state.cinematic_base.unwrap_or(camera);
        let factor = camera.zoom / base.zoom.max(0.001);
        let transform_x =
            |x: f32| lw * 0.5 + (x - lw * 0.5) * factor - (camera.x - base.x) * camera.zoom;
        let transform_y = |y: f32| {
            d.zoffset + (y - d.zoffset) * factor - (camera.y - base.y) * camera.zoom + state.shake_y
        };
        let camera = base;
        let mut inherited = Vec::with_capacity(d.layers.len());
        let mut parent = (0., 0.);
        for (l, s) in d.layers.iter().zip(&state.layers) {
            let own = (
                l.start.0 + s.position.0 + oscillation(s.sine_x, s.tick),
                l.start.1 + s.position.1 + oscillation(s.sine_y, s.tick),
            );
            let pos = if l.position_link {
                (own.0 + parent.0, own.1 + parent.1)
            } else {
                own
            };
            inherited.push(pos);
            parent = pos;
        }
        let mut order = 0;
        let mut projected = Vec::with_capacity(d.layers.len());
        for front in [false, true] {
            for (i, (l, s)) in d.layers.iter().zip(&state.layers).enumerate() {
                if l.front != front {
                    continue;
                }
                let current = order;
                order += 1;
                if state.hidden_layers[usize::from(front)] {
                    continue;
                }
                if !s.visible || !s.enabled {
                    continue;
                }
                let frame = match s.source {
                    Source::Sprite(id) => Frame {
                        sprite: Some(SpriteId(id.0, id.1)),
                        x: 0,
                        y: 0,
                        duration: -1,
                        flip_x: false,
                        flip_y: false,
                        blend: None,
                        stage_blend: None,
                    },
                    Source::Action(a) => {
                        let Some(action) = d.actions.get(&a) else {
                            continue;
                        };
                        *action.frame_at(s.tick)
                    }
                };
                let Some(id) = frame.sprite else {
                    continue;
                };
                let Some(b) = self.sprites.get(&Id(id.0, id.1)) else {
                    continue;
                };
                let pos = inherited[i];
                let zoom = (1. + (camera.zoom.clamp(0.25, 4.) - 1.) * l.zoom_delta).clamp(0.05, 8.);
                // Legacy hires backgrounds have twice the pixel density of the
                // logical stage. Camera-relative BG deltas are in those same
                // background units, not in fighter/world units. In particular
                // a hires floor with delta=2 must track a fighter (delta=1).
                let bg_x = (pos.0 + frame.x as f32 - camera.x * l.delta.0) * d.hires;
                let bg_y = (pos.1 + frame.y as f32 - camera.y * l.delta.1) * d.hires;
                let px = transform_x(lw * 0.5 + bg_x * zoom);
                let py = transform_y(d.zoffset + (bg_y - d.zoffset) * zoom);
                let scale_x = (l.scale.0.abs() * d.hires * zoom * factor).clamp(0.01, 64.);
                let mut scale_y = (l.scale.1.abs() * d.hires * zoom * factor).clamp(0.01, 64.);
                if let Some(p) = l.parallax {
                    scale_y = (scale_y * (p.ystart + camera.y * p.ydelta)).clamp(0.01, 64.);
                }
                let ax = if frame.flip_x {
                    b.w as f32 - b.axis.0 as f32
                } else {
                    b.axis.0 as f32
                };
                let ay = if frame.flip_y {
                    b.h as f32 - b.axis.1 as f32
                } else {
                    b.axis.1 as f32
                };
                let origin_y = py - ay * scale_y;
                let action = matches!(s.source, Source::Action(_));
                let step_x = tile_step(b.w, l.spacing.0, action);
                let step_y = tile_step(b.h, l.spacing.1, action);
                let mode = frame.stage_blend.unwrap_or(l.blend);
                let mask = l.mask || !matches!(mode, StageBlend::Normal);
                let clip = l.clip.map(|c| {
                    let cx = if c.centered { lw * 0.5 } else { 0. };
                    let dx = cx - camera.x * l.clip_delta.0 * d.hires;
                    let dy = -camera.y * l.clip_delta.1 * d.hires;
                    (
                        transform_x(c.x1 * d.hires + dx),
                        transform_y(c.y1 * d.hires + dy),
                        transform_x((c.x2 + 1.) * d.hires + dx),
                        transform_y((c.y2 + 1.) * d.hires + dy),
                    )
                });
                projected.push(ProjectedLayer {
                    order: current,
                    front,
                    bitmap: b,
                    px,
                    ax,
                    origin_y,
                    scale_x,
                    scale_y,
                    step_x,
                    step_y,
                    tile: l.tile,
                    parallax: l.parallax,
                    flip_x: frame.flip_x,
                    flip_y: frame.flip_y,
                    mode,
                    mask,
                    clip,
                });
            }
        }
        Ok(projected)
    }
    pub fn battle_clear(&self, state: &StageInstance) -> [u8; 3] {
        if state.hidden_layers[0] {
            return [0; 3];
        }
        let [r, g, b] = self.background();
        let [r, g, b, _] = stage_pixel(state, [r, g, b, 255]);
        [r, g, b]
    }
    pub fn background(&self) -> [u8; 3] {
        self.definition.background
    }
    /// Render at a bounded preview size. No full-size stage framebuffer or GPU
    /// context is allocated; the output is opaque RGBA in painter's order.
    pub fn render(
        &self,
        state: &StageInstance,
        camera: Camera,
        w: u32,
        h: u32,
    ) -> Result<Pixels, String> {
        if w == 0 || h == 0 || w > 256 || h > 192 {
            return Err("Stage preview dimensions exceed bounds".into());
        }
        self.render_range(state, camera, w, h, 0..usize::MAX, None, None)
    }

    fn render_range(
        &self,
        state: &StageInstance,
        camera: Camera,
        w: u32,
        h: u32,
        range: std::ops::Range<usize>,
        base: Option<&Pixels>,
        actors: Option<&[WorldSprite<'_>]>,
    ) -> Result<Pixels, String> {
        if w == 0 || h == 0 || w > BATTLE_SIZE.0 || h > BATTLE_SIZE.1 {
            return Err("Stage framebuffer dimensions exceed bounds".into());
        }
        if state.layers.len() != self.definition.layers.len() {
            return Err("Stage instance mismatch".into());
        }
        if !camera.x.is_finite() || !camera.y.is_finite() || !camera.zoom.is_finite() {
            return Err("Invalid stage camera".into());
        }
        let d = &self.definition;
        let mut rgba = if let Some(base) = base {
            base.rgba.clone()
        } else {
            let bg = state
                .env_color
                .map(|(color, _)| color)
                .unwrap_or(d.background);
            let pixel = [bg[0], bg[1], bg[2], 255];
            let pixel = if state.env_color.is_some() {
                pixel
            } else if state.hidden_layers[0] {
                [0, 0, 0, 255]
            } else {
                stage_pixel(state, pixel)
            };
            pixel.repeat(w as usize * h as usize)
        };
        let (lw, lh) = d.localcoord;
        let (sx, sy) = (lw / w as f32, lh / h as f32);
        let projected = if state.env_color.is_some() {
            Vec::new()
        } else {
            self.project_layers(state, camera)?
        };
        let hide_actors = state.env_color.is_some_and(|(_, under)| !under);
        for pass in 0..3 {
            let front = pass == 1;
            if pass != 0 {
                if let Some(actors) = actors.filter(|_| !hide_actors) {
                    for actor in actors.iter().filter(|actor| actor.ontop == (pass == 2)) {
                        draw_world_sprite(
                            &mut rgba,
                            (w, h),
                            d.localcoord,
                            d.zoffset + state.shake_y,
                            camera,
                            actor,
                        );
                    }
                }
            }
            for layer in projected
                .iter()
                .filter(|l| pass != 2 && l.front == front && range.contains(&l.order))
            {
                let ProjectedLayer {
                    bitmap: b,
                    px,
                    ax,
                    origin_y,
                    scale_x,
                    scale_y,
                    step_x,
                    step_y,
                    tile,
                    parallax,
                    flip_x,
                    flip_y,
                    mode,
                    mask,
                    clip,
                    ..
                } = *layer;
                let x_samples = |row_scale: f32| {
                    let origin_x = px - ax * row_scale;
                    let mut samples = [None; BATTLE_SIZE.0 as usize];
                    for (x, out) in samples.iter_mut().enumerate().take(w as usize) {
                        let wx = (x as f32 + 0.5) * sx;
                        if clip.is_some_and(|c| wx < c.0 || wx >= c.2) {
                            continue;
                        }
                        *out = sample_axis(wx, origin_x, row_scale, b.w, tile.0, step_x, flip_x);
                    }
                    samples
                };
                let flat_samples = parallax.is_none().then(|| x_samples(scale_x));
                for y in 0..h {
                    let wy = (y as f32 + 0.5) * sy;
                    if clip.is_some_and(|c| wy < c.1 || wy >= c.3) {
                        continue;
                    }
                    let Some(iy) = sample_axis(
                        wy,
                        origin_y,
                        scale_y,
                        b.h,
                        if parallax.is_some() { 0 } else { tile.1 },
                        step_y,
                        flip_y,
                    ) else {
                        continue;
                    };
                    let mut row_scale = scale_x;
                    if let Some(p) = parallax {
                        let t = iy as f32 / (b.h.saturating_sub(1).max(1)) as f32;
                        let pair = p
                            .width
                            .map_or(p.xscale, |v| (v.0 / b.w as f32, v.1 / b.w as f32));
                        row_scale = (scale_x * (pair.0 + (pair.1 - pair.0) * t)).clamp(0.01, 64.);
                    }
                    let varying;
                    let samples = if let Some(ref flat) = flat_samples {
                        flat
                    } else {
                        varying = x_samples(row_scale);
                        &varying
                    };
                    let row =
                        &mut rgba[y as usize * w as usize * 4..(y as usize + 1) * w as usize * 4];
                    for (dst, ix) in row.chunks_exact_mut(4).zip(samples.iter()) {
                        if let Some(ix) = ix {
                            blend(dst, stage_pixel(state, b.pixel(*ix, iy, mask)), mode);
                        }
                    }
                }
            }
        }
        Ok(Pixels {
            width: w,
            height: h,
            rgba,
        })
    }
    pub fn preview(&self, state: &StageInstance) -> Result<Pixels, String> {
        let (w, h) = self.preview_size((256, 192));
        if self.prefix == 0 {
            return self.render(state, self.camera(), w, h);
        }
        // First caller is the stage loader, not the UI. Fall back to the full
        // rendering path if a base ever fails to initialize.
        let base = if let Some(base) = self.preview_base.get() {
            base
        } else {
            let base = self.render_range(state, self.camera(), w, h, 0..self.prefix, None, None)?;
            self.preview_base.get_or_init(|| base)
        };
        self.render_range(
            state,
            self.camera(),
            w,
            h,
            self.prefix..usize::MAX,
            Some(base),
            None,
        )
    }
}
