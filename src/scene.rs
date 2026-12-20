//! Bounded animation and scene data, independent from graphics and game simulation.
use crate::{
    catalog::{Def, Section, unquote},
    collision::{CollisionParser, FrameCollision, MAX_DECLARED_BOXES},
};
use std::collections::BTreeMap;

const MAX_ACTIONS: usize = 2048;
const MAX_FRAMES: usize = 4096;
const MAX_LAYERS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpriteId(pub u16, pub u16);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blend {
    Normal,
    Add(u8),
    Alpha(u8),
}

/// Exact factors used by the independent stage compositor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageBlend {
    Normal,
    Add(u16, u16),
    Sub,
}

fn stage_blend(value: &str) -> Option<StageBlend> {
    let v = value.to_ascii_lowercase();
    match v.as_str() {
        "a" => Some(StageBlend::Add(256, 256)),
        "a1" => Some(StageBlend::Add(256, 128)),
        "s" => Some(StageBlend::Sub),
        _ => {
            let (src, dst) = v.strip_prefix("as")?.split_once('d')?;
            Some(StageBlend::Add(
                src.parse::<u16>().ok()?.min(256),
                dst.parse::<u16>().ok()?.min(256),
            ))
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub sprite: Option<SpriteId>,
    pub x: i32,
    pub y: i32,
    pub duration: i32,
    pub flip_x: bool,
    pub flip_y: bool,
    pub blend: Option<Blend>,
    pub stage_blend: Option<StageBlend>,
}

#[derive(Debug)]
pub struct Animation {
    pub frames: Vec<Frame>,
    loop_start: usize,
    duration: u64,
    loop_tick: u64,
    held: bool,
    collision: Vec<FrameCollision>,
}

impl Animation {
    fn new(
        mut frames: Vec<Frame>,
        loop_start: usize,
        mut collision: Vec<FrameCollision>,
    ) -> Option<Self> {
        // A negative duration holds indefinitely. Later frames are unreachable.
        let held = if let Some(i) = frames.iter().position(|f| f.duration < 0) {
            frames.truncate(i + 1);
            collision.truncate(i + 1);
            true
        } else {
            false
        };
        if frames.is_empty() {
            return None;
        }
        let loop_start = loop_start.min(frames.len() - 1);
        let duration = frames.iter().map(|f| f.duration.max(0) as u64).sum::<u64>();
        let loop_tick = frames[..loop_start]
            .iter()
            .map(|f| f.duration.max(0) as u64)
            .sum();
        Some(Self {
            frames,
            loop_start,
            duration,
            loop_tick,
            held,
            collision,
        })
    }

    /// Length of the first authored cycle, or None for a held final frame.
    pub fn finite_duration(&self) -> Option<u64> {
        (!self.held).then_some(self.duration)
    }

    /// Effective position in the authored timeline, including LoopStart.
    pub fn timeline_tick(&self, tick: u64) -> u64 {
        if self.held || tick < self.duration {
            return tick;
        }
        let cycle = self.duration.saturating_sub(self.loop_tick);
        if cycle == 0 {
            return self.duration;
        }
        self.loop_tick + (tick.saturating_sub(self.loop_tick)) % cycle
    }
    /// Script triggers observe the end of a finite cycle before it restarts.
    /// Rendering already resolves the boundary to the first loop frame;
    /// exposing that wrapped position to AnimElemTime would spuriously fire
    /// the loop-start element's time-zero controllers on every repeat.
    pub fn trigger_tick(&self, tick: u64) -> u64 {
        let position = self.timeline_tick(tick);
        if !self.held && tick >= self.duration && position == self.loop_tick {
            self.duration
        } else {
            position
        }
    }

    pub fn anim_time(&self, tick: u64) -> i32 {
        if self.held {
            // Infinite actions have a legacy total time of -1.
            return tick.saturating_add(1).min(i32::MAX as u64) as i32;
        }
        -(self
            .duration
            .saturating_sub(self.trigger_tick(tick))
            .min(i32::MAX as u64) as i32)
    }
    /// Element number for a signed relative tick. Prefix/loop math is bounded
    /// even for large offsets and actions with zero-duration elements.
    pub fn frame_index_offset(&self, tick: u64, offset: i32) -> usize {
        if offset == 0 {
            return self.frame_index_at(tick);
        }
        let current = self.timeline_tick(tick) as i128;
        let mut target = current + i128::from(offset);
        let start = if current >= i128::from(self.loop_tick) {
            self.loop_tick
        } else {
            0
        };
        if target < i128::from(start) {
            if self.held {
                return self.frames.len() - 1;
            }
            let cycle = self.duration.saturating_sub(start);
            if cycle > 0 {
                target =
                    i128::from(start) + (target - i128::from(start)).rem_euclid(i128::from(cycle));
            }
        }
        self.frame_index_at(target.clamp(0, u64::MAX as i128) as u64)
    }
    pub fn collision_at(&self, tick: u64) -> Option<&FrameCollision> {
        self.collision.get(self.frame_index_at(tick))
    }

    pub fn frame_at(&self, tick: u64) -> &Frame {
        &self.frames[self.frame_index_at(tick)]
    }

    pub fn frame_index_at(&self, tick: u64) -> usize {
        if self.duration == 0 {
            return if self.held {
                self.frames.len() - 1
            } else {
                self.loop_start
            };
        }
        let t = if tick < self.duration || self.held {
            tick
        } else {
            let loop_duration = self.duration.saturating_sub(self.loop_tick);
            if loop_duration == 0 {
                return self.frames.len() - 1;
            }
            self.loop_tick + (tick - self.loop_tick) % loop_duration
        };
        let mut end = 0;
        for (i, frame) in self.frames.iter().enumerate() {
            if frame.duration < 0 {
                return i;
            }
            end += frame.duration as u64;
            if t < end {
                return i;
            }
        }
        self.frames.len() - 1
    }
}

fn section_value<'a>(section: &'a Section, name: &str) -> Option<&'a str> {
    section
        .lines
        .iter()
        .rev()
        .filter_map(|(_, line)| line.split_once('='))
        .find(|(key, _)| key.trim().eq_ignore_ascii_case(name))
        .map(|(_, value)| unquote(value))
}

