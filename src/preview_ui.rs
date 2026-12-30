//! Asynchronous, bounded menu artwork previews. SDL textures stay on the main thread.
use crate::{content_ui, portrait_ui::PortraitPreviews};
use custom_engine::{
    catalog::Catalog,
    diagnostics::{Logger, process_memory},
    menu::{COLUMNS, Menu, ROSTER_ROWS, STAGE_ROWS, Screen},
    preview_data::{self, Kind},
    preview_disk::{DISK_BUDGET, DiskCache, Pixels},
    preview_jobs::{Cancel, Claim, WorkQueue},
    sprite_file::{ArchiveCache, Image, ImageData, SpriteFile},
    stage_scene::{Bitmap, SCENE_BYTES, StageDefinition, StageInstance, StageScene},
};
use sdl3::{
    pixels::{Color, PixelFormat},
    render::{BlendMode, FPoint, FRect, ScaleMode, Texture, TextureCreator, WindowCanvas},
    sys::{
        iostream::SDL_IOFromConstMem,
        pixels::SDL_PIXELFORMAT_RGBA32,
        surface::{
            SDL_ConvertSurface, SDL_DestroySurface, SDL_LoadPNG_IO, SDL_LockSurface, SDL_Surface,
            SDL_UnlockSurface,
        },
    },
    video::WindowContext,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::Ordering,
        mpsc::{self, Receiver, SyncSender, TrySendError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const GPU_CAP: usize = 8 * 1024 * 1024;
const ENTRIES: usize = 256;
const STAGE_GPU_CAP: usize = 8 * 1024 * 1024;
const STAGE_SCENE_CAP: usize = 48 * 1024 * 1024;
const STAGE_ENTRIES: usize = 32;
const STAGE_DISK_CAP: u64 = 64 * 1024 * 1024;
const STAGE_PREFETCH: usize = 6;
const STAGE_WARMUP: usize = 10;
const STAGE_FRAME: Duration = Duration::from_nanos(16_666_667);
const RESULTS: usize = 8;
const UPLOAD_BUDGET: Duration = Duration::from_millis(3);
const MAX_UPLOADS: usize = 8;

#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Key(Kind, usize);
#[derive(Default)]
struct Timing {
    wait: Duration,
    manifest: Duration,
    disk: Duration,
    index: Duration,
    decode: Duration,
    scale: Duration,
    disk_hit: bool,
    index_hit: bool,
}
struct Done {
    key: Key,
    cancel: Cancel,
    name: String,
    pixels: Result<Pixels, String>,
    timing: Timing,
    scene: Option<Arc<StageScene>>,
    stage_fallback: Option<String>,
    interim: bool,
}

fn cancelled(cancel: &Cancel) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        Err("Cancelled".into())
    } else {
        Ok(())
    }
}

fn load_job(
    root: &Path,
    job: Claim<Key, PathBuf>,
    archives: &ArchiveCache,
    disk: &Mutex<Option<DiskCache>>,
    mut still: impl FnMut(Done),
) -> Done {
    let mut timing = Timing {
        wait: job.waited,
        ..Timing::default()
    };
    let mut name = String::new();
    let mut scene = None;
    let mut stage_fallback = None;
    let result = (|| {
        cancelled(&job.cancel)?;
        let start = Instant::now();
        let (label, prepared) = preview_data::prepare(root, &job.value, job.key.0);
        name = label;
        timing.manifest = start.elapsed();
        let prepared = prepared?;
        cancelled(&job.cancel)?;
        let start = Instant::now();
        let key = prepared.cache_key();
        let limit = job.key.0.limit();
        if let Some(key) = &key
            && let Some(pixels) = disk
                .lock()
                .unwrap()
                .as_mut()
                .and_then(|d| d.get(key, limit))
        {
            timing.disk = start.elapsed();
            timing.disk_hit = true;
            if job.key.0 != Kind::Stage {
                return Ok(pixels);
            }
            // A previously composed still can be presented while we read the
            // stage assets. This is not a completion; the same job continues.
            still(Done {
                key: job.key,
                cancel: Arc::clone(&job.cancel),
                name: name.clone(),
                pixels: Ok(pixels),
                timing: Timing::default(),
                scene: None,
                stage_fallback: None,
                interim: true,
            });
        }
        timing.disk = start.elapsed();
        cancelled(&job.cancel)?;
        let start = Instant::now();
        let (mut sprites, hit) = prepared.open(Some(archives))?;
        timing.index = start.elapsed();
        timing.index_hit = hit;
        cancelled(&job.cancel)?;
        let start = Instant::now();
        if job.key.0 == Kind::Stage {
            let definition = StageDefinition::parse(prepared.definition());
            let loaded = StageScene::load(
                definition,
                |id| {
                    let index = sprites.find(id).ok_or("Sprite not found")?;
                    sprite_bitmap(&mut sprites, index)
                },
                || job.cancel.load(Ordering::Acquire),
            );
            timing.decode = start.elapsed();
            cancelled(&job.cancel)?;
            match loaded {
                Ok(loaded) => {
                    let start = Instant::now();
                    let result = loaded.preview(&StageInstance::new(&loaded));
                    timing.scale = start.elapsed();
                    cancelled(&job.cancel)?;
                    match result {
                        Ok(pixels) => {
                            // Only complete compositions are persisted. Partial
                            // and representative images must never masquerade
                            // as a complete cached stage after a restart.
                            if !timing.disk_hit
                                && loaded.warnings().is_empty()
                                && let Some(key) = &key
                                && prepared.cache_key().as_ref() == Some(key)
                                && let Some(cache) = disk.lock().unwrap().as_mut()
                            {
                                let start = Instant::now();
                                cache.put(key, &pixels, limit);
                                timing.disk += start.elapsed();
                            }
                            cancelled(&job.cancel)?;
                            scene = Some(Arc::new(loaded));
                            return Ok(pixels);
                        }
                        Err(e) => stage_fallback = Some(e),
                    }
                }
                Err(e) => stage_fallback = Some(e),
            }
        }
        let image = prepared.decode(&mut sprites)?;
        timing.decode = start.elapsed();
        cancelled(&job.cancel)?;
        let start = Instant::now();
        let pixels = thumbnail(image, job.key.0)?;
        timing.scale = start.elapsed();
        cancelled(&job.cancel)?;
        let start = Instant::now();
        if job.key.0 != Kind::Stage
            && let Some(key) = &key
            && prepared.cache_key().as_ref() == Some(key)
            && let Some(cache) = disk.lock().unwrap().as_mut()
        {
            cache.put(key, &pixels, limit);
        }
        timing.disk += start.elapsed();
        Ok(pixels)
    })();
    Done {
        key: job.key,
        cancel: job.cancel,
        name,
        pixels: result,
        timing,
        scene,
        stage_fallback,
        interim: false,
    }
}

fn state_dir() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
    };
    base.map(|p| p.join("CustomEngine").join("cache").join("previews-v1"))
}

#[derive(Default)]
struct Stats {
    complete: u64,
    failed: u64,
    cancelled: u64,
    disk_hits: u64,
    index_hits: u64,
    waits: Duration,
    manifest: Duration,
    disk: Duration,
    index: Duration,
    decode: Duration,
    scale: Duration,
    upload: Duration,
    stage_hits: u64,
    stage_misses: u64,
    stage_stills: u64,
    stage_evictions: u64,
}

struct Surface(*mut SDL_Surface);
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SDL_DestroySurface(self.0);
        }
    }
}

