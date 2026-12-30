//! Platform-independent battle drawing foundation. This is a deterministic
//! visual workbench, not the combat simulation or a CNS interpreter.
use crate::{
    catalog::Def,
    palette::PaletteBank,
    scene::{Animation, Frame},
    sprite_file::Id,
    stage_scene::{Bitmap, Camera, StageInstance, StageScene, WorldSprite},
};
use std::collections::{BTreeMap, BTreeSet};

pub const FIGHTER_BYTES: usize = 16 * 1024 * 1024;
const MAX_IDLE_SPRITES: usize = 256;
const MAX_IDLE_FRAMES: usize = 4096;
fn finite(value: Option<&str>, default: f32) -> f32 {
    value
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(-100000., 100000.))
        .unwrap_or(default)
}
#[derive(Clone, Copy, Debug)]
pub struct FighterGeometry {
    pub local_width: f32,
    pub scale: (f32, f32),
}
impl FighterGeometry {
    pub fn parse(def: &Def, constants: Option<&Def>) -> Self {
        let width = def
            .get("info", "localcoord")
            .and_then(|s| s.split(',').next());
        let scale = |key| {
            finite(constants.and_then(|c| c.get("size", key)), 1.)
                .abs()
                .clamp(0.01, 16.)
        };
        Self {
            local_width: finite(width, 320.).clamp(64., 4096.),
            scale: (scale("xscale"), scale("yscale")),
        }
    }
    pub fn stage_scale(self, stage_width: f32) -> (f32, f32) {
        let factor = stage_width / self.local_width;
        (self.scale.0 * factor, self.scale.1 * factor)
    }
}
/// Shared fightfx artwork, decoded on the battle asset worker. A single
/// bounded sprite table is reused by both players, regardless of palette.
pub struct FightFx {
    pub actions: std::sync::Arc<BTreeMap<i32, Animation>>,
    sprites: BTreeMap<Id, Bitmap>,
    pub bytes: usize,
    pub scale: f32,
    pub local_width: f32,
}
impl FightFx {
    pub fn load(
        mut actions: BTreeMap<i32, Animation>,
        preferred: impl IntoIterator<Item = i32>,
        scale: f32,
        local_width: f32,
        mut decode: impl FnMut(Id) -> Result<Bitmap, String>,
        cancel: &impl Fn() -> bool,
    ) -> Self {
        const BYTES: usize = 16 * 1024 * 1024;
        const MAX_SPRITES: usize = 512;
        const MAX_ACTIONS: usize = 256;
        let mut seen = BTreeSet::new();
        let ids: Vec<_> = preferred
            .into_iter()
            .chain([2, 40])
            .chain(actions.keys().copied())
            .filter(|id| seen.insert(*id))
            .collect();
        let mut sprites = BTreeMap::new();
        let mut ready = BTreeMap::new();
        let mut bytes = 0usize;
        let mut attempts = 0;
        for id in ids {
            if cancel() || attempts >= MAX_SPRITES || ready.len() >= MAX_ACTIONS {
                break;
            }
            let Some(action) = actions.remove(&id) else {
                continue;
            };
            if action.frames.len() > MAX_IDLE_FRAMES {
                continue;
            }
            let needed: BTreeSet<_> = action
                .frames
                .iter()
                .filter(|f| f.duration != 0)
                .filter_map(|f| f.sprite.map(|s| Id(s.0, s.1)))
                .filter(|id| !sprites.contains_key(id))
                .collect();
            if needed.len() + sprites.len() > MAX_SPRITES {
                continue;
            }
            let mut pending = BTreeMap::new();
            let mut cost = 0usize;
            let mut complete = true;
            for id in needed {
                if cancel() || attempts >= MAX_SPRITES {
                    complete = false;
                    break;
                }
                attempts += 1;
                let Ok(bitmap) = decode(id) else {
                    complete = false;
                    break;
                };
                cost = cost.saturating_add(bitmap.bytes());
                if bytes.saturating_add(cost) > BYTES {
                    complete = false;
                    break;
                }
                pending.insert(id, bitmap);
            }
            if complete {
                bytes += cost;
                sprites.append(&mut pending);
                ready.insert(id, action);
            }
        }
        Self {
            actions: std::sync::Arc::new(ready),
            sprites,
            bytes,
            scale,
            local_width,
        }
    }
    pub fn pose(
        &self,
        spark: &crate::state_runtime::HitSpark,
        stage_width: f32,
    ) -> Option<WorldSprite<'_>> {
        self.action_pose(
            spark.reference.action,
            spark.elapsed,
            stage_width,
            (spark.position[0] as f32, spark.position[1] as f32),
            spark.facing,
        )
    }
    pub fn action_pose(
        &self,
        action: i32,
        tick: u64,
        stage_width: f32,
        position: (f32, f32),
        facing: i8,
    ) -> Option<WorldSprite<'_>> {
        let frame = *self.actions.get(&action)?.frame_at(tick);
        if frame.duration == 0 {
            return None;
        }
        let id = frame.sprite?;
        let factor = stage_width / self.local_width * self.scale;
        Some(WorldSprite {
            brightness: 255,
            color_fx: Default::default(),
            all_fx: Default::default(),
            bitmap: self.sprites.get(&Id(id.0, id.1))?,
            frame,
            position,
            scale: (factor, factor),
            facing,
            palette: None,
            ontop: true,
            angle: 0.,
        })
    }
}