fn fields(value: &str) -> impl Iterator<Item = &str> {
    value.split(',').map(str::trim)
}

fn numbers(value: &str) -> Option<(i32, i32)> {
    let mut it = fields(value);
    Some((
        it.next()?.parse().ok()?,
        it.next().unwrap_or("0").parse().ok()?,
    ))
}

fn bounded_pair(value: Option<&str>, default: (f32, f32)) -> (f32, f32) {
    value
        .and_then(|value| {
            let mut it = fields(value);
            let x = it.next()?.parse::<f32>().ok()?;
            let y = it.next().unwrap_or("0").parse::<f32>().ok()?;
            if x.is_finite() && y.is_finite() {
                Some((x.clamp(-8192., 8192.), y.clamp(-8192., 8192.)))
            } else {
                None
            }
        })
        .unwrap_or(default)
}

fn sprite_id(g: i32, n: i32) -> Option<SpriteId> {
    Some(SpriteId(g.try_into().ok()?, n.try_into().ok()?))
}

fn factor(value: i32) -> u8 {
    ((value.clamp(0, 256) * 255 + 128) / 256) as u8
}

fn frame_blend(value: &str) -> Option<Blend> {
    let value = value.to_ascii_lowercase();
    if value == "a" {
        return Some(Blend::Add(255));
    }
    if value == "a1" {
        return Some(Blend::Add(128));
    }
    if let Some((src, dst)) = value.strip_prefix("as").and_then(|v| v.split_once('d')) {
        let src = src.parse::<i32>().ok()?;
        let dst = dst.parse::<i32>().ok()?;
        // SDL's ordinary additive mode has a full destination factor.
        // Other destination factors are an alpha approximation, not exact MUGEN blending.
        return Some(if dst >= 256 {
            Blend::Add(factor(src))
        } else {
            Blend::Alpha(factor(src))
        });
    }
    None
}

fn parse_frame(row: &str) -> Option<Frame> {
    let mut it = fields(row);
    let group = it.next()?.parse::<i32>().ok()?;
    let number = it.next()?.parse::<i32>().ok()?;
    let x = it.next()?.parse::<i32>().ok()?.clamp(-8192, 8192);
    let y = it.next()?.parse::<i32>().ok()?.clamp(-8192, 8192);
    let duration = it.next()?;
    // Some authored AIR files contain a duplicate action header glued to
    // a frame's last numeric field. Legacy numeric parsing retains that
    // duration; a header not at the beginning of a line is not a new group.
    let duration = duration
        .parse::<i32>()
        .ok()
        .or_else(|| {
            let (number, header) = duration.split_once('[')?;
            let header = header.strip_suffix(']')?.trim().to_ascii_lowercase();
            header
                .strip_prefix("begin action ")?
                .trim()
                .parse::<i32>()
                .ok()?;
            number.trim().parse::<i32>().ok()
        })?
        .clamp(-1, 60_000);
    let flip = it.next().unwrap_or("").to_ascii_uppercase();
    let transparency = it.next();
    Some(Frame {
        sprite: sprite_id(group, number),
        x,
        y,
        duration,
        flip_x: flip.contains('H'),
        flip_y: flip.contains('V'),
        blend: transparency.and_then(frame_blend),
        stage_blend: transparency.and_then(stage_blend),
    })
}