fn truecolor_png(bytes: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    // SAFETY: synchronous SDL image decoding; input is live and prevalidated.
    let decoded = unsafe {
        let io = SDL_IOFromConstMem(bytes.as_ptr().cast(), bytes.len());
        if io.is_null() {
            return Err(sdl3::get_error().to_string());
        }
        SDL_LoadPNG_IO(io, true)
    };
    if decoded.is_null() {
        return Err(sdl3::get_error().to_string());
    }
    let input = Surface(decoded);
    // SAFETY: input is an owned live SDL surface; conversion returns a new surface.
    let output = unsafe { SDL_ConvertSurface(input.0, SDL_PIXELFORMAT_RGBA32) };
    if output.is_null() {
        return Err(sdl3::get_error().to_string());
    }
    let surface = Surface(output);
    unsafe {
        if !SDL_LockSurface(surface.0) {
            return Err(sdl3::get_error().to_string());
        }
        let result = (|| {
            let s = &*surface.0;
            if s.w != width as i32
                || s.h != height as i32
                || s.format != SDL_PIXELFORMAT_RGBA32
                || s.pitch < width as i32 * 4
                || s.pitch > 65_536
                || s.pixels.is_null()
            {
                return Err("Unexpected truecolor PNG surface".into());
            }
            let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
            for y in 0..height as usize {
                let row = std::slice::from_raw_parts(
                    s.pixels.cast::<u8>().add(y * s.pitch as usize),
                    width as usize * 4,
                );
                rgba.extend_from_slice(row);
            }
            Ok(rgba)
        })();
        SDL_UnlockSurface(surface.0);
        result
    }
}

pub(crate) fn sprite_bitmap(sprites: &mut SpriteFile, index: usize) -> Result<Bitmap, String> {
    let axis = sprites.axis(index).ok_or("Missing sprite axis")?;
    let image = sprites.decode(index)?;
    let (w, h) = (image.width, image.height);
    let indexed = matches!(
        &image.data,
        ImageData::Indexed(..) | ImageData::IndexedPng(..)
    );
    let mut bitmap = match image.data {
        ImageData::Indexed(indices, palette) => Bitmap::indexed(w, h, axis, indices, palette),
        ImageData::IndexedPng(bytes, palette) => {
            Bitmap::indexed(w, h, axis, content_ui::png_indices(&bytes, w, h)?, palette)
        }
        ImageData::TruecolorPng(bytes) => Bitmap::rgba(w, h, axis, truecolor_png(&bytes, w, h)?),
        ImageData::Rgba(data) => Bitmap::rgba(w, h, axis, data),
    }?;
    if indexed {
        bitmap.palette_source = sprites.palette_source(index);
    }
    Ok(bitmap)
}

fn thumbnail(image: Image, kind: Kind) -> Result<Pixels, String> {
    let (w, h) = (image.width, image.height);
    let count = custom_engine::sprite_decode::dimensions(w as usize, h as usize)?;
    let (max_w, max_h) = kind.limit();
    let scale = (max_w as f64 / w as f64)
        .min(max_h as f64 / h as f64)
        .min(1.);
    let width = (w as f64 * scale).floor().max(1.) as u32;
    let height = (h as f64 * scale).floor().max(1.) as u32;
    let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
    let sample = |out: &mut Vec<u8>, pixel: &dyn Fn(usize) -> [u8; 4]| {
        for y in 0..height {
            let yy = (u64::from(y) * u64::from(h) / u64::from(height)) as usize;
            for x in 0..width {
                let xx = (u64::from(x) * u64::from(w) / u64::from(width)) as usize;
                out.extend_from_slice(&pixel(yy * w as usize + xx));
            }
        }
    };
    let indexed =
        |out: &mut Vec<u8>, indices: Vec<u8>, palette: Vec<[u8; 4]>| -> Result<(), String> {
            if indices.len() != count || palette.len() != 256 {
                return Err("Invalid indexed preview".into());
            }
            sample(out, &|i| palette[usize::from(indices[i])]);
            Ok(())
        };
    let truecolor = |out: &mut Vec<u8>, data: Vec<u8>| -> Result<(), String> {
        if data.len() != count * 4 {
            return Err("Invalid RGBA preview".into());
        }
        sample(out, &|i| data[i * 4..i * 4 + 4].try_into().unwrap());
        Ok(())
    };
    match image.data {
        ImageData::Indexed(indices, palette) => indexed(&mut rgba, indices, palette)?,
        ImageData::IndexedPng(bytes, palette) => {
            indexed(&mut rgba, content_ui::png_indices(&bytes, w, h)?, palette)?
        }
        ImageData::TruecolorPng(bytes) => truecolor(&mut rgba, truecolor_png(&bytes, w, h)?)?,
        ImageData::Rgba(data) => truecolor(&mut rgba, data)?,
    }
    Ok(Pixels {
        width,
        height,
        rgba,
    })
}

struct Entry<'a> {
    name: String,
    texture: Option<Texture<'a>>,
    w: u32,
    h: u32,
    bytes: usize,
    last: u64,
    error: Option<String>,
    scene: Option<Arc<StageScene>>,
    stage_view: Option<StageView>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StageView {
    CachedStill,
    Composed { animated: bool, partial: bool },
    Fallback,
    Unavailable,
}
impl Entry<'_> {
    fn needs_scene(&self) -> bool {
        self.scene.is_none()
            && matches!(
                self.stage_view,
                Some(StageView::CachedStill | StageView::Composed { animated: true, .. })
            )
    }
}

