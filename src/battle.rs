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
/// Extra action artwork, prepared off the render thread. Shared sprite ids
/// cost memory only once; an incomplete action never appears as a valid pose.
pub struct ActionVisuals {
    sprites: BTreeMap<Id, RawSprite>,
    ready: BTreeSet<i32>,
    bytes: usize,
}
impl ActionVisuals {
    pub fn load(
        stance: &Stance,
        program: &crate::state_runtime::RuntimeProgram,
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
        for action in program.action_ids() {
            if cancel() || attempts >= ACTIONS || decodes >= SPRITES || result.bytes >= BYTES {
                break;
            }
            let Some(timeline) = program.action(action) else {
                continue;
            };
            attempts += 1;
            let ids: BTreeSet<_> = timeline
                .frames
                .iter()
                .filter(|f| f.duration != 0)
                .filter_map(|f| f.sprite.map(|s| Id(s.0, s.1)))
                .filter(|id| !stance.sprites.contains_key(id) && !result.sprites.contains_key(id))
                .collect();
            if ids.len() + result.sprites.len() > SPRITES || ids.len() + decodes > SPRITES {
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
                let Ok((bitmap, recolor)) = decode(id) else {
                    complete = false;
                    break;
                };
                bytes = bytes.saturating_add(bitmap.bytes());
                if result.bytes.saturating_add(bytes) > BYTES {
                    complete = false;
                    break;
                }
                pending.insert(id, RawSprite { bitmap, recolor });
            }
            if complete {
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
        let frame = *program.action(action)?.frame_at(tick);
        if frame.duration == 0 {
            return None;
        }
        let id = frame.sprite.map(|s| Id(s.0, s.1))?;
        let raw = self
            .stance
            .sprites
            .get(&id)
            .or_else(|| visuals.sprites.get(&id))?;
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
    pub zoom_bounds: (f32, f32),
    pub screen_margins: (f32, f32),
    width: f32,
    step: f32,
}
impl BattleLayout {
    /// Reachable axis interval in automatic-camera mode. Shared with live
    /// physics so camera clipping does not undo grounded push at a wall.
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

    pub fn parse(def: &Def, stage: &StageScene) -> Self {
        let unit = stage.localcoord().0 / 320.;
        let player = |key, default| finite(def.get("playerinfo", key), default);
        let camera = stage.camera();
        let bound = |key, default| finite(def.get("camera", key), default);
        let x1 = player("leftbound", -160. * unit);
        let x2 = player("rightbound", 160. * unit);
        let c1 = bound("boundleft", camera.x);
        let c2 = bound("boundright", camera.x);
        let y1 = bound("boundhigh", camera.y);
        let y2 = bound("boundlow", camera.y);
        let width = stage.localcoord().0;
        let zoom_out = bound("zoomout", camera.zoom).clamp(0.25, 4.);
        let zoom_in = bound("zoomin", camera.zoom).clamp(0.25, 4.);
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
            // Grounded workbench never pans below the initial authored floor.
            camera_y_bounds: (y1.min(y2).min(camera.y), camera.y),
            zoom_bounds: (
                zoom_out.min(zoom_in).min(camera.zoom),
                zoom_out.max(zoom_in).max(camera.zoom),
            ),
            screen_margins: (margin("screenleft"), margin("screenright")),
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
        };
        state.constrain_and_follow(layout);
        state
    }
    /// The requested zoom is clamped to the stage's authored range. Automatic
    /// framing may zoom further out within that range to keep both axes visible.
    pub fn zoom_by(&mut self, layout: BattleLayout, amount: f32) {
        self.requested_zoom =
            (self.requested_zoom + amount).clamp(layout.zoom_bounds.0, layout.zoom_bounds.1);
        if self.manual_camera {
            self.camera.zoom = self.requested_zoom;
        } else {
            self.constrain_and_follow(layout);
        }
    }
    pub fn constrain_and_follow(&mut self, layout: BattleLayout) {
        let half = layout.width * 0.5;
        let (ml, mr) = layout.screen_margins;
        let min_zoom = layout.zoom_bounds.0;
        let reach_left = (half - ml) / min_zoom;
        let reach_right = (half - mr) / min_zoom;
        let (lo, hi) = layout.reachable_bounds();
        if lo <= hi {
            for pos in &mut self.positions {
                pos.0 = pos.0.clamp(lo, hi);
            }
        }
        // Keep both fighters inside one reachable viewport, even if both
        // inputs move away from one another on the same simulation tick.
        let max_gap = reach_left + reach_right;
        let (left, right) = if self.positions[0].0 <= self.positions[1].0 {
            (0, 1)
        } else {
            (1, 0)
        };
        let gap = self.positions[right].0 - self.positions[left].0;
        if gap > max_gap {
            let middle = (self.positions[right].0 + self.positions[left].0) * 0.5;
            self.positions[left].0 = middle - max_gap * 0.5;
            self.positions[right].0 = middle + max_gap * 0.5;
        }
        let a = self.positions[left].0;
        let b = self.positions[right].0;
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
        let zoom = self
            .requested_zoom
            .min(fit)
            .clamp(layout.zoom_bounds.0, layout.zoom_bounds.1);
        let lower = (b - (half - mr) / zoom).max(layout.camera_bounds.0);
        let upper = (a + (half - ml) / zoom).min(layout.camera_bounds.1);
        let desired = (a + b) * 0.5 + (mr - ml) / (2. * zoom);
        self.camera.x = if lower <= upper {
            desired.clamp(lower, upper)
        } else {
            desired.clamp(layout.camera_bounds.0, layout.camera_bounds.1)
        };
        self.camera.y = layout.camera.y;
        self.camera.zoom = zoom;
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
            if !self.manual_camera {
                if (input.horizontal[0] == 0) != (input.horizontal[1] == 0) {
                    let p = usize::from(input.horizontal[0] == 0);
                    let other = self.positions[1 - p].0;
                    let max_gap =
                        (layout.width - layout.screen_margins.0 - layout.screen_margins.1)
                            / layout.zoom_bounds.0;
                    self.positions[p].0 =
                        self.positions[p].0.clamp(other - max_gap, other + max_gap);
                }
                self.constrain_and_follow(layout);
            }
            if self.manual_camera && input.camera_x != 0 {
                self.camera.x = (self.camera.x
                    + f32::from(input.camera_x.clamp(-1, 1)) * layout.step)
                    .clamp(layout.camera_bounds.0, layout.camera_bounds.1);
            }
            if self.manual_camera && input.camera_y != 0 {
                self.camera.y = (self.camera.y
                    + f32::from(input.camera_y.clamp(-1, 1)) * layout.step)
                    .clamp(layout.camera_y_bounds.0, layout.camera_y_bounds.1);
            }
            self.tick = self.tick.saturating_add(1);
        }
        self.stage.advance(scene, ticks);
    }
}