fn action_section(section: &Section, box_budget: &mut usize) -> Option<Animation> {
    let mut frames = Vec::new();
    let mut parser = CollisionParser::default();
    let mut collision = Vec::new();
    let mut has_collision = false;
    let mut loop_start = 0;
    for (_, row) in &section.lines {
        if row.eq_ignore_ascii_case("loopstart") {
            loop_start = frames.len();
        } else if let Some(frame) = parse_frame(row) {
            if frames.len() >= MAX_FRAMES {
                break;
            }
            if has_collision {
                collision.push(parser.frame());
            }
            frames.push(frame);
            if frame.duration < 0 {
                break;
            }
        } else if row
            .as_bytes()
            .first()
            .is_some_and(|c| c.eq_ignore_ascii_case(&b'c'))
        {
            if !has_collision && row.get(..4).is_some_and(|s| s.eq_ignore_ascii_case("clsn")) {
                has_collision = true;
                collision.resize_with(frames.len(), FrameCollision::default);
            }
            if has_collision {
                parser.row(row, box_budget);
            }
        }
    }
    Animation::new(frames, loop_start, collision)
}

fn action_sections(def: &Def) -> impl Iterator<Item = (i32, &Section)> {
    def.sections
        .iter()
        .filter(|s| s.name.starts_with("begin action "))
        .take(MAX_ACTIONS)
        .filter_map(|s| {
            Some((
                s.name.strip_prefix("begin action ")?.trim().parse().ok()?,
                s,
            ))
        })
}

/// Parse only the requested character action; do not allocate the entire AIR library.
/// Keep the first parseable definition when an AIR file repeats an action ID.
/// A later duplicate must not silently replace the original animation.
pub fn animation(def: &Def, id: i32) -> Option<Animation> {
    let mut budget = MAX_DECLARED_BOXES;
    action_sections(def)
        .filter(|(n, _)| *n == id)
        .find_map(|(_, s)| action_section(s, &mut budget))
}