// Only a single animation frame can be in flight. State is returned with
// the frame, so the worker never retains obsolete stage assets between jobs.
struct AnimationJob {
    generation: u64,
    scene: Arc<StageScene>,
    state: StageInstance,
    ticks: u32,
}
struct AnimationDone {
    generation: u64,
    state: StageInstance,
    pixels: Result<Pixels, String>,
    elapsed: Duration,
}
struct StageAnimator {
    send: Option<SyncSender<AnimationJob>>,
    receive: Option<Receiver<AnimationDone>>,
    worker: Option<JoinHandle<()>>,
    target: Option<Key>,
    generation: u64,
    state: Option<StageInstance>,
    pending: bool,
    last: Instant,
    frames: u64,
    render_time: Duration,
    selected_since: Instant,
}
impl StageAnimator {
    fn new() -> Self {
        let (send, jobs) = mpsc::sync_channel::<AnimationJob>(1);
        let (results, receive) = mpsc::sync_channel(1);
        let worker = thread::spawn(move || {
            while let Ok(mut job) = jobs.recv() {
                let start = Instant::now();
                job.state.advance(&job.scene, job.ticks);
                let pixels = job.scene.preview(&job.state);
                if results
                    .send(AnimationDone {
                        generation: job.generation,
                        state: job.state,
                        pixels,
                        elapsed: start.elapsed(),
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            send: Some(send),
            receive: Some(receive),
            worker: Some(worker),
            target: None,
            generation: 0,
            state: None,
            pending: false,
            last: Instant::now(),
            frames: 0,
            render_time: Duration::ZERO,
            selected_since: Instant::now(),
        }
    }
    fn select(&mut self, target: Option<Key>) {
        if self.target != target {
            self.target = target;
            self.generation = self.generation.wrapping_add(1);
            self.state = None;
            self.last = Instant::now();
            self.selected_since = self.last;
        }
    }
    fn update(&mut self, entries: &mut BTreeMap<Key, Entry<'_>>, animate: bool, log: &mut Logger) {
        if let Some(done) = self.receive.as_ref().and_then(|r| r.try_recv().ok()) {
            self.pending = false;
            if done.generation == self.generation
                && let Some(key) = self.target
                && let Some(e) = entries.get_mut(&key)
            {
                self.state = Some(done.state);
                match done.pixels {
                    Ok(p) => {
                        if let Some(texture) = e.texture.as_mut() {
                            if let Err(error) = texture.update(None, &p.rgba, p.width as usize * 4)
                            {
                                log.info(format!("Stage animation upload failed: {error}"));
                                self.select(None);
                                return;
                            }
                            self.frames += 1;
                            self.render_time += done.elapsed;
                        }
                    }
                    Err(error) => {
                        log.info(format!("Stage animation frame failed: {error}"));
                        self.select(None);
                        return;
                    }
                }
            }
        }
        if !animate {
            self.last = Instant::now();
            return;
        }
        let Some(scene) = self
            .target
            .and_then(|k| entries.get(&k))
            .filter(|e| e.texture.is_some())
            .and_then(|e| e.scene.as_ref())
        else {
            return;
        };
        if !scene.animated() {
            return;
        }
        if self.state.is_none() && !self.pending {
            self.state = Some(StageInstance::new(scene));
            self.last = Instant::now()
                .checked_sub(STAGE_FRAME)
                .unwrap_or_else(Instant::now);
        }
        // Pipeline one new frame per 60 Hz menu frame. A small tolerance
        // avoids 30 Hz aliasing against the menu's own frame clock.
        // If a render misses its deadline, advance elapsed simulation ticks
        // instead of queueing stale frames or slowing stage animation.
        if self.pending || self.last.elapsed() + Duration::from_millis(2) < STAGE_FRAME {
            return;
        }
        let Some(state) = self.state.take() else {
            return;
        };
        let ticks = (self.last.elapsed().as_secs_f64() * 60.)
            .floor()
            .clamp(1., 30.) as u32;
        if let Some(send) = &self.send {
            match send.try_send(AnimationJob {
                generation: self.generation,
                scene: Arc::clone(scene),
                state,
                ticks,
            }) {
                Ok(()) => {
                    self.pending = true;
                    self.last += STAGE_FRAME * ticks;
                    if self.last.elapsed() > Duration::from_millis(500) {
                        self.last = Instant::now();
                    }
                }
                Err(TrySendError::Full(job)) => self.state = Some(job.state),
                Err(TrySendError::Disconnected(_)) => self.select(None),
            }
        }
    }
}
impl Drop for StageAnimator {
    fn drop(&mut self) {
        drop(self.send.take());
        drop(self.receive.take());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn stage_target(menu: &Menu) -> Option<Key> {
    match menu.screen {
        Screen::Stage => Some(Key(Kind::Stage, menu.cursor)),
        Screen::Review => menu.stage.map(|i| Key(Kind::Stage, i)),
        _ => None,
    }
}

fn stage_neighbors(index: usize, count: usize, radius: usize) -> Vec<usize> {
    if count == 0 || index >= count {
        return Vec::new();
    }
    let mut seen = BTreeSet::new();
    let mut result = Vec::new();
    for i in std::iter::once(index).chain(
        (1..=radius.min(count)).flat_map(|d| [(index + d) % count, (index + count - d) % count]),
    ) {
        if seen.insert(i) {
            result.push(i);
        }
    }
    result
}

type Selection = (Screen, usize, [Option<usize>; 2], Option<usize>);

pub struct PreviewCache<'a> {
    creator: &'a TextureCreator<WindowContext>,
    queue: Arc<WorkQueue<Key, PathBuf>>,
    stage_queue: Arc<WorkQueue<Key, PathBuf>>,
    receive: Option<Receiver<Done>>,
    stage_receive: Option<Receiver<Done>>,
    workers: Vec<JoinHandle<()>>,
    archives: Arc<ArchiveCache>,
    disk: Arc<Mutex<Option<DiskCache>>>,
    stage_disk: Arc<Mutex<Option<DiskCache>>>,
    warmup: bool,
    entries: BTreeMap<Key, Entry<'a>>,
    serial: u64,
    used: usize,
    stats: Stats,
    last_report: Instant,
    reported: u64,
    selection: Option<Selection>,
    dirty: bool,
    last_disk_bytes: u64,
    animator: StageAnimator,
    portrait_previews: PortraitPreviews<'a>,
    stage_names: BTreeMap<usize, String>,
    last_stage_report_frames: u64,
    last_stage_disk_bytes: u64,
}
impl Drop for PreviewCache<'_> {
    fn drop(&mut self) {
        self.queue.stop();
        self.stage_queue.stop();
        drop(self.receive.take());
        drop(self.stage_receive.take());
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

impl<'a> PreviewCache<'a> {
    pub fn new(root: &Path, creator: &'a TextureCreator<WindowContext>, log: &mut Logger) -> Self {
        let queue = Arc::new(WorkQueue::default());
        let stage_queue = Arc::new(WorkQueue::default());
        let archives = Arc::new(ArchiveCache::default());
        let cache_enabled = std::env::var("CUSTOM_ENGINE_PREVIEW_CACHE").as_deref() != Ok("off");
        let disk = Arc::new(Mutex::new(if cache_enabled {
            state_dir().and_then(|p| DiskCache::open(&p, DISK_BUDGET))
        } else {
            None
        }));
        let stage_disk = Arc::new(Mutex::new(if cache_enabled {
            state_dir()
                .and_then(|p| DiskCache::open(&p.with_file_name("stage-stills-v1"), STAGE_DISK_CAP))
        } else {
            None
        }));
        let warmup = std::env::var("CUSTOM_ENGINE_PREVIEW_WARMUP").as_deref() != Ok("off");
        let available = thread::available_parallelism().map_or(2, |n| n.get());
        // Keep default transient decoder pressure conservative. Override for tuning.
        let count = std::env::var("CUSTOM_ENGINE_PREVIEW_WORKERS")
            .ok()
            .and_then(|s| s.parse::<usize>().ok())
            .map(|n| n.clamp(1, 4))
            .unwrap_or((available / 2).clamp(1, 2));
        let (send, receive) = mpsc::sync_channel(RESULTS);
        // One interim still and one completed scene can wait for upload.
        // Heavy stage results cannot fill the portrait channel.
        let (stage_send, stage_receive) = mpsc::sync_channel(2);
        let mut workers = Vec::new();
        for _ in 0..count {
            let queue = Arc::clone(&queue);
            let archives = Arc::clone(&archives);
            let disk = Arc::clone(&disk);
            let root = root.to_owned();
            let send = send.clone();
            workers.push(thread::spawn(move || {
                while let Some(job) = queue.claim() {
                    let result = load_job(&root, job, &archives, &disk, |_| {});
                    if send.send(result).is_err() {
                        break;
                    }
                }
            }));
        }
        {
            // Independent stage lane: browsing stages never waits behind a
            // roster page, and stage prefetch cannot starve portrait loading.
            let queue = Arc::clone(&stage_queue);
            let archives = Arc::clone(&archives);
            let disk = Arc::clone(&stage_disk);
            let root = root.to_owned();
            let send = stage_send;
            workers.push(thread::spawn(move || {
                while let Some(job) = queue.claim() {
                    let result = load_job(&root, job, &archives, &disk, |still| {
                        let _ = send.try_send(still);
                    });
                    if send.send(result).is_err() {
                        break;
                    }
                }
            }));
        }
        drop(send);
        log.info(format!("Stage previews: 60 Hz target, dedicated loader, {} MiB scene LRU, {} MiB snapshot GPU budget, {} MiB disk still cache", STAGE_SCENE_CAP/1048576, STAGE_GPU_CAP/1048576, STAGE_DISK_CAP/1048576));
        log.info(format!("Preview loader: {count} workers, priority queue, warmup={warmup}, disk cache={} ({} MiB limit), {} MiB GPU preview budget",
            disk.lock().unwrap().is_some(),DISK_BUDGET/1048576,GPU_CAP/1048576));
        let portrait_previews = PortraitPreviews::new(root, creator, Arc::clone(&archives), log);
        Self {
            creator,
            queue,
            stage_queue,
            receive: Some(receive),
            stage_receive: Some(stage_receive),
            workers,
            archives,
            disk,
            stage_disk,
            warmup,
            entries: BTreeMap::new(),
            serial: 0,
            used: 0,
            stats: Stats::default(),
            last_report: Instant::now(),
            reported: 0,
            selection: None,
            dirty: true,
            last_disk_bytes: 0,
            animator: StageAnimator::new(),
            portrait_previews,
            stage_names: BTreeMap::new(),
            last_stage_report_frames: 0,
            last_stage_disk_bytes: 0,
        }
    }

    fn update_requests(&mut self, catalog: &Catalog, menu: &Menu) {
        let target = stage_target(menu);
        let previous_target = self.animator.target;
        if target != previous_target
            && let Some(key) = target
        {
            if self.entries.get(&key).is_some_and(|e| e.texture.is_some()) {
                self.stats.stage_hits += 1;
            } else {
                self.stats.stage_misses += 1;
            }
        }
        self.animator.select(target);
        let selection = (menu.screen, menu.cursor, menu.fighters, menu.stage);
        if !self.dirty && self.selection == Some(selection) {
            return;
        }
        self.selection = Some(selection);
        self.dirty = false;
        let mut desired = Vec::new();
        let mut wanted_stages = Vec::new();
        let mut seen = BTreeSet::new();
        let mut add = |key: Key| {
            if !seen.insert(key) {
                return;
            }
            if let Some(entry) = self.entries.get(&key) {
                let needs = key.0 == Kind::Stage
                    && (entry.stage_view == Some(StageView::CachedStill)
                        || (Some(key) == target && entry.needs_scene()));
                if !needs {
                    return;
                }
            }
            let path = if key.0 == Kind::Stage {
                catalog.stages.get(key.1).and_then(|s| s.resolved.as_ref())
            } else {
                catalog
                    .slots
                    .get(key.1)
                    .filter(|s| !s.empty)
                    .and_then(|s| s.resolved.as_ref())
            };
            if let Some(path) = path {
                if key.0 == Kind::Stage {
                    wanted_stages.push((key, path.clone()));
                } else {
                    desired.push((key, path.clone()));
                }
            }
        };
        match menu.screen {
            Screen::FighterOne | Screen::FighterTwo => {
                add(Key(Kind::Large, menu.cursor));
                add(Key(Kind::Small, menu.cursor));
                for index in menu.fighters.iter().flatten() {
                    add(Key(Kind::Large, *index));
                }
                let size = COLUMNS * ROSTER_ROWS;
                let start = menu.cursor / size * size;
                for i in start..(start + size).min(catalog.slots.len()) {
                    add(Key(Kind::Small, i));
                }
                // One adjacent page, keeping priority and cache pressure bounded.
                let next = if start + size < catalog.slots.len() {
                    start + size
                } else {
                    start.saturating_sub(size)
                };
                for i in next..(next + size).min(catalog.slots.len()) {
                    add(Key(Kind::Small, i));
                }
            }
            Screen::Home if self.warmup => {
                for i in 0..(COLUMNS * ROSTER_ROWS).min(catalog.slots.len()) {
                    add(Key(Kind::Small, i));
                }
            }
            Screen::Stage | Screen::Review => {
                if let Some(Key(_, index)) = target {
                    let count = catalog.stages.len();
                    // Current selection is first; warm both directions with
                    // wrapping so crossing the last roster entry is fast too.
                    for i in stage_neighbors(index, count, STAGE_PREFETCH) {
                        add(Key(Kind::Stage, i));
                    }
                    let start = index / STAGE_ROWS * STAGE_ROWS;
                    for i in start..(start + STAGE_ROWS).min(count) {
                        add(Key(Kind::Stage, i));
                    }
                }
                for index in menu.fighters.iter().flatten() {
                    add(Key(Kind::Large, *index));
                }
            }
            _ => {}
        }
        if matches!(menu.screen, Screen::FighterOne | Screen::FighterTwo)
            || (menu.screen == Screen::Home && self.warmup)
        {
            for i in 0..STAGE_WARMUP.min(catalog.stages.len()) {
                add(Key(Kind::Stage, i));
            }
            for i in catalog.stages.len().saturating_sub(2)..catalog.stages.len() {
                add(Key(Kind::Stage, i));
            }
        }
        self.queue.replace(desired);
        self.stage_queue.replace(wanted_stages);
        if let Some(key) = target {
            self.stage_queue.prioritize(key);
        }
    }

    fn poll(&mut self, log: &mut Logger) {
        let frame = Instant::now();
        for _ in 0..MAX_UPLOADS {
            let Some(done) = self
                .stage_receive
                .as_ref()
                .and_then(|r| r.try_recv().ok())
                .or_else(|| self.receive.as_ref().and_then(|r| r.try_recv().ok()))
            else {
                break;
            };
            let is_stage = done.key.0 == Kind::Stage;
            if !done.interim {
                if is_stage {
                    self.stage_queue.ack(done.key);
                } else {
                    self.queue.ack(done.key);
                }
                self.dirty = true;
            }
            if done.cancel.load(Ordering::Acquire) {
                if !done.interim {
                    self.stats.cancelled += 1;
                }
                continue;
            }
            if done.interim {
                self.stats.stage_stills += 1;
                if self
                    .entries
                    .get(&done.key)
                    .is_some_and(|e| e.texture.is_some())
                {
                    continue;
                }
            }
            let timing = done.timing;
            self.stats.complete += u64::from(!done.interim);
            self.stats.disk_hits += u64::from(timing.disk_hit);
            self.stats.index_hits += u64::from(timing.index_hit);
            self.stats.waits += timing.wait;
            self.stats.manifest += timing.manifest;
            self.stats.disk += timing.disk;
            self.stats.index += timing.index;
            self.stats.decode += timing.decode;
            self.stats.scale += timing.scale;
            let mut entry = Entry {
                name: done.name,
                texture: None,
                w: 0,
                h: 0,
                bytes: 0,
                last: self.serial,
                error: None,
                stage_view: if is_stage {
                    Some(if done.interim {
                        StageView::CachedStill
                    } else if let Some(scene) = done.scene.as_ref() {
                        StageView::Composed {
                            animated: scene.animated(),
                            partial: !scene.warnings().is_empty(),
                        }
                    } else if done.pixels.is_ok() {
                        StageView::Fallback
                    } else {
                        StageView::Unavailable
                    })
                } else {
                    None
                },
                scene: done.scene,
            };
            if done.key.0 == Kind::Stage {
                if self.stage_names.len() < 4096 {
                    self.stage_names.insert(done.key.1, entry.name.clone());
                }
                if let Some(scene) = &entry.scene {
                    log.info(format!("Stage preview {}: {} layers, {} decoded sprites, {:.2} MiB retained ({} MiB decoded-pixel limit), animated={}, partial={}",
                        done.key.1+1,scene.layer_count(),scene.sprite_count(),scene.bytes() as f64/1048576.,SCENE_BYTES/1048576,scene.animated(),!scene.warnings().is_empty()));
                    for warning in scene.warnings() {
                        log.info(format!("Stage preview: {warning}"));
                    }
                } else if let Some(reason) = done.stage_fallback {
                    log.info(format!(
                        "Stage preview {} fell back to one sprite: {reason}",
                        done.key.1 + 1
                    ));
                }
            }
            // Keep a valid cached still if reloading fails (label it partial
            // rather than repeatedly retrying on every refresh).
            if is_stage
                && (done.pixels.is_err() || entry.stage_view == Some(StageView::Fallback))
                && let Some(old) = self.entries.get_mut(&done.key)
                && old.texture.is_some()
                && old.needs_scene()
            {
                old.stage_view = Some(StageView::Composed {
                    animated: false,
                    partial: true,
                });
                self.stats.failed += 1;
                continue;
            }
            if entry.scene.as_ref().is_some_and(|scene| !scene.animated()) {
                // Static scenes need only their composed texture.
                entry.scene = None;
            }
            self.remove_entry(done.key);
            match done.pixels {
                Ok(p) => {
                    if is_stage {
                        while self.stage_gpu_bytes() + p.rgba.len() > STAGE_GPU_CAP
                            || self.stage_entry_count() >= STAGE_ENTRIES
                        {
                            if !self.evict(true) {
                                break;
                            }
                        }
                        let added = entry.scene.as_ref().map_or(0, |s| s.bytes());
                        self.make_scene_room(added);
                    } else {
                        while self.used + p.rgba.len() > GPU_CAP
                            || self.portrait_entry_count() >= ENTRIES
                        {
                            if !self.evict(false) {
                                break;
                            }
                        }
                    }
                    let start = Instant::now();
                    let creator: &'a TextureCreator<WindowContext> = self.creator;
                    let upload = (|| {
                        let mut texture = if entry.scene.is_some() {
                            creator.create_texture_streaming(PixelFormat::RGBA32, p.width, p.height)
                        } else {
                            creator.create_texture_static(PixelFormat::RGBA32, p.width, p.height)
                        }
                        .map_err(|e| e.to_string())?;
                        texture
                            .update(None, &p.rgba, p.width as usize * 4)
                            .map_err(|e| e.to_string())?;
                        texture.set_scale_mode(ScaleMode::Nearest);
                        texture.set_blend_mode(BlendMode::Blend);
                        Ok::<_, String>(texture)
                    })();
                    self.stats.upload += start.elapsed();
                    match upload {
                        Ok(texture) => {
                            entry.w = p.width;
                            entry.h = p.height;
                            entry.bytes = p.rgba.len();
                            entry.texture = Some(texture);
                            if !is_stage {
                                self.used += entry.bytes;
                            }
                        }
                        Err(e) => {
                            entry.error = Some(e);
                            entry.scene = None;
                            if is_stage {
                                entry.stage_view = Some(StageView::Unavailable);
                            }
                        }
                    }
                }
                Err(e) => entry.error = Some(e),
            }
            if let Some(error) = &entry.error {
                self.stats.failed += 1;
                if done.key.0 != Kind::Small {
                    log.info(format!(
                        "Preview {:?} {} unavailable: {error}",
                        done.key.0,
                        done.key.1 + 1
                    ));
                }
            }
            while if is_stage {
                self.stage_entry_count() >= STAGE_ENTRIES
            } else {
                self.portrait_entry_count() >= ENTRIES
            } {
                if !self.evict(is_stage) {
                    break;
                }
            }
            self.entries.insert(done.key, entry);
            if frame.elapsed() >= UPLOAD_BUDGET {
                break;
            }
        }
        if self.last_report.elapsed() >= Duration::from_secs(2)
            && (self.reported != self.stats.complete + self.stats.cancelled
                || self.last_stage_report_frames != self.animator.frames)
        {
            self.report(log);
        }
    }

    pub fn report(&mut self, log: &mut Logger) {
        let s = &self.stats;
        let n = s.complete.max(1) as f64;
        let avg = |d: Duration| d.as_secs_f64() * 1000. / n;
        let (queued, active) = self.queue.counts();
        // Never wait for a disk write on the rendering thread just to report stats.
        if let Ok(disk) = self.disk.try_lock() {
            self.last_disk_bytes = disk.as_ref().map_or(0, |d| d.bytes());
        }
        let disk = self.last_disk_bytes;
        let memory = process_memory()
            .map(|m| {
                format!(
                    ", process private {:.1} MiB, working set {:.1} MiB",
                    m.private_bytes as f64 / 1048576.,
                    m.working_set_bytes as f64 / 1048576.
                )
            })
            .unwrap_or_default();
        log.info(format!("Preview stats: complete={}, failed={}, cancelled={}, disk_hits={}, index_hits={}, queue={queued}, active={active}; avg ms/job: wait={:.2} manifest={:.2} cache={:.2} index={:.2} decode={:.2} resize={:.2} upload={:.2}; GPU={:.2} MiB, archive index cache={:.2} MiB est., disk={:.2} MiB{memory}",
            s.complete,s.failed,s.cancelled,s.disk_hits,s.index_hits,avg(s.waits),avg(s.manifest),avg(s.disk),avg(s.index),avg(s.decode),avg(s.scale),avg(s.upload),
            self.used as f64/1048576.,self.archives.estimated_bytes() as f64/1048576.,disk as f64/1048576.));
        if let Ok(cache) = self.stage_disk.try_lock() {
            self.last_stage_disk_bytes = cache.as_ref().map_or(0, |c| c.bytes());
        }
        let (stage_queued, stage_active) = self.stage_queue.counts();
        let fps = (self.animator.frames - self.last_stage_report_frames) as f64
            / self.last_report.elapsed().as_secs_f64().max(0.001);
        let render_ms =
            self.animator.render_time.as_secs_f64() * 1000. / self.animator.frames.max(1) as f64;
        log.info(format!("Stage stats: selection hits={}, misses={}, cached stills={}, scene/snapshot evictions={}, entries={}, queued={stage_queued}, active={stage_active}; retained scenes={:.2} MiB, GPU={:.2} MiB, disk={:.2} MiB; animated frames={}, window FPS={fps:.1}, mean render={render_ms:.2} ms",
            s.stage_hits,s.stage_misses,s.stage_stills,s.stage_evictions,self.stage_entry_count(),self.stage_scene_bytes() as f64/1048576.,self.stage_gpu_bytes() as f64/1048576.,self.last_stage_disk_bytes as f64/1048576.,self.animator.frames));
        self.last_stage_report_frames = self.animator.frames;
        self.portrait_previews.report(log);
        self.last_report = Instant::now();
        self.reported = s.complete + s.cancelled;
    }

    fn stage_entry_count(&self) -> usize {
        self.entries.keys().filter(|k| k.0 == Kind::Stage).count()
    }
    fn portrait_entry_count(&self) -> usize {
        self.entries.len() - self.stage_entry_count()
    }
    fn stage_gpu_bytes(&self) -> usize {
        self.entries
            .iter()
            .filter(|(k, _)| k.0 == Kind::Stage)
            .map(|(_, e)| e.bytes)
            .sum()
    }
    fn stage_scene_bytes(&self) -> usize {
        self.entries
            .values()
            .filter_map(|e| e.scene.as_ref())
            .map(|s| s.bytes())
            .sum()
    }
    fn remove_entry(&mut self, key: Key) {
        if let Some(e) = self.entries.remove(&key)
            && key.0 != Kind::Stage
        {
            self.used -= e.bytes;
        }
    }
    fn make_scene_room(&mut self, added: usize) {
        while self.stage_scene_bytes() + added > STAGE_SCENE_CAP {
            let old = self
                .entries
                .iter_mut()
                .filter(|(k, e)| {
                    k.0 == Kind::Stage && Some(**k) != self.animator.target && e.scene.is_some()
                })
                .min_by_key(|(_, e)| e.last)
                .map(|(_, e)| e);
            let Some(old) = old else {
                break;
            };
            old.scene = None;
            self.stats.stage_evictions += 1;
        }
    }
    fn evict(&mut self, stage: bool) -> bool {
        let key = self
            .entries
            .iter()
            .filter(|(k, _)| (k.0 == Kind::Stage) == stage && Some(**k) != self.animator.target)
            .min_by_key(|(_, e)| e.last)
            .map(|(&k, _)| k);
        if let Some(key) = key {
            self.remove_entry(key);
            if stage {
                self.stats.stage_evictions += 1;
            }
            true
        } else {
            false
        }
    }
    fn get(&mut self, key: Key) -> Option<&Entry<'a>> {
        self.serial = self.serial.saturating_add(1);
        let e = self.entries.get_mut(&key)?;
        e.last = self.serial;
        Some(e)
    }

    pub fn battle_resources(
        &mut self,
        index: usize,
    ) -> (Arc<ArchiveCache>, Option<Arc<StageScene>>) {
        let scene = self
            .entries
            .get(&Key(Kind::Stage, index))
            .and_then(|entry| entry.scene.as_ref())
            .filter(|scene| scene.warnings().is_empty())
            .cloned();
        self.queue.replace(Vec::new());
        self.stage_queue.replace(Vec::new());
        self.animator.select(None);
        self.portrait_previews.suspend();
        self.dirty = true;
        (Arc::clone(&self.archives), scene)
    }

    pub fn cycle_palette(&self, menu: &mut Menu, delta: isize) -> custom_engine::menu::Outcome {
        use custom_engine::menu::Outcome;
        if !menu.animate || !matches!(menu.screen, Screen::FighterOne | Screen::FighterTwo) {
            return Outcome::None;
        }
        let Some(next) = self
            .portrait_previews
            .next_palette((menu.cursor, menu.palette), delta)
        else {
            return Outcome::None;
        };
        menu.palette = Some(next);
        Outcome::Move
    }

    pub fn draw(
        &mut self,
        canvas: &mut WindowCanvas,
        catalog: &Catalog,
        menu: &Menu,
        log: &mut Logger,
    ) -> Result<(), String> {
        self.update_requests(catalog, menu);
        self.poll(log);
        self.animator.update(&mut self.entries, menu.animate, log);
        self.portrait_previews.update(catalog, menu, log);
        match menu.screen {
            Screen::FighterOne | Screen::FighterTwo => self.roster(canvas, catalog, menu),
            Screen::Stage => self.stages(canvas, catalog, menu),
            Screen::Review => self.review(canvas, menu),
            _ => Ok(()),
        }
    }

    fn roster(
        &mut self,
        canvas: &mut WindowCanvas,
        catalog: &Catalog,
        menu: &Menu,
    ) -> Result<(), String> {
        let page = menu.cursor / (COLUMNS * ROSTER_ROWS);
        let start = page * COLUMNS * ROSTER_ROWS;

        for i in start..(start + COLUMNS * ROSTER_ROWS).min(catalog.slots.len()) {
            if catalog.slots[i].resolved.is_none() {
                continue;
            }
            let key = Key(Kind::Small, i);

            if let Some(entry) = self.get(key)
                && entry.texture.is_some()
            {
                let local = i - start;
                let x = 20. + (local % COLUMNS) as f32 * 50.;
                let y = 108. + (local / COLUMNS) as f32 * 28.;
                rect(canvas, Color::RGB(25, 52, 58), x + 2., y + 2., 44., 22.)?;
                picture(canvas, entry, x + 2., y + 2., 44., 22.)?;
            }
        }
        if catalog
            .slots
            .get(menu.cursor)
            .is_some_and(|s| s.resolved.is_some())
        {
            rect(canvas, panel(), 14., 349., 612., 64.)?;
            rect(canvas, Color::RGB(32, 44, 57), 20., 353., 96., 56.)?;
            let fallback = catalog
                .slots
                .get(menu.cursor)
                .map_or("Character", |s| s.reference.as_str());
            let live = self.portrait_previews.draw(
                canvas,
                (menu.cursor, menu.palette),
                20.,
                353.,
                96.,
                56.,
            )?;
            let animated_name = self
                .portrait_previews
                .name((menu.cursor, menu.palette))
                .map(str::to_owned);
            let loading_stance =
                menu.animate && !self.portrait_previews.prepared((menu.cursor, menu.palette));
            let stance_status = if loading_stance {
                "WARM STANCE - LOADING ANIMATION"
            } else if self.portrait_previews.moving((menu.cursor, menu.palette)) {
                "LIVE PREVIEW - READY TO CONFIRM"
            } else {
                "IDLE STANCE - READY TO CONFIRM"
            };
            let key = Key(Kind::Large, menu.cursor);
            let entry = self.get(key);
            if let Some(entry) = entry {
                if !live && !loading_stance {
                    picture(canvas, entry, 20., 353., 96., 56.)?;
                }
                text(canvas, 126., 360., ink(), &entry.name, 60)?;
                text(
                    canvas,
                    126.,
                    382.,
                    if live || entry.texture.is_some() {
                        accent()
                    } else {
                        muted()
                    },
                    if live {
                        stance_status
                    } else if loading_stance {
                        "LOADING STANCE - READY TO CONFIRM"
                    } else if entry.texture.is_some() {
                        "READY TO CONFIRM"
                    } else {
                        "PORTRAIT UNAVAILABLE - READY TO CONFIRM"
                    },
                    60,
                )?;
            } else {
                text(
                    canvas,
                    126.,
                    360.,
                    ink(),
                    animated_name.as_deref().unwrap_or(fallback),
                    60,
                )?;
                text(
                    canvas,
                    126.,
                    382.,
                    if live { accent() } else { muted() },
                    if live {
                        stance_status
                    } else if loading_stance {
                        "LOADING STANCE..."
                    } else {
                        "LOADING PORTRAIT..."
                    },
                    60,
                )?;
            }
            if let Some(info) = self
                .portrait_previews
                .palette_info((menu.cursor, menu.palette))
            {
                if let Some(p) = self
                    .portrait_previews
                    .palette_number((menu.cursor, menu.palette))
                {
                    let label = format!("PALETTE {:02} / {} AVAILABLE", p, info.slots.len());
                    text(canvas, 162., 399., ink(), &label, 30)?;
                    if info.slots.len() > 1 && menu.animate {
                        rect(canvas, Color::RGB(34, 61, 65), 126., 396., 30., 14.)?;
                        rect(canvas, Color::RGB(34, 61, 65), 424., 396., 30., 14.)?;
                        text(canvas, 132., 399., accent(), "< Q", 3)?;
                        text(canvas, 430., 399., accent(), "E >", 3)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn stages(
        &mut self,
        canvas: &mut WindowCanvas,
        catalog: &Catalog,
        menu: &Menu,
    ) -> Result<(), String> {
        rect(canvas, panel(), 14., 91., 612., 319.)?;
        let page = menu.cursor / STAGE_ROWS;
        text(
            canvas,
            20.,
            94.,
            muted(),
            &format!(
                "ARENA {} / {}",
                if catalog.stages.is_empty() {
                    0
                } else {
                    menu.cursor + 1
                },
                catalog.stages.len()
            ),
            40,
        )?;
        for i in page * STAGE_ROWS..(page * STAGE_ROWS + STAGE_ROWS).min(catalog.stages.len()) {
            let y = 104. + (i % STAGE_ROWS) as f32 * 27.;
            let stage = &catalog.stages[i];
            rect(
                canvas,
                if i == menu.cursor {
                    Color::RGB(30, 70, 72)
                } else {
                    Color::RGB(29, 37, 50)
                },
                20.,
                y,
                330.,
                25.,
            )?;
            let label = self
                .stage_names
                .get(&i)
                .map_or(stage.reference.as_str(), |name| name.as_str());
            text(
                canvas,
                28.,
                y + 8.,
                if stage.resolved.is_some() {
                    ink()
                } else {
                    muted()
                },
                &format!("{:03} {}", i + 1, label),
                39,
            )?;
        }
        rect(canvas, Color::RGB(29, 37, 50), 360., 104., 260., 270.)?;
        let key = Key(Kind::Stage, menu.cursor);

        let available = catalog
            .stages
            .get(menu.cursor)
            .is_some_and(|s| s.resolved.is_some());
        let entry = self.get(key);
        if let Some(e) = entry {
            picture(canvas, e, 366., 118., 248., 168.)?;
            text(canvas, 368., 300., ink(), &e.name, 30)?;
            text(
                canvas,
                368.,
                321.,
                if e.texture.is_some() {
                    accent()
                } else {
                    muted()
                },
                match (e.texture.is_some(), e.stage_view) {
                    (false, _) => "PREVIEW UNAVAILABLE",
                    (_, Some(StageView::Fallback)) => "SINGLE-SPRITE FALLBACK",
                    (_, Some(StageView::CachedStill)) => "STAGE PREVIEW",
                    (_, Some(StageView::Composed { partial: true, .. })) => "PARTIAL STAGE PREVIEW",
                    (_, Some(StageView::Composed { animated: true, .. }))
                        if menu.animate && e.scene.is_some() =>
                    {
                        "LIVE STAGE PREVIEW"
                    }
                    _ => "COMPOSED STAGE PREVIEW",
                },
                30,
            )?;
        } else {
            if let Some(stage) = catalog.stages.get(menu.cursor) {
                text(canvas, 368., 300., ink(), &stage.reference, 30)?;
            }
            if !available || self.animator.selected_since.elapsed() >= Duration::from_millis(125) {
                text(
                    canvas,
                    368.,
                    170.,
                    muted(),
                    if available {
                        "LOADING PREVIEW..."
                    } else {
                        "STAGE UNAVAILABLE"
                    },
                    30,
                )?;
            }
        }
        Ok(())
    }

    fn review(&mut self, canvas: &mut WindowCanvas, menu: &Menu) -> Result<(), String> {
        rect(canvas, panel(), 20., 108., 600., 289.)?;
        for (i, choice) in menu.fighters.iter().enumerate() {
            let x = 26. + i as f32 * 198.;
            rect(canvas, Color::RGB(29, 37, 50), x, 116., 190., 244.)?;
            text(
                canvas,
                x + 10.,
                126.,
                accent(),
                if i == 0 { "PLAYER 1" } else { "PLAYER 2" },
                21,
            )?;
            if let Some(index) = *choice {
                let live = self.portrait_previews.draw(
                    canvas,
                    (index, menu.fighter_palettes[i]),
                    x + 6.,
                    145.,
                    178.,
                    156.,
                )?;
                let animated_name = self
                    .portrait_previews
                    .name((index, menu.fighter_palettes[i]))
                    .map(str::to_owned);
                let loading_stance = menu.animate
                    && !self
                        .portrait_previews
                        .prepared((index, menu.fighter_palettes[i]));
                let key = Key(Kind::Large, index);
                if let Some(e) = self.get(key) {
                    if !live && !loading_stance {
                        picture(canvas, e, x + 6., 145., 178., 156.)?;
                    }
                    text(canvas, x + 8., 315., ink(), &e.name, 21)?;
                } else {
                    text(
                        canvas,
                        x + 8.,
                        315.,
                        if live { ink() } else { muted() },
                        if live {
                            animated_name.as_deref().unwrap_or("FIGHTER")
                        } else {
                            "LOADING..."
                        },
                        21,
                    )?;
                }
                if loading_stance {
                    text(
                        canvas,
                        x + 8.,
                        334.,
                        muted(),
                        if live {
                            "WARM STANCE"
                        } else {
                            "LOADING STANCE"
                        },
                        21,
                    )?;
                } else if let Some(p) = self
                    .portrait_previews
                    .palette_number((index, menu.fighter_palettes[i]))
                {
                    text(
                        canvas,
                        x + 8.,
                        334.,
                        if live { accent() } else { muted() },
                        &format!("PALETTE {p:02}"),
                        21,
                    )?;
                } else if live {
                    text(canvas, x + 8., 334., accent(), "STANCE PREVIEW", 21)?;
                }
            }
        }
        rect(canvas, Color::RGB(29, 37, 50), 422., 116., 190., 244.)?;
        text(canvas, 432., 126., accent(), "ARENA", 21)?;
        if let Some(index) = menu.stage {
            let key = Key(Kind::Stage, index);

            if let Some(e) = self.get(key) {
                picture(canvas, e, 428., 145., 178., 156.)?;
                text(canvas, 430., 315., ink(), &e.name, 21)?;
                if e.stage_view == Some(StageView::Fallback) {
                    text(canvas, 430., 334., muted(), "SPRITE FALLBACK", 21)?;
                } else if matches!(
                    e.stage_view,
                    Some(StageView::Composed { partial: true, .. })
                ) {
                    text(canvas, 430., 334., muted(), "PARTIAL PREVIEW", 21)?;
                }
            } else {
                text(canvas, 430., 315., muted(), "LOADING...", 21)?;
            }
        }
        text(
            canvas,
            30.,
            375.,
            Color::RGB(255, 174, 112),
            "Enter: launch battle renderer test (no combat yet).",
            72,
        )?;
        Ok(())
    }
}

fn panel() -> Color {
    Color::RGB(17, 23, 32)
}
fn ink() -> Color {
    Color::RGB(245, 247, 249)
}
fn muted() -> Color {
    Color::RGB(166, 186, 199)
}
fn accent() -> Color {
    Color::RGB(94, 230, 201)
}
fn rect(
    canvas: &mut WindowCanvas,
    color: Color,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
) -> Result<(), String> {
    canvas.set_draw_color(color);
    canvas
        .fill_rect(FRect::new(x, y, w, h))
        .map_err(|e| e.to_string())
}
fn text(
    canvas: &mut WindowCanvas,
    x: f32,
    y: f32,
    color: Color,
    value: &str,
    max: usize,
) -> Result<(), String> {
    let value = value
        .chars()
        .take(max)
        .map(|c| {
            if c.is_ascii_graphic() || c == ' ' {
                c
            } else {
                '?'
            }
        })
        .collect::<String>();
    canvas.set_draw_color(color);
    canvas
        .draw_debug_text(&value, FPoint::new(x, y))
        .map_err(|e| e.to_string())
}
fn picture(
    canvas: &mut WindowCanvas,
    e: &Entry<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
) -> Result<(), String> {
    if let Some(texture) = &e.texture {
        let scale = (w / e.w as f32).min(h / e.h as f32);
        let dw = e.w as f32 * scale;
        let dh = e.h as f32 * scale;
        canvas
            .copy(
                texture,
                None,
                FRect::new(x + (w - dw) / 2., y + (h - dh) / 2., dw, dh),
            )
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn neighbors_prioritize_current_wrap_and_deduplicate() {
        assert_eq!(stage_neighbors(0, 5, 6), vec![0, 1, 4, 2, 3]);
        assert_eq!(stage_neighbors(2, 10, 2), vec![2, 3, 1, 4, 0]);
        assert!(stage_neighbors(0, 0, 6).is_empty());
    }

    #[test]
    #[ignore = "requires local animated stage pair and SDL dummy driver"]
    fn local_stage_menu_pacing_and_prefetch() {
        use custom_engine::catalog::Stage;
        let def = PathBuf::from(std::env::var_os("CE_STAGE_DEF").expect("CE_STAGE_DEF"));
        let sff = PathBuf::from(std::env::var_os("CE_STAGE_SFF").expect("CE_STAGE_SFF"));
        let root = std::env::temp_dir().join(format!(
            "ce-stage-menu-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(root.join("stages")).unwrap();
        let path = root.join("stages").join(def.file_name().unwrap());
        let second = root.join("stages/second.def");
        std::fs::copy(&def, &path).unwrap();
        std::fs::copy(&def, &second).unwrap();
        std::fs::copy(&sff, root.join("stages").join(sff.file_name().unwrap())).unwrap();
        let catalog = Catalog {
            motif: root.join("system.def"),
            sprite_archive: None,
            name: "Stage test".into(),
            slots: vec![],
            stages: vec![
                Stage {
                    reference: "First".into(),
                    resolved: Some(path),
                },
                Stage {
                    reference: "Second".into(),
                    resolved: Some(second),
                },
            ],
            grid_cells: None,
        };
        let sdl = sdl3::init().unwrap();
        let video = sdl.video().unwrap();
        let window = video.window("Stage pacing test", 640, 480).build().unwrap();
        let mut canvas = sdl3::render::create_renderer(window, Some(c"software")).unwrap();
        let creator = canvas.texture_creator();
        let mut log = Logger::open();
        let mut cache = PreviewCache::new(&root, &creator, &mut log);
        let mut menu = Menu {
            screen: Screen::FighterTwo,
            ..Menu::default()
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            cache.draw(&mut canvas, &catalog, &menu, &mut log).unwrap();
            if (0..2).all(|i| {
                cache
                    .entries
                    .get(&Key(Kind::Stage, i))
                    .is_some_and(|e| e.scene.is_some())
            }) {
                break;
            }
            assert!(Instant::now() < deadline, "stage prefetch timed out");
            thread::sleep(Duration::from_millis(10));
        }
        menu.screen = Screen::Stage;
        let start = Instant::now();
        for _ in 0..120 {
            let tick = Instant::now();
            cache.draw(&mut canvas, &catalog, &menu, &mut log).unwrap();
            canvas.present();
            if let Some(wait) = STAGE_FRAME.checked_sub(tick.elapsed()) {
                thread::sleep(wait);
            }
        }
        let fps = cache.animator.frames as f64 / start.elapsed().as_secs_f64();
        println!("Stage menu delivered {:.1} animated FPS", fps);
        assert!(cache.animator.frames >= 100, "too few animated frames");
        menu.cursor = 1;
        cache.draw(&mut canvas, &catalog, &menu, &mut log).unwrap();
        assert_eq!(cache.stats.stage_hits, 2);
        assert_eq!(cache.stats.stage_misses, 0);
        assert!(cache.stage_scene_bytes() <= STAGE_SCENE_CAP);
        cache.report(&mut log);
        drop(cache);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn indexed_thumbnail_matches_nearest_sample_and_palette() {
        let mut palette = vec![[0; 4]; 256];
        palette[1] = [255, 20, 30, 255];
        let image = Image {
            width: 88,
            height: 24,
            data: ImageData::Indexed(
                (0..88 * 24)
                    .map(|i| if i % 4 == 0 { 1 } else { 0 })
                    .collect(),
                palette,
            ),
        };
        let p = thumbnail(image, Kind::Small).unwrap();
        assert_eq!((p.width, p.height), (44, 12));
        assert_eq!(&p.rgba[..8], &[255, 20, 30, 255, 0, 0, 0, 0]);
    }

    #[test]
    fn worker_cold_then_warm_from_disk_and_shared_archive_index() {
        let root = std::env::temp_dir().join(format!(
            "ce-pipeline-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(root.join("chars")).unwrap();
        let manifest = root.join("chars/hero.def");
        std::fs::write(&manifest, "[Info]\nname=Original\n[Files]\nsprite=hero.sff").unwrap();
        // Original SFF2, two-pixel raw indexed sprite and three-color palette.
        let mut bytes = vec![0u8; 126];
        bytes[..12].copy_from_slice(b"ElecbyteSpr\0");
        bytes[13] = 1;
        bytes[15] = 2;
        for (i, v) in [
            (36, 68u32),
            (40, 1),
            (44, 96),
            (48, 1),
            (52, 112),
            (56, 14),
            (60, 126),
        ] {
            bytes[i..i + 4].copy_from_slice(&v.to_le_bytes());
        }
        for (i, v) in [(68, 9000u16), (70, 1), (72, 2), (74, 1), (100, 3)] {
            bytes[i..i + 2].copy_from_slice(&v.to_le_bytes());
        }
        bytes[83] = 8;
        bytes[84..88].copy_from_slice(&12u32.to_le_bytes());
        bytes[88..92].copy_from_slice(&2u32.to_le_bytes());
        bytes[108..112].copy_from_slice(&12u32.to_le_bytes());
        bytes[112..124].copy_from_slice(&[0, 0, 0, 0, 10, 20, 30, 255, 40, 50, 60, 255]);
        bytes[124..].copy_from_slice(&[1, 2]);
        std::fs::write(manifest.with_extension("sff"), bytes).unwrap();

        let archives = ArchiveCache::default();
        let dir = root.join("cache");
        let disk = Mutex::new(DiskCache::open(&dir, DISK_BUDGET));
        let claim = |kind| Claim {
            key: Key(kind, 0),
            value: manifest.clone(),
            cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            waited: Duration::ZERO,
        };
        let cold = load_job(&root, claim(Kind::Small), &archives, &disk, |_| {});
        assert!(!cold.timing.disk_hit && !cold.timing.index_hit);
        assert_eq!(
            cold.pixels.as_ref().unwrap().rgba,
            &[10, 20, 30, 255, 40, 50, 60, 255]
        );
        let large = load_job(&root, claim(Kind::Large), &archives, &disk, |_| {});
        assert!(large.timing.index_hit && !large.timing.disk_hit);
        drop(disk);
        let disk = Mutex::new(DiskCache::open(&dir, DISK_BUDGET));
        let warm = load_job(
            &root,
            claim(Kind::Small),
            &ArchiveCache::default(),
            &disk,
            |_| {},
        );
        assert!(warm.timing.disk_hit);
        assert_eq!(warm.pixels.unwrap(), cold.pixels.unwrap());

        // Exercise the same load_job path that stage selection uses. Original
        // test sprites are reused; no third-party content is embedded.
        let stage = root.join("chars/arena.def");
        std::fs::write(&stage,
            "[StageInfo]\nlocalcoord=64,64\n[BGDef]\nspr=hero.sff\n[BG test]\ntype=anim\nactionno=0\nstart=0,0\nvelocity=1,0\ntile=1,1\ntilespacing=8,8\n[Begin Action 0]\n9000,1,0,0,-1").unwrap();
        let stage_claim = || Claim {
            key: Key(Kind::Stage, 0),
            value: stage.clone(),
            cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            waited: Duration::ZERO,
        };
        let composed = load_job(&root, stage_claim(), &archives, &disk, |_| {});
        assert!(!composed.timing.disk_hit && composed.timing.index_hit);
        let mut still = None;
        let cached = load_job(&root, stage_claim(), &archives, &disk, |frame| {
            still = Some(frame);
        });
        assert!(cached.timing.disk_hit && cached.scene.is_some());
        let still = still.expect("cached composed frame emitted before scene");
        assert!(still.interim && still.scene.is_none());
        assert_eq!(still.pixels.unwrap(), *composed.pixels.as_ref().unwrap());
        let scene = composed.scene.unwrap();
        assert!(composed.stage_fallback.is_none());
        assert_eq!(scene.layer_count(), 1);
        assert!(scene.animated());

        let mut animator = StageAnimator::new();
        animator.select(Some(Key(Kind::Stage, 0)));
        let generation = animator.generation;
        animator
            .send
            .as_ref()
            .unwrap()
            .send(AnimationJob {
                generation,
                scene: Arc::clone(&scene),
                state: StageInstance::new(&scene),
                ticks: 4,
            })
            .ok()
            .unwrap();
        let rendered = animator
            .receive
            .as_ref()
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        assert_eq!(rendered.generation, generation);
        assert_eq!(rendered.state.tick(), 4);
        assert_ne!(rendered.pixels.unwrap().rgba, composed.pixels.unwrap().rgba);
        animator.select(Some(Key(Kind::Stage, 1)));
        assert_ne!(rendered.generation, animator.generation);
        drop(animator);

        // No scene can be composed without background definitions; the old
        // sprite fallback is explicit rather than mislabelled as a full stage.
        std::fs::write(&stage, "[BGDef]\nspr=hero.sff").unwrap();
        let fallback = load_job(&root, stage_claim(), &archives, &disk, |_| {});
        assert!(fallback.pixels.is_ok() && fallback.scene.is_none());
        assert!(fallback.stage_fallback.is_some() && !fallback.timing.disk_hit);
        std::fs::remove_dir_all(root).unwrap();
    }
}