struct RawSprite {
    bitmap: Bitmap,
    recolor: bool,
}
/// Raw idle timeline and source pixels, shared by both sides of a mirror match.
pub struct Stance {
    pub action: i32,
    timeline: Animation,
    sprites: BTreeMap<Id, RawSprite>,
    bytes: usize,
}
impl Stance {
    pub fn load(
        action: i32,
        timeline: Animation,
        mut decode: impl FnMut(Id) -> Result<(Bitmap, bool), String>,
        mut cancel: impl FnMut() -> bool,
    ) -> Result<Self, String> {
        if timeline.frames.len() > MAX_IDLE_FRAMES {
            return Err("Idle timeline exceeds battle frame budget".into());
        }
        let ids: BTreeSet<_> = timeline
            .frames
            .iter()
            .filter(|f| f.duration != 0)
            .filter_map(|f| f.sprite.map(|s| Id(s.0, s.1)))
            .collect();
        if ids.is_empty() || ids.len() > MAX_IDLE_SPRITES {
            return Err("No usable idle sprites or battle sprite count limit exceeded".into());
        }
        let mut sprites = BTreeMap::new();
        let mut bytes = 0;
        for id in ids {
            if cancel() {
                return Err("Cancelled".into());
            }
            let (bitmap, recolor) =
                decode(id).map_err(|e| format!("Idle sprite {},{}: {e}", id.0, id.1))?;
            bytes += bitmap.bytes();
            if bytes > FIGHTER_BYTES {
                return Err("Battle idle sprite memory limit exceeded".into());
            }
            sprites.insert(id, RawSprite { bitmap, recolor });
        }
        if cancel() {
            return Err("Cancelled".into());
        }
        Ok(Self {
            action,
            timeline,
            sprites,
            bytes,
        })
    }
    pub fn bytes(&self) -> usize {
        self.bytes
    }
    fn frame(&self, tick: u64) -> Option<(Frame, &RawSprite)> {
        let f = *self.timeline.frame_at(tick);
        let id = f.sprite?;
        if f.duration == 0 {
            return None;
        }
        Some((f, self.sprites.get(&Id(id.0, id.1))?))
    }
}
/// Extra action artwork, prepared off the render thread. Shared sprite ids
/// cost memory only once. Ready actions need no background decoding.
pub struct ActionVisuals {
    sprites: BTreeMap<Id, RawSprite>,
    ready: BTreeSet<i32>,
    bytes: usize,
}
impl ActionVisuals {
    pub fn load(
        stance: &Stance,
        program: &crate::state_runtime::RuntimeProgram,
        decode: impl FnMut(Id) -> Result<(Bitmap, bool), String>,
        cancel: &impl Fn() -> bool,
    ) -> Self {
        Self::load_for_match(stance, program, None, decode, cancel)
    }

