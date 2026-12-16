//! Bounded, read-only AIR preview preparation. No player state or scripts run.
//! Each unique visual frame is rasterized once on a background worker, with
//! one stable world-space bounding box so the character's feet do not jitter.
use crate::{
    preview_disk::Pixels,
    scene::{Animation, Blend, Frame},
    sprite_file::Id,
    stage_scene::Bitmap,
};
use std::collections::{BTreeMap, BTreeSet};

pub const PORTRAIT_BYTES: usize = 4 * 1024 * 1024;
const RAW_BYTES: usize = 16 * 1024 * 1024;
const MAX_VISUALS: usize = 128;
const MAX_FRAMES: usize = 1024;
const MAX_EXTENT: i32 = 32_768;
const MAX_WIDTH: u32 = 240;
const MAX_HEIGHT: u32 = 200;

pub struct PortraitFrame {
    pub pixels: Pixels,
    pub blend: Blend,
}

pub struct PortraitAnimation {
    action: i32,
    timeline: Animation,
    // None preserves explicit AIR blank frames, rather than using a stale
    // sprite or static portrait during a blank animation frame.
    frame_map: Vec<Option<usize>>,
    frames: Vec<PortraitFrame>,
    size: (u32, u32),
    bytes: usize,
}
impl PortraitAnimation {
    pub fn action(&self) -> i32 {
        self.action
    }
    pub fn size(&self) -> (u32, u32) {
        self.size
    }
    pub fn bytes(&self) -> usize {
        self.bytes
    }
    pub fn visual_count(&self) -> usize {
        self.frames.len()
    }
    pub fn moving(&self) -> bool {
        self.frames.len() > 1
            || self
                .timeline
                .frames
                .iter()
                .any(|f| f.duration != 0 && f.sprite.is_none())
    }
    pub fn visual_at(&self, tick: u64) -> Option<usize> {
        self.frame_map[self.timeline.frame_index_at(tick)]
    }
    pub fn frame(&self, visual: usize) -> Option<&PortraitFrame> {
        self.frames.get(visual)
    }
}

