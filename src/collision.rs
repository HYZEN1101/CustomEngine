//! AIR collision metadata. Rectangles are authored relative to the player axis;
//! no sprite decoding or hit resolution is performed here.
use std::sync::Arc;

pub const MAX_BOXES_PER_KIND: usize = 64;
pub(crate) const MAX_DECLARED_BOXES: usize = 131_072;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CollisionBox {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldBox {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}
impl WorldBox {
    pub fn overlaps(self, other: Self) -> bool {
        self.left <= other.right
            && other.left <= self.right
            && self.top <= other.bottom
            && other.top <= self.bottom
    }
}

impl CollisionBox {
    pub fn project(self, axis: (f32, f32), scale: (f32, f32), flip: (bool, bool)) -> WorldBox {
        let sx = if flip.0 { -scale.0 } else { scale.0 };
        let sy = if flip.1 { -scale.1 } else { scale.1 };
        let x1 = axis.0 + self.left as f32 * sx;
        let x2 = axis.0 + self.right as f32 * sx;
        let y1 = axis.1 + self.top as f32 * sy;
        let y2 = axis.1 + self.bottom as f32 * sy;
        WorldBox {
            left: x1.min(x2),
            right: x1.max(x2),
            top: y1.min(y2),
            bottom: y1.max(y2),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct FrameCollision {
    pub attack: Arc<[CollisionBox]>,
    pub hurt: Arc<[CollisionBox]>,
}

#[derive(Default)]
struct Kind {
    defaults: Arc<[CollisionBox]>,
    pending: Option<Arc<[CollisionBox]>>,
    editing: Option<(bool, Vec<Option<CollisionBox>>)>,
}
impl Kind {
    fn finish(&mut self) {
        if let Some((default, slots)) = self.editing.take() {
            let boxes: Arc<[_]> = slots.into_iter().flatten().collect::<Vec<_>>().into();
            if default {
                self.defaults = boxes;
            } else {
                self.pending = Some(boxes);
            }
        }
    }
    fn frame(&mut self) -> Arc<[CollisionBox]> {
        self.finish();
        self.pending.take().unwrap_or_else(|| self.defaults.clone())
    }
}

#[derive(Default)]
pub(crate) struct CollisionParser {
    kinds: [Kind; 2],
}
impl CollisionParser {
    // Count declarations limit the accepted indices, and an explicit zero is
    // a real override (not an instruction to inherit the previous default).
    pub(crate) fn row(&mut self, line: &str, budget: &mut usize) {
        let line = line.to_ascii_lowercase();
        let Some(tail) = line.strip_prefix("clsn") else {
            return;
        };
        let (i, tail) = if let Some(t) = tail.strip_prefix('1') {
            (0, t)
        } else if let Some(t) = tail.strip_prefix('2') {
            (1, t)
        } else {
            return;
        };
        let k = &mut self.kinds[i];
        let tail = tail.trim();
        if let Some((name, count)) = tail.split_once(':') {
            let default = name.trim() == "default";
            if !default && !name.trim().is_empty() {
                return;
            }
            k.finish();
            let count = count
                .trim()
                .parse::<usize>()
                .ok()
                .filter(|n| *n <= MAX_BOXES_PER_KIND && *n <= *budget)
                .unwrap_or(0);
            *budget -= count;
            k.editing = Some((default, vec![None; count]));
        } else if let Some((index, values)) = tail.split_once('=') {
            let Some(index) = index
                .trim()
                .strip_prefix('[')
                .and_then(|s| s.strip_suffix(']'))
                .and_then(|s| s.trim().parse::<usize>().ok())
            else {
                return;
            };
            let Some((_, slots)) = &mut k.editing else {
                return;
            };
            let Some(slot) = slots.get_mut(index) else {
                return;
            };
            let mut values = values.split(',').map(|v| v.trim().parse::<i32>().ok());
            let mut coords = [0; 4];
            for c in &mut coords {
                let Some(Some(n)) = values.next() else { return };
                *c = n.clamp(-32768, 32767);
            }
            if values.next().is_some() {
                return;
            }
            let [x1, y1, x2, y2] = coords;
            *slot = Some(CollisionBox {
                left: x1.min(x2),
                top: y1.min(y2),
                right: x1.max(x2),
                bottom: y1.max(y2),
            });
        }
    }
    pub(crate) fn frame(&mut self) -> FrameCollision {
        FrameCollision {
            attack: self.kinds[0].frame(),
            hurt: self.kinds[1].frame(),
        }
    }
}