    /// Warm foreign reaction frames from this fighter's own archive before
    /// native animations. Both share the same startup byte / sprite limits.
    pub fn load_for_match(
        stance: &Stance,
        program: &crate::state_runtime::RuntimeProgram,
        opponent: Option<&crate::state_runtime::RuntimeProgram>,
        mut decode: impl FnMut(Id) -> Result<(Bitmap, bool), String>,
        cancel: &impl Fn() -> bool,
    ) -> Self {
        const BYTES: usize = 16 * 1024 * 1024;
        const SPRITES: usize = 512;
        const ACTIONS: usize = 96;
        let mut result = Self {
            sprites: BTreeMap::new(),
            ready: BTreeSet::new(),
            bytes: 0,
        };
        let mut attempts = 0;
        let mut decodes = 0;
        if let Some(opponent) = opponent {
            const FOREIGN_BYTES: usize = 2 * 1024 * 1024;
            const FOREIGN_ATTEMPTS: usize = 96;
            // Missing art is legitimate with ChangeAnim2. Try individual
            // sprites instead of discarding the entire reaction's cache.
            let mut seen = BTreeSet::new();
            'foreign: for action in opponent.foreign_action_ids() {
                let Some(timeline) = opponent.action(action) else {
                    continue;
                };
                for frame in &timeline.frames {
                    if cancel() {
                        return result;
                    }
                    if decodes >= FOREIGN_ATTEMPTS || result.bytes >= FOREIGN_BYTES {
                        break 'foreign;
                    }
                    let Some(id) = frame
                        .sprite
                        .filter(|_| frame.duration != 0)
                        .map(|s| Id(s.0, s.1))
                    else {
                        continue;
                    };
                    if stance.sprites.contains_key(&id) || !seen.insert(id) {
                        continue;
                    }
                    decodes += 1;
                    if let Ok((bitmap, recolor)) = decode(id)
                        && result.bytes.saturating_add(bitmap.bytes()) <= FOREIGN_BYTES
                    {
                        result.bytes += bitmap.bytes();
                        result.sprites.insert(id, RawSprite { bitmap, recolor });
                    }
                }
            }
        }
        // Decode initial effect frames before ordinary animation warmup.
        // Intro/idle and specials get separate reservations; incomplete effects
        // retain valid decoded frames rather than throwing away all artwork.
        for (effects, limit, attempt_limit) in [
            (program.startup_effect_actions(), 3 * 1024 * 1024, 96),
            (program.special_effect_actions(), 3 * 1024 * 1024, 96),
        ] {
            let mut cost = 0usize;
            let mut tried = BTreeSet::new();
            // Round-robin in frame order: provide the first visible frame of
            // many effects before investing in later frames of any one.
            for frame_no in 0..64 {
                if cancel() {
                    return result;
                }
                if cost >= limit || tried.len() >= attempt_limit {
                    break;
                }
                for &action in &effects {
                    if cancel() {
                        return result;
                    }
                    let Some(frame) = program.action(action).and_then(|a| a.frames.get(frame_no))
                    else {
                        continue;
                    };
                    let Some(id) = frame
                        .sprite
                        .filter(|_| frame.duration != 0)
                        .map(|s| Id(s.0, s.1))
                    else {
                        continue;
                    };
                    if stance.sprites.contains_key(&id)
                        || result.sprites.contains_key(&id)
                        || tried.contains(&id)
                    {
                        continue;
                    }
                    if tried.len() >= attempt_limit || decodes >= SPRITES {
                        break;
                    }
                    tried.insert(id);
                    decodes += 1;
                    if let Ok((bitmap, recolor)) = decode(id)
                        && cost.saturating_add(bitmap.bytes()) <= limit
                        && result.bytes.saturating_add(bitmap.bytes()) <= BYTES
                    {
                        cost += bitmap.bytes();
                        result.bytes += bitmap.bytes();
                        result.sprites.insert(id, RawSprite { bitmap, recolor });
                    }
                }
            }
        }
        let early_sparks = program
            .spark_actions(false)
            .into_iter()
            .filter(|id| program.action(*id).is_some())
            .take(8)
            .collect::<BTreeSet<_>>();
        let mut spark_bytes = 0usize;
        let mut spark_decodes = 0usize;
        for action in program.action_ids() {
            if cancel() || attempts >= ACTIONS || decodes >= SPRITES || result.bytes >= BYTES {
                break;
            }
            let Some(timeline) = program.action(action) else {
                continue;
            };
            attempts += 1;
            let spark = early_sparks.contains(&action);
            let ids: BTreeSet<_> = timeline
                .frames
                .iter()
                .filter(|f| f.duration != 0)
                .filter_map(|f| f.sprite.map(|s| Id(s.0, s.1)))
                .filter(|id| !stance.sprites.contains_key(id) && !result.sprites.contains_key(id))
                .collect();
            if ids.len() + result.sprites.len() > SPRITES
                || ids.len() + decodes > SPRITES
                || (spark && ids.len() + spark_decodes > 64)
            {
                continue;
            }
            let mut pending = BTreeMap::new();
            let mut bytes = 0usize;
            let mut complete = true;
            for id in ids {
                if cancel() {
                    return result;
                }
                decodes += 1;
                if spark {
                    spark_decodes += 1;
                }
                let Ok((bitmap, recolor)) = decode(id) else {
                    complete = false;
                    break;
                };
                bytes = bytes.saturating_add(bitmap.bytes());
                if result.bytes.saturating_add(bytes) > BYTES
                    || (spark && spark_bytes.saturating_add(bytes) > 2 * 1024 * 1024)
                {
                    complete = false;
                    break;
                }
                pending.insert(id, RawSprite { bitmap, recolor });
            }
            if complete {
                if spark {
                    spark_bytes += bytes;
                }
                result.bytes += bytes;
                result.sprites.append(&mut pending);
                result.ready.insert(action);
            }
        }
        result
    }
    pub fn has(&self, action: i32) -> bool {
        self.ready.contains(&action)
    }
    pub fn count(&self) -> usize {
        self.ready.len()
    }
    pub fn bytes(&self) -> usize {
        self.bytes
    }
}
/// Supplemental LRU for artwork not covered by the startup cache.
pub const STREAM_SPRITE_BYTES: usize = 24 * 1024 * 1024;
pub const SINGLE_SPRITE_BYTES: usize = 8 * 1024 * 1024;
pub const STREAM_SPRITE_COUNT: usize = 256;
#[derive(Default)]
pub struct StreamedVisuals {
    sprites: BTreeMap<Id, (RawSprite, u64)>,
    bytes: usize,
    clock: u64,
}
impl StreamedVisuals {
    pub fn bytes(&self) -> usize {
        self.bytes
    }
    pub fn count(&self) -> usize {
        self.sprites.len()
    }
    pub fn has(&self, id: Id) -> bool {
        self.sprites.contains_key(&id)
    }
    pub fn resident_bytes(&self, id: Id) -> Option<usize> {
        self.sprites.get(&id).map(|(s, _)| s.bitmap.bytes())
    }
    pub fn touch(&mut self, id: Id) -> bool {
        if let Some((_, used)) = self.sprites.get_mut(&id) {
            self.clock = self.clock.saturating_add(1);
            *used = self.clock;
            true
        } else {
            false
        }
    }
    pub fn insert(&mut self, id: Id, bitmap: Bitmap, recolor: bool) -> Result<(), String> {
        let bytes = bitmap.bytes();
        if bytes > SINGLE_SPRITE_BYTES {
            return Err("Streamed sprite exceeds byte budget".into());
        }
        if self.touch(id) {
            return Ok(());
        }
        while self.bytes + bytes > STREAM_SPRITE_BYTES || self.sprites.len() >= STREAM_SPRITE_COUNT
        {
            let victim = self
                .sprites
                .iter()
                .min_by_key(|(_, (_, used))| *used)
                .map(|(id, _)| *id)
                .ok_or("No evictable artwork")?;
            self.bytes -= self.sprites.remove(&victim).unwrap().0.bitmap.bytes();
        }
        self.clock = self.clock.saturating_add(1);
        self.sprites
            .insert(id, (RawSprite { bitmap, recolor }, self.clock));
        self.bytes += bytes;
        Ok(())
    }
}
pub struct FighterAsset {
    pub name: String,
    pub geometry: FighterGeometry,
    pub palette: PaletteBank,
    pub stance: Stance,
}
impl FighterAsset {
    pub fn bytes(&self) -> usize {
        self.stance.bytes() + self.palette.bytes()
    }
    pub fn has_action_sprite(&self, visuals: &ActionVisuals, id: Id) -> bool {
        self.stance.sprites.contains_key(&id) || visuals.sprites.contains_key(&id)
    }
    pub fn action_pose<'a>(
        &'a self,
        visuals: &'a ActionVisuals,
        program: &crate::state_runtime::RuntimeProgram,
        action: i32,
        tick: u64,
        stage_width: f32,
        position: (f32, f32),
        facing: i8,
        palette: Option<u16>,
    ) -> Option<WorldSprite<'a>> {
        self.action_pose_streamed(
            visuals,
            None,
            program,
            action,
            tick,
            stage_width,
            position,
            facing,
            palette,
        )
    }
    pub fn action_pose_streamed<'a>(
        &'a self,
        visuals: &'a ActionVisuals,
        stream: Option<&'a StreamedVisuals>,
        program: &crate::state_runtime::RuntimeProgram,
        action: i32,
        tick: u64,
        stage_width: f32,
        position: (f32, f32),
        facing: i8,
        palette: Option<u16>,
    ) -> Option<WorldSprite<'a>> {
        let frame = *program.action(action)?.frame_at(tick);
        if frame.duration == 0 {
            return None;
        }
        let id = frame.sprite.map(|s| Id(s.0, s.1))?;
        let raw = self
            .stance
            .sprites
            .get(&id)
            .or_else(|| visuals.sprites.get(&id))
            .or_else(|| stream?.sprites.get(&id).map(|(sprite, _)| sprite))?;
        Some(WorldSprite {
            brightness: 255,
            color_fx: Default::default(),
            all_fx: Default::default(),
            bitmap: &raw.bitmap,
            ontop: false,
            angle: 0.,
            frame,
            position,
            scale: self.geometry.stage_scale(stage_width),
            facing,
            palette: if raw.recolor {
                self.palette.colors(palette)
            } else {
                None
            },
        })
    }
    /// Render the authored timeline (including a foreign ChangeAnim2) with
    /// the actor's draw transform. No unrelated idle frame is substituted
    /// when the sprite is absent or still being decoded.
    pub fn scripted_pose<'a>(
        &'a self,
        visuals: &'a ActionVisuals,
        stream: Option<&'a StreamedVisuals>,
        program: &crate::state_runtime::RuntimeProgram,
        actor: &crate::state_runtime::Actor,
        stage_width: f32,
        position: (f32, f32),
        facing: i8,
        palette: Option<u16>,
    ) -> Option<WorldSprite<'a>> {
        if !actor.visible() || actor.draw_scale.contains(&0.) {
            return None;
        }
        let mut pose = self.action_pose_streamed(
            visuals,
            stream,
            program,
            actor.anim,
            actor.render_elapsed(),
            stage_width,
            position,
            facing,
            palette,
        )?;
        pose.scale.0 *= actor.draw_scale[0].abs() as f32;
        pose.scale.1 *= actor.draw_scale[1].abs() as f32;
        pose.frame.flip_x ^= actor.draw_scale[0] < 0.;
        pose.frame.flip_y ^= actor.draw_scale[1] < 0.;
        if actor.draw_scale[0] < 0. {
            pose.frame.x = pose.frame.x.saturating_neg();
        }
        if actor.draw_scale[1] < 0. {
            pose.frame.y = pose.frame.y.saturating_neg();
        }
        pose.angle = actor.draw_angle as f32;
        pose.position.0 += actor.draw_offset[0] as f32;
        pose.position.1 += actor.draw_offset[1] as f32;
        Some(pose)
    }
    pub fn pose(
        &self,
        tick: u64,
        stage_width: f32,
        position: (f32, f32),
        facing: i8,
        palette: Option<u16>,
    ) -> Option<WorldSprite<'_>> {
        let (frame, raw) = self.stance.frame(tick)?;
        Some(WorldSprite {
            brightness: 255,
            color_fx: Default::default(),
            all_fx: Default::default(),
            bitmap: &raw.bitmap,
            ontop: false,
            angle: 0.,
            frame,
            position,
            scale: self.geometry.stage_scale(stage_width),
            facing,
            palette: if raw.recolor {
                self.palette.colors(palette)
            } else {
                None
            },
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BattleLayout {
    pub spawn: [(f32, f32); 2],
    pub facing: [i8; 2],
    pub movement_bounds: (f32, f32),
    pub camera_bounds: (f32, f32),
    pub camera_y_bounds: (f32, f32),
    pub camera: Camera,
    pub zoom_bounds: (f32, f32),
    pub screen_margins: (f32, f32),
    pub tension: f32,
    pub floor_tension: f32,
    pub vertical_follow: f32,
    vertical_tension: Option<(f32, f32)>,
    height: f32,
    ground: f32,
    width: f32,
    step: f32,
}
impl BattleLayout {
    /// Static physical screen reach, independent of the current camera pose.
    pub fn reachable_bounds(self) -> (f32, f32) {
        let half = self.width * 0.5;
        let (ml, mr) = self.screen_margins;
        let lo = self
            .movement_bounds
            .0
            .max(self.camera_bounds.0 - (half - ml) / self.zoom_bounds.0);
        let hi = self
            .movement_bounds
            .1
            .min(self.camera_bounds.1 + (half - mr) / self.zoom_bounds.0);
        if lo <= hi {
            (lo, hi)
        } else {
            self.movement_bounds
        }
    }

    pub fn maximum_screen_gap(self) -> f32 {
        (self.width - self.screen_margins.0 - self.screen_margins.1) / self.zoom_bounds.0
    }

    pub fn parse(def: &Def, stage: &StageScene) -> Self {
        let unit = stage.localcoord().0 / 320.;
        let player = |key, default| finite(def.get("playerinfo", key), default);
        let camera = stage.camera();
        let bound = |key, default| finite(def.get("camera", key), default);
        let x1 = player("leftbound", -160. * unit);
        let x2 = player("rightbound", 160. * unit);
        let c1 = bound("boundleft", camera.x);
        let c2 = bound("boundright", camera.x);
        let y1 = bound("boundhigh", -25.);
        let y2 = bound("boundlow", 0.);
        let (width, height) = stage.localcoord();
        let zoom_out = bound("zoomout", 1.).clamp(0.25, 4.);
        let zoom_in = bound("zoomin", 1.).clamp(zoom_out, 4.);
        let vertical_follow = bound("verticalfollow", 0.2).clamp(-1., 1.);
        let vertical_tension = (vertical_follow < 0. || def.get("camera", "tensionlow").is_some())
            .then(|| {
                (
                    bound("tensionhigh", 0.).max(0.),
                    bound("tensionlow", 0.).max(0.),
                )
            });
        let margin = |key| finite(def.get("bound", key), 20. * unit).clamp(0., width * 0.24);
        Self {
            spawn: [
                (player("p1startx", -70. * unit), player("p1starty", 0.)),
                (player("p2startx", 70. * unit), player("p2starty", 0.)),
            ],
            facing: [
                if player("p1facing", 1.) < 0. { -1 } else { 1 },
                if player("p2facing", -1.) < 0. { -1 } else { 1 },
            ],
            movement_bounds: (x1.min(x2), x1.max(x2)),
            camera_bounds: (c1.min(c2).min(camera.x), c1.max(c2).max(camera.x)),
            camera_y_bounds: (y1.min(y2), y1.max(y2)),
            zoom_bounds: (zoom_out, zoom_in),
            screen_margins: (margin("screenleft"), margin("screenright")),
            tension: bound("tension", 50. * unit).max(0.),
            floor_tension: bound("floortension", 0.).max(0.),
            vertical_follow,
            vertical_tension,
            height,
            ground: stage.ground(),
            width,
            camera,
            step: 2. * unit,
        }
    }
}
#[derive(Clone, Copy, Default, Debug)]
pub struct VisualInput {
    pub horizontal: [i8; 2],
    pub camera_x: i8,
    pub camera_y: i8,
}
pub struct BattleState {
    pub tick: u64,
    pub positions: [(f32, f32); 2],
    pub facing: [i8; 2],
    pub camera: Camera,
    pub stage: StageInstance,
    pub manual_camera: bool,
    pub requested_zoom: f32,
    tracking: [[bool; 2]; 2],
    extra_tracking: Vec<((f32, f32), [bool; 2])>,
    cinematic: Option<Camera>,
}
impl BattleState {
    pub fn new(scene: &StageScene, layout: BattleLayout) -> Self {
        let mut state = Self {
            tick: 0,
            positions: layout.spawn,
            facing: layout.facing,
            camera: layout.camera,
            stage: StageInstance::new(scene),
            manual_camera: false,
            requested_zoom: layout.camera.zoom,
            tracking: [[true; 2]; 2],
            extra_tracking: Vec::new(),
            cinematic: None,
        };
        // Keep authored spawn and camera initialization separate.
        state.limit_visual_motion(layout, state.positions);
        state.follow(layout);
        state.camera.y = layout.camera.y;
        // startzoom is the initial view, not the maximum automatic zoom.
        state.requested_zoom = layout.zoom_bounds.1;
        state
    }
    pub fn set_extra_tracking(&mut self, points: impl Iterator<Item = ((f32, f32), [bool; 2])>) {
        self.extra_tracking.clear();
        self.extra_tracking.extend(points);
    }
    pub fn update_cinematic(
        &mut self,
        layout: BattleLayout,
        zoom: Option<crate::state_runtime::ScriptZoom>,
    ) {
        let Some(effect) = zoom else {
            self.cinematic = None;
            self.stage.cinematic_base = None;
            return;
        };
        let base = self.camera;
        self.stage.cinematic_base = Some(base);
        let scale = (base.zoom * effect.scale).clamp(base.zoom, 4.);
        let reach = (layout.width / base.zoom - layout.width / scale).max(0.) * 0.5;
        let target_x = base.x + (effect.offset[0] * effect.scale).clamp(-reach, reach);
        let target_y = base.y + effect.offset[1];
        let previous = self.cinematic.unwrap_or(base);
        let weight = 1. - effect.lag;
        self.cinematic = Some(Camera {
            x: (previous.x + (target_x - previous.x) * weight)
                .clamp(base.x - reach, base.x + reach),
            y: previous.y + (target_y - previous.y) * weight,
            zoom: (previous.zoom + (scale - previous.zoom) * weight).clamp(base.zoom, 4.),
        });
    }
    pub fn draw_camera(&self) -> Camera {
        self.cinematic.unwrap_or(self.camera)
    }
    /// The requested zoom is clamped to the stage's authored range. Automatic
    /// framing may zoom further out within that range to keep both axes visible.
    pub fn zoom_by(&mut self, layout: BattleLayout, amount: f32) {
        self.requested_zoom =
            (self.requested_zoom + amount).clamp(layout.zoom_bounds.0, layout.zoom_bounds.1);
        if self.manual_camera {
            self.camera.zoom = self.requested_zoom;
        } else {
            self.follow(layout);
        }
    }
    /// Observe world-space axes; never write to the fighters. The camera
    /// holds its center inside the authored horizontal tension region.
    pub fn follow(&mut self, layout: BattleLayout) {
        let half = layout.width * 0.5;
        let (ml, mr) = layout.screen_margins;
        let vertical = self
            .positions
            .iter()
            .copied()
            .zip(self.tracking)
            .chain(self.extra_tracking.iter().copied())
            .filter(|(_, flags)| flags[1])
            .fold(
                (f32::INFINITY, f32::NEG_INFINITY),
                |(top, bottom), (p, _)| (top.min(p.1), bottom.max(p.1)),
            );
        let vertical_fit = match (layout.vertical_tension, vertical) {
            (Some((top_margin, bottom_margin)), (top, bottom)) if top <= bottom => {
                layout.height / (bottom - top + top_margin + bottom_margin).max(0.001)
            }
            _ => f32::INFINITY,
        };
        let tracked = self
            .positions
            .iter()
            .copied()
            .zip(self.tracking)
            .chain(self.extra_tracking.iter().copied())
            .filter(|(_, flags)| flags[0]);
        let (a, b) = tracked.fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), (p, _)| {
            (lo.min(p.0), hi.max(p.0))
        });
        if a <= b {
            let gap = (b - a).max(0.001);
            let fit = ((layout.width - ml - mr) / gap)
                .min(if a < layout.camera_bounds.0 {
                    (half - ml) / (layout.camera_bounds.0 - a)
                } else {
                    f32::INFINITY
                })
                .min(if b > layout.camera_bounds.1 {
                    (half - mr) / (b - layout.camera_bounds.1)
                } else {
                    f32::INFINITY
                });
            // Tension is an authored world-space margin around the tracked
            // span. It determines when to zoom out, even before an axis is
            // about to hit the physical screen margin.
            let tension_fit = layout.width / (gap + 2. * layout.tension).max(0.001);
            let target = self
                .requested_zoom
                .min(tension_fit)
                .min(vertical_fit)
                .min(fit)
                .clamp(layout.zoom_bounds.0, layout.zoom_bounds.1);
            // Ease in viewport-width units rather than applying a sudden scale
            // jump. Keep a hard visibility limit as a safety constraint.
            let current_width = layout.width / self.camera.zoom;
            let desired_width = layout.width / target;
            let next_width = approach_view(
                current_width,
                desired_width,
                layout.width / 320. * 0.2,
                0.05,
            );
            let zoom = (layout.width / next_width)
                .min(fit)
                .clamp(layout.zoom_bounds.0, layout.zoom_bounds.1);
            let lower = (b - (half - mr) / zoom).max(layout.camera_bounds.0);
            let upper = (a + (half - ml) / zoom).min(layout.camera_bounds.1);
            let left_reach = ((half - ml) / zoom).min((half / zoom - layout.tension).max(0.));
            let right_reach = ((half - mr) / zoom).min((half / zoom - layout.tension).max(0.));
            let tension_low = b - right_reach;
            let tension_high = a + left_reach;
            let desired = if tension_low <= tension_high {
                self.camera.x.clamp(tension_low, tension_high)
            } else {
                (tension_low + tension_high) * 0.5
            };
            // Ease ordinary scrolling, but never let easing clip a root
            // which can be framed within the actual screen margins.
            let eased = approach_view(self.camera.x, desired, layout.width / 320. * 0.1, 0.05);
            self.camera.x = if lower <= upper {
                eased.clamp(lower, upper)
            } else {
                ((lower + upper) * 0.5).clamp(layout.camera_bounds.0, layout.camera_bounds.1)
            };
            self.camera.zoom = zoom;
        }
        let (highest, lowest) = vertical;
        if highest <= lowest {
            let target = if let Some((top_margin, _)) = layout.vertical_tension {
                highest - top_margin + layout.ground / self.camera.zoom
            } else {
                (highest + layout.floor_tension) * layout.vertical_follow.max(0.)
            }
            .clamp(layout.camera_y_bounds.0, layout.camera_y_bounds.1);
            self.camera.y = approach_view(self.camera.y, target, layout.width / 320. * 0.5, 0.05);
        }
    }
    fn limit_visual_motion(&mut self, layout: BattleLayout, previous: [(f32, f32); 2]) {
        let (lo, hi) = layout.reachable_bounds();
        let mut x = self.positions.map(|p| f64::from(p.0.clamp(lo, hi)));
        limit_outward_motion(
            previous.map(|p| f64::from(p.0)),
            &mut x,
            f64::from(layout.maximum_screen_gap()),
        );
        for i in 0..2 {
            self.positions[i].0 = x[i] as f32;
        }
    }
    /// Advance only the view of an authoritative live simulation.
    pub fn advance_view(
        &mut self,
        scene: &StageScene,
        layout: BattleLayout,
        input: VisualInput,
        tracking: [[bool; 2]; 2],
    ) {
        self.advance_view_clock(scene, layout, input, tracking, false);
    }
    pub fn advance_view_clock(
        &mut self,
        scene: &StageScene,
        layout: BattleLayout,
        input: VisualInput,
        tracking: [[bool; 2]; 2],
        background_paused: bool,
    ) {
        self.tracking = tracking;
        self.tick = self.tick.saturating_add(1);
        // pausebg freezes layer clocks, not the camera following movable roots.
        if self.manual_camera {
            self.camera.x = (self.camera.x + f32::from(input.camera_x.clamp(-1, 1)) * layout.step)
                .clamp(layout.camera_bounds.0, layout.camera_bounds.1);
            self.camera.y = (self.camera.y + f32::from(input.camera_y.clamp(-1, 1)) * layout.step)
                .clamp(
                    layout.camera_y_bounds.0,
                    layout
                        .camera_y_bounds
                        .1
                        .min(layout.camera.y)
                        .max(layout.camera_y_bounds.0),
                );
        } else {
            self.follow(layout);
        }
        if !background_paused {
            self.stage.advance(scene, 1);
        }
    }
    /// Only visual diagnostic movement. No collisions, physics, attack input
    /// or character state controllers are executed until future phases.
    pub fn advance(
        &mut self,
        scene: &StageScene,
        layout: BattleLayout,
        input: VisualInput,
        ticks: u32,
    ) {
        let ticks = ticks.min(crate::core::MAX_CATCH_UP);
        for _ in 0..ticks {
            let previous = self.positions;
            let moving = input.horizontal.iter().any(|&v| v != 0);
            for p in 0..2 {
                if input.horizontal[p] != 0 {
                    self.positions[p].0 = (self.positions[p].0
                        + f32::from(input.horizontal[p].clamp(-1, 1)) * layout.step)
                        .clamp(layout.movement_bounds.0, layout.movement_bounds.1);
                }
            }
            if moving && self.positions[0].0 != self.positions[1].0 {
                self.facing = if self.positions[0].0 < self.positions[1].0 {
                    [1, -1]
                } else {
                    [-1, 1]
                };
            }
            self.limit_visual_motion(layout, previous);
            self.advance_view(scene, layout, input, [[true; 2]; 2]);
        }
    }
}

/// Approach a view target smoothly without overshooting. The small linear
/// component avoids an indefinitely decaying subpixel tail.
fn approach_view(current: f32, target: f32, minimum: f32, factor: f32) -> f32 {
    let distance = target - current;
    let step = (distance.abs() * factor + minimum).min(distance.abs());
    current + step.copysign(distance)
}

/// A screen-separation constraint is physics, not camera feedback. Trim
/// only the proposed outward displacement, proportionally when both roots
/// move apart. An already-invalid separation may shrink without teleporting
/// either stationary root (e.g. after ScreenBound was disabled).
pub(crate) fn limit_outward_motion(previous: [f64; 2], next: &mut [f64; 2], max_gap: f64) {
    let (l, r) = if next[0] <= next[1] { (0, 1) } else { (1, 0) };
    let gap = next[r] - next[l];
    let allowed = max_gap.max(previous[r] - previous[l]);
    let excess = (gap - allowed).max(0.);
    let left = (previous[l] - next[l]).max(0.);
    let right = (next[r] - previous[r]).max(0.);
    let total = left + right;
    if excess > 0. && total > 0. {
        let fraction = (excess / total).min(1.);
        next[l] += left * fraction;
        next[r] -= right * fraction;
    }
}
