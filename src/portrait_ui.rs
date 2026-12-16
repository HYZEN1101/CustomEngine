//! Highlighted fighter and match-review AIR previews. Content decoding and
//! rasterization happen off-thread; only visible frames reach SDL textures.
use crate::preview_ui::sprite_bitmap;
use custom_engine::{
    catalog::Catalog,
    diagnostics::Logger,
    menu::{COLUMNS, Menu, Screen},
    palette::{self, PaletteInfo},
    portrait::{self, PORTRAIT_BYTES, PortraitAnimation},
    preview_data::{self, Kind},
    preview_jobs::{Claim, WorkQueue},
    scene::Blend,
    sprite_file::ArchiveCache,
};
use sdl3::{
    pixels::PixelFormat,
    render::{BlendMode, FRect, ScaleMode, Texture, TextureCreator, WindowCanvas},
    video::WindowContext,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::Ordering,
        mpsc::{self, Receiver},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const CPU_BUDGET: usize = 24 * 1024 * 1024;
const ENTRIES: usize = 64;
const RESULTS: usize = 2;

pub type PortraitKey = (usize, Option<u16>);
type Selection = (
    Screen,
    usize,
    [Option<usize>; 2],
    bool,
    Option<u16>,
    [Option<u16>; 2],
);
struct Loaded {
    key: PortraitKey,
    name: String,
    palette: PaletteInfo,
    animation: Result<Option<PortraitAnimation>, String>,
    cancelled: bool,
    elapsed: Duration,
}
fn load(root: &Path, claim: Claim<PortraitKey, PathBuf>, archives: &ArchiveCache) -> Loaded {
    let start = Instant::now();
    let cancel = || claim.cancel.load(Ordering::Acquire);
    let mut name = String::new();
    let mut palette = PaletteInfo::default();
    let animation = (|| {
        if cancel() {
            return Err("Cancelled".into());
        }
        let (label, prepared) = preview_data::prepare(root, &claim.value, Kind::Large);
        name = label;
        let prepared = prepared?;
        let candidates = prepared.portrait_candidates(root, cancel)?;
        if cancel() {
            return Err("Cancelled".into());
        }
        let (mut sprites, _) = prepared.open(Some(archives))?;
        palette = palette::configure(
            root,
            &claim.value,
            prepared.definition(),
            &mut sprites,
            claim.key.1,
            cancel,
        )?;
        if candidates.is_empty() {
            return Ok(None);
        }
        let mut failed = Vec::new();
        for (id, action) in candidates {
            if cancel() {
                return Err("Cancelled".into());
            }
            match portrait::prepare(
                id,
                action,
                |id| {
                    let index = sprites.find(id).ok_or("Sprite not found")?;
                    sprite_bitmap(&mut sprites, index)
                },
                cancel,
            ) {
                Ok(Some(p)) => return Ok(Some(p)),
                Ok(None) => failed.push(format!("action {id}: no displayable stance")),
                Err(e) => failed.push(format!("action {id}: {e}")),
            }
        }
        if cancel() {
            return Err("Cancelled".into());
        }
        Err(failed.join("; "))
    })();
    Loaded {
        key: claim.key,
        name,
        palette,
        animation,
        cancelled: cancel(),
        elapsed: start.elapsed(),
    }
}

struct Cached {
    name: String,
    palette: PaletteInfo,
    animation: Option<PortraitAnimation>,
    last: u64,
}
struct Playback<'a> {
    texture: Texture<'a>,
    visual: Option<usize>,
    initialized: bool,
    started: Instant,
    size: (u32, u32),
}
impl<'a> Playback<'a> {
    fn new(
        creator: &'a TextureCreator<WindowContext>,
        animation: &PortraitAnimation,
    ) -> Result<Self, String> {
        let (w, h) = animation.size();
        let mut texture = creator
            .create_texture_streaming(PixelFormat::RGBA32, w, h)
            .map_err(|e| e.to_string())?;
        texture.set_scale_mode(ScaleMode::Nearest);
        texture.set_blend_mode(BlendMode::Blend);
        Ok(Self {
            texture,
            visual: None,
            initialized: false,
            started: Instant::now(),
            size: (w, h),
        })
    }
    /// AIR durations use a 60 Hz timeline, independent of paint frequency.
    /// Upload only when the visual actually changed, and preserve blank frames.
    fn update(&mut self, animation: &PortraitAnimation) -> Result<bool, String> {
        let tick =
            (self.started.elapsed().as_nanos() * 60 / 1_000_000_000).min(u64::MAX as u128) as u64;
        let visual = animation.visual_at(tick);
        if self.initialized && self.visual == visual {
            return Ok(false);
        }
        if let Some(index) = visual {
            let frame = animation.frame(index).ok_or("Invalid preview frame")?;
            self.texture
                .update(None, &frame.pixels.rgba, frame.pixels.width as usize * 4)
                .map_err(|e| e.to_string())?;
            match frame.blend {
                Blend::Normal => {
                    self.texture.set_blend_mode(BlendMode::Blend);
                    self.texture.set_alpha_mod(255);
                }
                Blend::Add(a) => {
                    self.texture.set_blend_mode(BlendMode::Add);
                    self.texture.set_alpha_mod(a);
                }
                Blend::Alpha(a) => {
                    self.texture.set_blend_mode(BlendMode::Blend);
                    self.texture.set_alpha_mod(a);
                }
            }
        }
        self.visual = visual;
        self.initialized = true;
        Ok(visual.is_some())
    }
    fn draw(
        &self,
        canvas: &mut WindowCanvas,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    ) -> Result<(), String> {
        if self.visual.is_none() {
            return Ok(());
        }
        let scale = (w / self.size.0 as f32).min(h / self.size.1 as f32);
        let (dw, dh) = (self.size.0 as f32 * scale, self.size.1 as f32 * scale);
        canvas
            .copy(
                &self.texture,
                None,
                FRect::new(x + (w - dw) * 0.5, y + (h - dh) * 0.5, dw, dh),
            )
            .map_err(|e| e.to_string())
    }
}

