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
            bitmap: &raw.bitmap,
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
    step: f32,
}
impl BattleLayout {
    pub fn parse(def: &Def, stage: &StageScene) -> Self {
        let unit = stage.localcoord().0 / 320.;
        let player = |key, default| finite(def.get("playerinfo", key), default);
        let camera = stage.camera();
        let bound = |key, default| finite(def.get("camera", key), default);
        let x1 = player("leftbound", -160. * unit);
        let x2 = player("rightbound", 160. * unit);
        let c1 = bound("boundleft", camera.x - 160. * unit);
        let c2 = bound("boundright", camera.x + 160. * unit);
        let y1 = bound("boundhigh", camera.y - 120. * unit);
        let y2 = bound("boundlow", camera.y + 120. * unit);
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
            camera_y_bounds: (y1.min(y2).min(camera.y), y1.max(y2).max(camera.y)),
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
}
impl BattleState {
    pub fn new(scene: &StageScene, layout: BattleLayout) -> Self {
        Self {
            tick: 0,
            positions: layout.spawn,
            facing: layout.facing,
            camera: layout.camera,
            stage: StageInstance::new(scene),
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
            if input.camera_x != 0 {
                self.camera.x = (self.camera.x
                    + f32::from(input.camera_x.clamp(-1, 1)) * layout.step)
                    .clamp(layout.camera_bounds.0, layout.camera_bounds.1);
            }
            if input.camera_y != 0 {
                self.camera.y = (self.camera.y
                    + f32::from(input.camera_y.clamp(-1, 1)) * layout.step)
                    .clamp(layout.camera_y_bounds.0, layout.camera_y_bounds.1);
            }
            self.tick = self.tick.saturating_add(1);
        }
        self.stage.advance(scene, ticks);
    }
}