pub fn animations(def: &Def) -> BTreeMap<i32, Animation> {
    let mut actions = BTreeMap::new();
    let mut budget = MAX_DECLARED_BOXES;
    for (id, section) in action_sections(def) {
        if let std::collections::btree_map::Entry::Vacant(slot) = actions.entry(id)
            && let Some(action) = action_section(section, &mut budget)
        {
            slot.insert(action);
        }
    }
    actions
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerSource {
    Sprite(SpriteId),
    Action(i32),
}

#[derive(Debug)]
pub struct Layer {
    pub source: LayerSource,
    pub start: (f32, f32),
    pub velocity: (f32, f32),
    pub tile: (bool, bool),
    pub spacing: (f32, f32),
    pub blend: Blend,
    pub layer_number: i32,
    pub approximate_parallax: bool,
}

#[derive(Debug)]
pub struct Scene {
    pub localcoord: (f32, f32),
    pub background: (u8, u8, u8),
    pub layers: Vec<Layer>,
    pub actions: BTreeMap<i32, Animation>,
    pub warnings: Vec<String>,
    pub cue_move: Option<SpriteId>,
    pub cue_confirm: Option<SpriteId>,
    pub cue_cancel: Option<SpriteId>,
    pub sound_reference: Option<String>,
}

impl Scene {
    pub fn title(def: &Def) -> Self {
        let (w, h) = bounded_pair(def.get("info", "localcoord"), (320., 240.));
        let localcoord = (w.clamp(64., 4096.), h.clamp(64., 4096.));
        let mut rgb = fields(def.get("titlebgdef", "bgclearcolor").unwrap_or("13,18,27"))
            .filter_map(|x| x.parse::<u8>().ok());
        let background = (
            rgb.next().unwrap_or(13),
            rgb.next().unwrap_or(18),
            rgb.next().unwrap_or(27),
        );
        let actions = animations(def);
        let mut layers = Vec::new();
        let mut warnings = Vec::new();
        for section in def
            .sections
            .iter()
            .filter(|s| s.name.starts_with("titlebg "))
            .take(MAX_LAYERS)
        {
            let get = |key| section_value(section, key);
            let kind = get("type").unwrap_or("normal").to_ascii_lowercase();
            let approximate_parallax = kind == "parallax";
            let source = match kind.as_str() {
                "normal" | "parallax" => get("spriteno")
                    .and_then(numbers)
                    .and_then(|(g, n)| sprite_id(g, n))
                    .map(LayerSource::Sprite),
                "anim" => get("actionno")
                    .and_then(|s| s.parse::<i32>().ok())
                    .filter(|i| actions.contains_key(i))
                    .map(LayerSource::Action),
                _ => None,
            };
            let Some(source) = source else {
                warnings.push(format!(
                    "Skipped unsupported or invalid layer: {}",
                    section.name
                ));
                continue;
            };
            if approximate_parallax {
                warnings.push(format!(
                    "{}: parallax drawn as a flat scrolling layer",
                    section.name
                ));
            }
            let tile = get("tile").and_then(numbers).unwrap_or((0, 0));
            let blend = match get("trans").unwrap_or("").to_ascii_lowercase().as_str() {
                "add" => Blend::Add(255),
                "add1" => Blend::Add(128),
                "addalpha" => {
                    let (src, dst) = get("alpha").and_then(numbers).unwrap_or((256, 256));
                    if dst >= 256 {
                        Blend::Add(factor(src))
                    } else {
                        Blend::Alpha(factor(src))
                    }
                }
                _ => Blend::Normal,
            };
            layers.push(Layer {
                source,
                start: bounded_pair(get("start"), (0., 0.)),
                velocity: bounded_pair(get("velocity"), (0., 0.)),
                tile: (tile.0 != 0, tile.1 != 0),
                spacing: bounded_pair(get("tilespacing"), (0., 0.)),
                blend,
                layer_number: get("layerno").and_then(|s| s.parse().ok()).unwrap_or(0),
                approximate_parallax,
            });
        }
        layers.sort_by_key(|layer| layer.layer_number);
        let cue = |key| {
            def.get("title info", key)
                .and_then(numbers)
                .and_then(|(g, n)| sprite_id(g, n))
        };
        Self {
            localcoord,
            background,
            layers,
            actions,
            warnings,
            cue_move: cue("cursor.move.snd"),
            cue_confirm: cue("cursor.done.snd"),
            cue_cancel: cue("cancel.snd"),
            sound_reference: def.get("files", "snd").map(str::to_owned),
        }
    }
}

/// Visible positions for a tiled axis. Cap the work even for tiny malformed sprites.
pub fn tile_axis(start: f32, extent: f32, spacing: f32, limit: f32, repeat: bool) -> Vec<f32> {
    if !start.is_finite() || !extent.is_finite() || extent <= 0. || limit <= 0. {
        return Vec::new();
    }
    if !repeat {
        return if start + extent > 0. && start < limit {
            vec![start]
        } else {
            Vec::new()
        };
    }
    let step = (extent + spacing).max(1.);
    let mut pos = start.rem_euclid(step);
    // Start with the earliest overlapping tile. If overlap is excessive, cap the
    // number of supported copies rather than permitting unbounded draw calls.
    pos -= ((pos + extent - 0.001) / step).floor().max(0.) * step;
    let mut result = Vec::new();
    for _ in 0..256 {
        if pos >= limit {
            break;
        }
        if pos + extent > 0. {
            result.push(pos);
        }
        pos += step;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn air_loop_blank_hold_and_flip() {
        let def = Def::parse(
            "[Begin Action 1]\n-1,-1,0,0,2\nLoopstart\n1,0,3,-2,3,H,AS128D256\n1,1,0,0,1\n[Begin Action 2]\n1,0,0,0,1\n1,1,0,0,-1\n1,2,0,0,3",
        );
        let a = animations(&def);
        assert_eq!(a[&1].frame_at(0).sprite, None);
        assert_eq!(a[&1].frame_at(2).sprite, Some(SpriteId(1, 0)));
        assert!(a[&1].frame_at(2).flip_x);
        assert_eq!(a[&1].frame_at(2).blend, Some(Blend::Add(128)));
        assert_eq!(a[&1].frame_at(5).sprite, Some(SpriteId(1, 1)));
        assert_eq!(a[&1].frame_at(6).sprite, Some(SpriteId(1, 0)));
        assert_eq!(a[&2].frame_at(999).sprite, Some(SpriteId(1, 1)));
        assert_eq!(a[&1].frame_index_offset(2, -1), 2);
        assert_eq!(a[&1].frame_index_offset(5, 1), 1);
        assert_eq!(a[&1].frame_index_offset(0, -1), 2);
        assert_eq!(a[&2].frame_index_offset(999, 1), 1);
        assert_eq!(a[&2].frame_index_offset(0, -1), 1);
        assert_eq!(a[&2].frame_index_offset(1, -1), 0);
    }
    #[test]
    fn trigger_clock_preserves_cycle_end_without_delaying_rendering() {
        let actions = animations(&Def::parse(
            "[Begin Action 1]\n1,0,0,0,2\nLoopStart\n1,1,0,0,2\n1,2,0,0,3\n[Begin Action 2]\n2,0,0,0,2\n[Begin Action 3]\n3,0,0,0,2\n3,1,0,0,-1",
        ));
        let a = &actions[&1];
        for (tick, trigger, frame) in [
            (0, 0, 0),
            (2, 2, 1),
            (4, 4, 2),
            (6, 6, 2),
            (7, 7, 1),
            (8, 3, 1),
            (9, 4, 2),
            (12, 7, 1),
        ] {
            assert_eq!(a.trigger_tick(tick), trigger);
            assert_eq!(a.frame_index_at(tick), frame);
            assert_eq!(a.anim_time(tick), trigger as i32 - 7);
        }
        let full_loop = &actions[&2];
        assert_eq!(full_loop.trigger_tick(0), 0);
        assert_eq!(full_loop.trigger_tick(2), 2);
        assert_eq!(full_loop.trigger_tick(3), 1);
        let held = &actions[&3];
        assert_eq!(held.trigger_tick(100), 100);
        assert_eq!(held.anim_time(0), 1);
        assert_eq!(held.anim_time(100), 101);
        assert_eq!(held.frame_index_at(100), 1);
    }

    #[test]
    fn glued_action_header_keeps_numeric_frame_duration() {
        let def = Def::parse(
            "[Begin Action 001]\n1,0,0,0,6[Begin Action 001]\n1,1,0,0,6\n[Begin Action 0]\n0,0,0,0,2",
        );
        let a = animations(&def);
        assert_eq!(a[&1].frames.len(), 2);
        assert_eq!(a[&1].frames[0].duration, 6);
        assert_eq!(a[&1].frame_at(0).sprite, Some(SpriteId(1, 0)));
        assert_eq!(a[&1].frame_at(6).sprite, Some(SpriteId(1, 1)));
    }
    #[test]
    fn duplicate_air_actions_keep_first_parseable_definition() {
        let def = Def::parse(
            "[Begin Action 0]\n1,2,0,0,3\n1,3,0,0,4\n[Begin Action 0]\n5,6,0,0,0\n[Begin Action 7]\n; empty\n[Begin Action 7]\n9,2,0,0,-1",
        );
        let all = animations(&def);
        for a in [&all[&0], &animation(&def, 0).unwrap()] {
            assert_eq!(a.frames.len(), 2);
            assert_eq!(a.frame_at(0).sprite, Some(SpriteId(1, 2)));
            assert_eq!(a.frame_at(3).sprite, Some(SpriteId(1, 3)));
            assert_eq!(a.frame_at(7).sprite, Some(SpriteId(1, 2)));
        }
        assert_eq!(all[&7].frame_at(0).sprite, Some(SpriteId(9, 2)));
        assert_eq!(
            animation(&def, 7).unwrap().frame_at(0).sprite,
            Some(SpriteId(9, 2))
        );
    }
    #[test]
    fn repeated_layers_remain_in_file_order_and_tile_is_bounded() {
        let def = Def::parse(
            "[TitleBG 0]\ntype=normal\nspriteno=1,1\n[TitleBG 0]\ntype=normal\nspriteno=1,2\n[TitleBG 1]\ntype=bogus",
        );
        let s = Scene::title(&def);
        assert_eq!(s.layers.len(), 2);
        assert_eq!(s.layers[0].source, LayerSource::Sprite(SpriteId(1, 1)));
        assert_eq!(s.layers[1].source, LayerSource::Sprite(SpriteId(1, 2)));
        assert_eq!(s.warnings.len(), 1);
        assert_eq!(tile_axis(-3., 10., 0., 25., true), vec![-3., 7., 17.]);
        assert!(tile_axis(0., 1., -1., 10000., true).len() <= 256);
    }
}