#[derive(Clone, Copy, Debug)]
struct Bounds {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}
impl Bounds {
    fn frame(f: &Frame, b: &Bitmap) -> Self {
        let (w, h) = b.size();
        let (ax, ay) = b.axis();
        let (w, h) = (w as i32, h as i32);
        let ax = if f.flip_x {
            w - i32::from(ax)
        } else {
            i32::from(ax)
        };
        let ay = if f.flip_y {
            h - i32::from(ay)
        } else {
            i32::from(ay)
        };
        let left = f.x - ax;
        let top = f.y - ay;
        Self {
            left,
            top,
            right: left + w,
            bottom: top + h,
        }
    }
    fn union(self, b: Self) -> Self {
        Self {
            left: self.left.min(b.left),
            top: self.top.min(b.top),
            right: self.right.max(b.right),
            bottom: self.bottom.max(b.bottom),
        }
    }
}
fn check_cancel(cancelled: &mut impl FnMut() -> bool) -> Result<(), String> {
    if cancelled() {
        Err("Cancelled".into())
    } else {
        Ok(())
    }
}
fn visual_key(frame: Frame) -> Frame {
    // Duration belongs to the timeline, not the rendered pixels.
    Frame {
        duration: 0,
        ..frame
    }
}
pub fn prepare(
    action: i32,
    timeline: Animation,
    mut decode: impl FnMut(Id) -> Result<Bitmap, String>,
    mut cancelled: impl FnMut() -> bool,
) -> Result<Option<PortraitAnimation>, String> {
    if timeline.frames.len() > MAX_FRAMES {
        return Err("Preview AIR frame limit exceeded".into());
    }
    let mut unique = Vec::new();
    let mut frame_map = Vec::with_capacity(timeline.frames.len());
    let mut ids = BTreeSet::new();
    for f in &timeline.frames {
        // Zero-time AIR elements never constitute a visible pose.
        let Some(sprite) = f.sprite.filter(|_| f.duration != 0) else {
            frame_map.push(None);
            continue;
        };
        let key = visual_key(*f);
        let i = match unique.iter().position(|v| *v == key) {
            Some(i) => i,
            None => {
                if unique.len() >= MAX_VISUALS {
                    return Err("Preview visual frame limit exceeded".into());
                }
                unique.push(key);
                ids.insert(Id(sprite.0, sprite.1));
                unique.len() - 1
            }
        };
        frame_map.push(Some(i));
    }
    // A valid stationary idle is still a stance, even if it never changes.
    // Only blank/zero-time actions fall back to the authored portrait.
    if unique.is_empty() {
        return Ok(None);
    }
    let mut bitmaps = BTreeMap::new();
    let mut raw_bytes = 0;
    for id in ids {
        check_cancel(&mut cancelled)?;
        let b = decode(id).map_err(|e| format!("Preview sprite {},{}: {e}", id.0, id.1))?;
        raw_bytes += b.bytes();
        if raw_bytes > RAW_BYTES {
            return Err("Preview source pixel budget exceeded".into());
        }
        bitmaps.insert(id, b);
    }
    let bitmap = |f: &Frame| {
        let id = f.sprite.expect("visual sprite");
        &bitmaps[&Id(id.0, id.1)]
    };
    let union = unique
        .iter()
        .map(|f| Bounds::frame(f, bitmap(f)))
        .reduce(Bounds::union)
        .ok_or("No preview bounds")?;
    let world_w = union.right - union.left;
    let world_h = union.bottom - union.top;
    if world_w <= 0 || world_h <= 0 || world_w > MAX_EXTENT || world_h > MAX_EXTENT {
        return Err("Preview geometry exceeds bounds".into());
    }
    let aspect_scale = (MAX_WIDTH as f64 / world_w as f64)
        .min(MAX_HEIGHT as f64 / world_h as f64)
        .min(1.);
    // More unique frames get a smaller canvas, so even long idle cycles
    // stay bounded rather than silently skipping animation frames.
    let byte_scale =
        ((PORTRAIT_BYTES / (4 * unique.len())) as f64 / (world_w as f64 * world_h as f64)).sqrt();
    let scale = aspect_scale.min(byte_scale);
    let mut w = ((world_w as f64 * scale).floor() as u32).max(1);
    let mut h = ((world_h as f64 * scale).floor() as u32).max(1);
    while w as usize * h as usize * 4 * unique.len() > PORTRAIT_BYTES {
        if w >= h && w > 1 {
            w -= 1;
        } else if h > 1 {
            h -= 1;
        } else {
            return Err("Preview frame budget exceeded".into());
        }
    }
    let (sx, sy) = (world_w as f64 / w as f64, world_h as f64 / h as f64);
    let mut frames = Vec::with_capacity(unique.len());
    for f in &unique {
        check_cancel(&mut cancelled)?;
        let b = bitmap(f);
        let bounds = Bounds::frame(f, b);
        let (bw, bh) = b.size();
        let mut rgba = vec![0; w as usize * h as usize * 4];
        for y in 0..h {
            let iy = (union.top as f64 + (y as f64 + 0.5) * sy - bounds.top as f64).floor() as i32;
            if iy < 0 || iy >= bh as i32 {
                continue;
            }
            let iy = if f.flip_y { bh as i32 - 1 - iy } else { iy };
            for x in 0..w {
                let ix =
                    (union.left as f64 + (x as f64 + 0.5) * sx - bounds.left as f64).floor() as i32;
                if ix < 0 || ix >= bw as i32 {
                    continue;
                }
                let ix = if f.flip_x { bw as i32 - 1 - ix } else { ix };
                let pixel = b.pixel(ix as usize, iy as usize, true);
                let at = (y as usize * w as usize + x as usize) * 4;
                rgba[at..at + 4].copy_from_slice(&pixel);
            }
        }
        frames.push(PortraitFrame {
            pixels: Pixels {
                width: w,
                height: h,
                rgba,
            },
            blend: f.blend.unwrap_or(Blend::Normal),
        });
    }
    check_cancel(&mut cancelled)?;
    let bytes = w as usize * h as usize * 4 * frames.len();
    Ok(Some(PortraitAnimation {
        action,
        timeline,
        frame_map,
        frames,
        size: (w, h),
        bytes,
    }))
}