#[derive(Default)]
struct Metrics {
    loaded: u64,
    static_only: u64,
    failed: u64,
    cancelled: u64,
    evicted: u64,
    hits: u64,
    misses: u64,
    uploads: u64,
    load_time: Duration,
}
pub struct PortraitPreviews<'a> {
    creator: &'a TextureCreator<WindowContext>,
    queue: Arc<WorkQueue<PortraitKey, PathBuf>>,
    receive: Option<Receiver<Loaded>>,
    worker: Option<JoinHandle<()>>,
    entries: BTreeMap<PortraitKey, Cached>,
    active: BTreeMap<PortraitKey, Playback<'a>>,
    visible: Vec<PortraitKey>,
    wanted_protected: BTreeSet<PortraitKey>,
    selection: Option<Selection>,
    dirty: bool,
    serial: u64,
    bytes: usize,
    metrics: Metrics,
    last_report: Instant,
    last_activity: (u64, u64, u64, u64, u64, u64, u64),
}
impl Drop for PortraitPreviews<'_> {
    fn drop(&mut self) {
        self.queue.stop();
        drop(self.receive.take());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn valid(catalog: &Catalog, index: usize) -> bool {
    catalog
        .slots
        .get(index)
        .is_some_and(|s| !s.empty && s.resolved.is_some())
}
fn targets(catalog: &Catalog, menu: &Menu) -> (Vec<PortraitKey>, Vec<PortraitKey>) {
    if !menu.animate {
        return (Vec::new(), Vec::new());
    }
    let mut visible = Vec::new();
    match menu.screen {
        Screen::FighterOne | Screen::FighterTwo => {
            if valid(catalog, menu.cursor) {
                visible.push((menu.cursor, menu.palette));
            }
        }
        Screen::Review => {
            for (player, i) in menu.fighters.iter().enumerate() {
                if let Some(i) = *i {
                    let key = (i, menu.fighter_palettes[player]);
                    if valid(catalog, i) && !visible.contains(&key) {
                        visible.push(key);
                    }
                }
            }
        }
        _ => {}
    }
    let mut desired = visible.clone();
    if matches!(
        menu.screen,
        Screen::FighterTwo | Screen::Stage | Screen::Review
    ) {
        for (player, i) in menu.fighters.iter().enumerate() {
            if let Some(i) = *i {
                let key = (i, menu.fighter_palettes[player]);
                if valid(catalog, i) && !desired.contains(&key) {
                    desired.push(key);
                }
            }
        }
    }
    // A handful of adjacent valid slots, not the entire roster. Vertical
    // navigation across the grid gets the same warm-up opportunity.
    if matches!(menu.screen, Screen::FighterOne | Screen::FighterTwo) {
        let count = catalog.slots.len();
        if count > 0 {
            for d in [1isize, -1, 2, -2, COLUMNS as isize, -(COLUMNS as isize)] {
                let i = (menu.cursor as isize + d).rem_euclid(count as isize) as usize;
                if valid(catalog, i) && !desired.iter().any(|key| key.0 == i) {
                    desired.push((i, None));
                }
            }
        }
    }
    desired.truncate(CPU_BUDGET / PORTRAIT_BYTES);
    (visible, desired)
}

impl<'a> PortraitPreviews<'a> {
    pub fn new(
        root: &Path,
        creator: &'a TextureCreator<WindowContext>,
        archives: Arc<ArchiveCache>,
        log: &mut Logger,
    ) -> Self {
        let queue = Arc::<WorkQueue<PortraitKey, PathBuf>>::default();
        let (send, receive) = mpsc::sync_channel(RESULTS);
        let q = Arc::clone(&queue);
        let root = root.to_owned();
        let worker = thread::spawn(move || {
            while let Some(claim) = q.claim() {
                let result = load(&root, claim, &archives);
                if send.send(result).is_err() {
                    break;
                }
            }
        });
        log.info(format!("Animated portraits: 60 Hz AIR timeline, independent loader, {} MiB per animation / {} MiB retained frame cache; only visible previews upload textures",PORTRAIT_BYTES/1048576,CPU_BUDGET/1048576));
        Self {
            creator,
            queue,
            receive: Some(receive),
            worker: Some(worker),
            entries: BTreeMap::new(),
            active: BTreeMap::new(),
            visible: Vec::new(),
            wanted_protected: BTreeSet::new(),
            selection: None,
            dirty: true,
            serial: 0,
            bytes: 0,
            metrics: Metrics::default(),
            last_report: Instant::now(),
            last_activity: (0, 0, 0, 0, 0, 0, 0),
        }
    }
    fn remove(&mut self, index: PortraitKey) {
        if let Some(entry) = self.entries.remove(&index) {
            self.bytes -= entry.animation.as_ref().map_or(0, PortraitAnimation::bytes);
        }
    }
    fn room(&mut self, added: usize) -> bool {
        while self.bytes + added > CPU_BUDGET || self.entries.len() >= ENTRIES {
            let victim = self
                .entries
                .iter()
                .filter(|(i, _)| !self.wanted_protected.contains(i))
                .min_by_key(|(_, e)| e.last)
                .map(|(&i, _)| i);
            let Some(victim) = victim else {
                return false;
            };
            self.remove(victim);
            self.metrics.evicted += 1;
        }
        true
    }
    fn requests(&mut self, catalog: &Catalog, menu: &Menu) {
        let selection = (
            menu.screen,
            menu.cursor,
            menu.fighters,
            menu.animate,
            menu.palette,
            menu.fighter_palettes,
        );
        if !self.dirty && self.selection == Some(selection) {
            return;
        }
        self.dirty = false;
        self.selection = Some(selection);
        let (visible, desired) = targets(catalog, menu);
        for &index in &visible {
            if !self.visible.contains(&index) {
                if self.entries.contains_key(&index) {
                    self.metrics.hits += 1;
                } else {
                    self.metrics.misses += 1;
                }
            }
        }
        self.visible = visible;
        // Protect the whole bounded working set so prefetch cannot thrash
        // when every animation is near its individual pixel budget.
        self.wanted_protected = desired.iter().copied().collect();
        self.active.retain(|i, _| self.visible.contains(i));
        let desired: Vec<_> = desired
            .into_iter()
            .filter(|i| !self.entries.contains_key(i))
            .filter_map(|i| Some((i, catalog.slots.get(i.0)?.resolved.clone()?)))
            .collect();
        self.queue.replace(desired);
        if let Some(&key) = self.visible.first() {
            self.queue.prioritize(key);
        }
    }
    pub fn update(&mut self, catalog: &Catalog, menu: &Menu, log: &mut Logger) {
        self.requests(catalog, menu);
        // Consuming at most two results keeps the UI work bounded.
        for _ in 0..RESULTS {
            let Some(done) = self.receive.as_ref().and_then(|r| r.try_recv().ok()) else {
                break;
            };
            self.queue.ack(done.key);
            self.dirty = true;
            let Loaded {
                key,
                name,
                palette,
                animation,
                cancelled,
                elapsed,
            } = done;
            // The cancel flag can be set after a worker sends a result.
            // A finished prefetch is still valid for its exact key and can
            // be cached; never draw it for a different key.
            if cancelled {
                self.metrics.cancelled += 1;
                continue;
            }
            self.metrics.load_time += elapsed;
            let animation = match animation {
                Ok(Some(a)) => {
                    self.metrics.loaded += 1;
                    if self.visible.contains(&key) {
                        log.info(format!(
                            "Animated portrait {}: action {}, {} visuals, {:.2} MiB, {}x{}, palette {:?}",
                            key.0 + 1,
                            a.action(),
                            a.visual_count(),
                            a.bytes() as f64 / 1048576.,
                            a.size().0,
                            a.size().1,
                            palette.chosen
                        ));
                    }
                    Some(a)
                }
                Ok(None) => {
                    self.metrics.static_only += 1;
                    None
                }
                Err(e) => {
                    self.metrics.failed += 1;
                    if self.visible.contains(&key) {
                        log.info(format!(
                            "Animated portrait {}: using static fallback ({e})",
                            key.0 + 1
                        ));
                    }
                    None
                }
            };
            let bytes = animation.as_ref().map_or(0, PortraitAnimation::bytes);
            self.remove(key);
            if self.room(bytes) {
                self.serial = self.serial.saturating_add(1);
                self.bytes += bytes;
                self.entries.insert(
                    key,
                    Cached {
                        name,
                        palette,
                        animation,
                        last: self.serial,
                    },
                );
            }
        }
        for &key in &self.visible {
            let Some(entry) = self.entries.get_mut(&key) else {
                continue;
            };
            self.serial = self.serial.saturating_add(1);
            entry.last = self.serial;
            let Some(animation) = entry.animation.as_ref() else {
                continue;
            };
            let result = (|| {
                if let std::collections::btree_map::Entry::Vacant(e) = self.active.entry(key) {
                    e.insert(Playback::new(self.creator, animation)?);
                }
                self.active
                    .get_mut(&key)
                    .expect("active preview")
                    .update(animation)
            })();
            match result {
                Ok(true) => self.metrics.uploads += 1,
                Ok(false) => {}
                Err(e) => {
                    log.info(format!(
                        "Animated portrait {} upload failed, static fallback: {e}",
                        key.0 + 1
                    ));
                    self.active.remove(&key);
                    self.bytes -= animation.bytes();
                    entry.animation = None;
                    self.metrics.failed += 1;
                }
            }
        }
        let activity = self.activity();
        if activity != self.last_activity && self.last_report.elapsed() >= Duration::from_secs(2) {
            self.report(log);
        }
    }
    fn activity(&self) -> (u64, u64, u64, u64, u64, u64, u64) {
        let m = &self.metrics;
        (
            m.loaded,
            m.static_only,
            m.failed,
            m.cancelled,
            m.uploads,
            m.hits,
            m.misses,
        )
    }
    pub fn report(&mut self, log: &mut Logger) {
        if self.activity() == self.last_activity {
            return;
        }
        let m = &self.metrics;
        let (queued, active) = self.queue.counts();
        let mean =
            m.load_time.as_secs_f64() * 1000. / (m.loaded + m.static_only + m.failed).max(1) as f64;
        log.info(format!("Animated portrait stats: loaded={}, static={}, failed={}, cancelled={}, selection hits={}, misses={}, evicted={}, queued={queued}, active={active}; retained={:.2} MiB, active textures={}, frame uploads={}, mean load={mean:.2} ms",
            m.loaded,m.static_only,m.failed,m.cancelled,m.hits,m.misses,m.evicted,self.bytes as f64/1048576.,self.active.len(),m.uploads));
        self.last_activity = self.activity();
        self.last_report = Instant::now();
    }
    /// Returns true for a live preview, including an intentional AIR blank.
    pub fn draw(
        &self,
        canvas: &mut WindowCanvas,
        key: PortraitKey,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    ) -> Result<bool, String> {
        let Some(p) = self.active.get(&key) else {
            return Ok(false);
        };
        p.draw(canvas, x, y, w, h)?;
        Ok(true)
    }
    pub fn moving(&self, key: PortraitKey) -> bool {
        self.entries
            .get(&key)
            .and_then(|e| e.animation.as_ref())
            .is_some_and(PortraitAnimation::moving)
    }
    pub fn palette_info(&self, key: PortraitKey) -> Option<&PaletteInfo> {
        self.entries.get(&key).map(|e| &e.palette).or_else(|| {
            self.entries
                .iter()
                .find(|(other, _)| other.0 == key.0)
                .map(|(_, e)| &e.palette)
        })
    }
    pub fn prepared(&self, key: PortraitKey) -> bool {
        self.entries.contains_key(&key)
    }
    pub fn palette_number(&self, key: PortraitKey) -> Option<u16> {
        if let Some(entry) = self.entries.get(&key) {
            return entry.palette.chosen;
        }
        key.1
            .or_else(|| self.palette_info(key).and_then(|p| p.default))
    }
    pub fn next_palette(&self, key: PortraitKey, delta: isize) -> Option<u16> {
        let info = self.palette_info(key)?;
        if info.slots.len() < 2 {
            return None;
        }
        let current = key.1.or(info.default)?;
        let i = info.slots.iter().position(|&n| n == current).unwrap_or(0);
        Some(info.slots[(i as isize + delta).rem_euclid(info.slots.len() as isize) as usize])
    }
    pub fn name(&self, key: PortraitKey) -> Option<&str> {
        self.entries
            .get(&key)
            .map(|e| e.name.as_str())
            .filter(|s| !s.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use custom_engine::catalog::Slot;
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "ce-portrait-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir_all(root.join("chars/a")).unwrap();
            // Original two-pixel indexed raw SFF2 sprite, reused with AIR
            // offsets and flips. No character artwork is bundled.
            let mut b = vec![0u8; 126];
            b[..12].copy_from_slice(b"ElecbyteSpr\0");
            b[13] = 1;
            b[15] = 2;
            for (i, v) in [
                (36, 68u32),
                (40, 1),
                (44, 96),
                (48, 1),
                (52, 112),
                (56, 14),
                (60, 126),
            ] {
                b[i..i + 4].copy_from_slice(&v.to_le_bytes());
            }
            for (i, v) in [(72, 2u16), (74, 1), (100, 3)] {
                b[i..i + 2].copy_from_slice(&v.to_le_bytes());
            }
            b[83] = 8;
            b[84..88].copy_from_slice(&12u32.to_le_bytes());
            b[88..92].copy_from_slice(&2u32.to_le_bytes());
            b[108..112].copy_from_slice(&12u32.to_le_bytes());
            b[112..124].copy_from_slice(&[0, 0, 0, 0, 255, 20, 30, 255, 30, 255, 40, 255]);
            b[124..].copy_from_slice(&[1, 2]);
            std::fs::write(root.join("chars/a/a.sff"), b).unwrap();
            std::fs::write(root.join("chars/a/a.air"),"[Begin Action 0]\n0,0,0,0,1\n0,0,1,0,1,H\n[Begin Action 90]\n0,0,0,0,1\n0,0,2,0,1,H").unwrap();
            std::fs::write(
                root.join("chars/a/a.def"),
                "[Info]\nname=Original Test\n[Files]\nsprite=a.sff\nanim=a.air",
            )
            .unwrap();
            Self(root)
        }
        fn manifest(&self) -> PathBuf {
            self.0.join("chars/a/a.def")
        }
        fn catalog(&self, count: usize) -> Catalog {
            Catalog {
                motif: self.0.join("system.def"),
                sprite_archive: None,
                name: "Fixture".into(),
                slots: (0..count)
                    .map(|i| Slot {
                        reference: format!("Original {i}"),
                        order: None,
                        empty: i == 1,
                        resolved: if i == 1 { None } else { Some(self.manifest()) },
                    })
                    .collect(),
                stages: vec![],
                grid_cells: Some(count),
            }
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn worker_uses_idle_custom_action_and_static_opt_out() {
        let f = Fixture::new();
        let archives = ArchiveCache::default();
        let request = || Claim {
            key: (0, None),
            value: f.manifest(),
            cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            waited: Duration::ZERO,
        };
        let result = load(&f.0, request(), &archives);
        let a = result.animation.unwrap().unwrap();
        assert_eq!(a.action(), 0);
        assert_eq!(a.visual_count(), 2);
        assert_ne!(
            a.frame(a.visual_at(0).unwrap()).unwrap().pixels.rgba,
            a.frame(a.visual_at(1).unwrap()).unwrap().pixels.rgba
        );
        std::fs::OpenOptions::new()
            .append(true)
            .open(f.manifest())
            .and_then(|mut file| {
                use std::io::Write;
                write!(file, "\n[CustomEngine Preview]\naction=90")
            })
            .unwrap();
        let result = load(&f.0, request(), &archives);
        assert_eq!(result.animation.unwrap().unwrap().action(), 90);
        std::fs::OpenOptions::new()
            .append(true)
            .open(f.manifest())
            .and_then(|mut file| {
                use std::io::Write;
                write!(file, "\naction=-1")
            })
            .unwrap();
        assert!(
            load(&f.0, request(), &archives)
                .animation
                .unwrap()
                .is_none()
        );
    }
    #[test]
    fn worker_resolves_round_one_state_before_common_and_falls_back_on_bad_sprite() {
        let f = Fixture::new();
        let archives = ArchiveCache::default();
        let request = || Claim {
            key: (0, None),
            value: f.manifest(),
            cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            waited: Duration::ZERO,
        };
        let base = f.manifest().parent().unwrap().to_owned();
        std::fs::write(f.manifest(),
            "[Info]\nname=Original Test\n[Files]\nsprite=a.sff\nanim=a.air\nst=state.txt\nstcommon=common.cns").unwrap();
        std::fs::write(base.join("state.txt"), "[Statedef 0]\n[State 0, first]\ntype=ChangeAnim\ntriggerall=roundno=1\ntrigger1=anim!=90 && anim!=5\nvalue=90\n[State 0, later]\ntype=ChangeAnim\ntriggerall=roundno=2\ntrigger1=1\nvalue=91").unwrap();
        std::fs::write(base.join("common.cns"), "[Statedef 0]\nanim=0").unwrap();
        let result = load(&f.0, request(), &archives);
        assert_eq!(result.animation.unwrap().unwrap().action(), 90);
        // The declared action exists but has an invalid sprite: fall back to 0.
        std::fs::write(
            base.join("a.air"),
            "[Begin Action 0]\n0,0,0,0,2\n[Begin Action 90]\n99,99,0,0,2",
        )
        .unwrap();
        let result = load(&f.0, request(), &archives);
        let pose = result.animation.unwrap().unwrap();
        assert_eq!(pose.action(), 0);
        assert!(!pose.moving());
        assert_eq!(pose.visual_count(), 1);
        // An explicit override is not silently replaced.
        std::fs::write(f.manifest(),
            "[Info]\nname=Original Test\n[Files]\nsprite=a.sff\nanim=a.air\nst=state.txt\n[CustomEngine Preview]\naction=90").unwrap();
        assert!(load(&f.0, request(), &archives).animation.is_err());
    }
    #[test]
    fn palette_jobs_are_independent_and_use_def_default() {
        let f = Fixture::new();
        let base = f.manifest().parent().unwrap().to_owned();
        let mut b = std::fs::read(base.join("a.sff")).unwrap();
        b[96..98].copy_from_slice(&1u16.to_le_bytes());
        b[98..100].copy_from_slice(&1u16.to_le_bytes());
        std::fs::write(base.join("a.sff"), b).unwrap();
        let mut act = vec![0; 768];
        // Index 1 and 2 use ACT offsets 762 and 759.
        act[762..765].copy_from_slice(&[11, 22, 33]);
        act[759..762].copy_from_slice(&[44, 55, 66]);
        std::fs::write(base.join("alt.act"), act).unwrap();
        std::fs::write(f.manifest(),"[Info]\nname=Original Test\npal.defaults=2\n[Files]\nsprite=a.sff\nanim=a.air\npal2=alt.act\npal3=missing.act").unwrap();
        let archives = ArchiveCache::default();
        let request = |pal| Claim {
            key: (0, pal),
            value: f.manifest(),
            cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            waited: Duration::ZERO,
        };
        let alt = load(&f.0, request(None), &archives);
        assert_eq!(alt.palette.slots, vec![1, 2]);
        assert_eq!(alt.palette.chosen, Some(2));
        let a = alt.animation.unwrap().unwrap();
        let normal = load(&f.0, request(Some(1)), &archives);
        assert_eq!(normal.palette.chosen, Some(1));
        let b = normal.animation.unwrap().unwrap();
        assert_ne!(
            a.frame(0).unwrap().pixels.rgba,
            b.frame(0).unwrap().pixels.rgba
        );
        assert!(
            a.frame(0)
                .unwrap()
                .pixels
                .rgba
                .chunks_exact(4)
                .any(|c| c == [11, 22, 33, 255])
        );
        let catalog = f.catalog(3);
        let menu = Menu {
            screen: Screen::Review,
            fighters: [Some(0), Some(0)],
            fighter_palettes: [Some(1), Some(2)],
            ..Menu::default()
        };
        let (visible, wanted) = targets(&catalog, &menu);
        assert_eq!(visible, vec![(0, Some(1)), (0, Some(2))]);
        assert_eq!(visible, wanted);
    }
    #[test]
    fn request_set_is_bounded_and_only_shows_valid_selected_fighters() {
        let f = Fixture::new();
        let catalog = f.catalog(20);
        let mut menu = Menu {
            screen: Screen::FighterTwo,
            cursor: 4,
            fighters: [Some(0), None],
            ..Menu::default()
        };
        let (visible, wanted) = targets(&catalog, &menu);
        assert_eq!(visible, vec![(4, None)]);
        assert_eq!(&wanted[..2], &[(4, None), (0, None)]);
        assert!(wanted.len() <= CPU_BUDGET / PORTRAIT_BYTES);
        assert!(!wanted.contains(&(1, None)));
        menu.screen = Screen::Stage;
        menu.fighters[1] = Some(4);
        assert_eq!(
            targets(&catalog, &menu),
            (vec![], vec![(0, None), (4, None)])
        );
        menu.screen = Screen::Review;
        assert_eq!(
            targets(&catalog, &menu),
            (vec![(0, None), (4, None)], vec![(0, None), (4, None)])
        );
        menu.animate = false;
        assert_eq!(targets(&catalog, &menu), (vec![], vec![]));
    }
    #[test]
    #[ignore = "requires SDL dummy video driver"]
    fn animated_portrait_menu_pacing_and_pause() {
        let f = Fixture::new();
        let catalog = f.catalog(4);
        let sdl = sdl3::init().unwrap();
        let video = sdl.video().unwrap();
        let window = video
            .window("Original preview tests", 640, 480)
            .build()
            .unwrap();
        let mut canvas = sdl3::render::create_renderer(window, Some(c"software")).unwrap();
        let creator = canvas.texture_creator();
        let mut log = Logger::open();
        let mut cache =
            PortraitPreviews::new(&f.0, &creator, Arc::new(ArchiveCache::default()), &mut log);
        let mut menu = Menu {
            screen: Screen::FighterOne,
            ..Menu::default()
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            cache.update(&catalog, &menu, &mut log);
            if cache.active.contains_key(&(0, None)) && cache.entries.contains_key(&(2, None)) {
                break;
            }
            assert!(Instant::now() < deadline, "portrait warmup timed out");
            thread::sleep(Duration::from_millis(5));
        }
        let start = Instant::now();
        let uploads = cache.metrics.uploads;
        for _ in 0..90 {
            let tick = Instant::now();
            cache.update(&catalog, &menu, &mut log);
            assert!(
                cache
                    .draw(&mut canvas, (0, None), 10., 10., 180., 180.)
                    .unwrap()
            );
            canvas.present();
            if let Some(delay) = Duration::from_nanos(16_666_667).checked_sub(tick.elapsed()) {
                thread::sleep(delay);
            }
        }
        let fps = (cache.metrics.uploads - uploads) as f64 / start.elapsed().as_secs_f64();
        println!("AIR visual updates per second: {fps:.1}");
        assert!(cache.metrics.uploads - uploads >= 70);
        menu.cursor = 2;
        cache.update(&catalog, &menu, &mut log);
        assert_eq!(cache.active.len(), 1);
        assert!(cache.active.contains_key(&(2, None)));
        assert!(cache.metrics.hits >= 1);
        menu.screen = Screen::Review;
        menu.fighters = [Some(0), Some(2)];
        cache.update(&catalog, &menu, &mut log);
        assert_eq!(cache.active.len(), 2);
        assert!(
            cache
                .draw(&mut canvas, (0, None), 10., 10., 180., 180.)
                .unwrap()
        );
        assert!(
            cache
                .draw(&mut canvas, (2, None), 200., 10., 180., 180.)
                .unwrap()
        );
        menu.animate = false;
        cache.update(&catalog, &menu, &mut log);
        assert!(cache.active.is_empty());
    }
}
