//! Same-window battle rendering workbench: loading and compositing are
//! isolated to one cancellable worker. SDL textures live only on the UI thread.
use crate::preview_ui::sprite_bitmap;
use custom_engine::{
    battle::{BattleLayout, BattleState, FighterAsset, FighterGeometry, Stance, VisualInput},
    catalog::{Catalog, Def, resolve},
    core::FixedClock,
    diagnostics::Logger,
    menu::Menu,
    palette::load_bank,
    preview_data::{self, Kind},
    preview_disk::Pixels,
    sprite_file::{ArchiveCache, Id},
    stage_scene::{BattleSurface, StageDefinition, StageScene, project_origin},
};
use sdl3::{
    keyboard::Keycode,
    pixels::{Color, PixelFormat},
    render::{FPoint, FRect, ScaleMode, Texture, TextureCreator, WindowCanvas},
    video::WindowContext,
};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
const FRAME_INTERVAL: Duration = Duration::from_nanos(16_666_667);

struct Request {
    root: PathBuf,
    fighters: [PathBuf; 2],
    palettes: [Option<u16>; 2],
    stage: PathBuf,
}
impl Request {
    fn from_menu(root: &Path, catalog: &Catalog, menu: &Menu) -> Result<Self, String> {
        let fighter = |p: usize| {
            menu.fighters[p]
                .and_then(|i| catalog.slots.get(i))
                .and_then(|s| s.resolved.clone())
                .ok_or_else(|| format!("Player {} not installed", p + 1))
        };
        let stage = menu
            .stage
            .and_then(|i| catalog.stages.get(i))
            .and_then(|s| s.resolved.clone())
            .ok_or("Stage not installed")?;
        Ok(Self {
            root: root.to_owned(),
            fighters: [fighter(0)?, fighter(1)?],
            palettes: menu.fighter_palettes,
            stage,
        })
    }
}
struct Assets {
    fighters: [Arc<FighterAsset>; 2],
    palettes: [Option<u16>; 2],
    stage: Arc<StageScene>,
    stage_name: String,
    layout: BattleLayout,
}
fn load_fighter(
    root: &Path,
    path: &Path,
    archives: &ArchiveCache,
    cancel: &impl Fn() -> bool,
) -> Result<FighterAsset, String> {
    if cancel() {
        return Err("Cancelled".into());
    }
    let (name, prepared) = preview_data::prepare(root, path, Kind::Large);
    let prepared = prepared?;
    let constants = prepared
        .definition()
        .get("files", "cns")
        .and_then(|reference| {
            let base = path.parent()?;
            [base, root]
                .into_iter()
                .find_map(|b| resolve(root, b, reference).ok().filter(|p| p.is_file()))
        })
        .and_then(|p| Def::load(&p).ok());
    let geometry = FighterGeometry::parse(prepared.definition(), constants.as_ref());
    let candidates = prepared.battle_candidates(root, cancel)?;
    let (mut sprites, _) = prepared.open(Some(archives))?;
    let palette = load_bank(root, path, prepared.definition(), &mut sprites, cancel)?;
    let mut errors = Vec::new();
    for (action, timeline) in candidates {
        if cancel() {
            return Err("Cancelled".into());
        }
        match Stance::load(
            action,
            timeline,
            |id: Id| {
                let index = sprites.find(id).ok_or("Sprite not found")?;
                let recolor =
                    sprites.uses_character_palette(index) && !palette.info.slots.is_empty();
                sprite_bitmap(&mut sprites, index).map(|b| (b, recolor))
            },
            cancel,
        ) {
            Ok(stance) => {
                return Ok(FighterAsset {
                    name,
                    geometry,
                    palette,
                    stance,
                });
            }
            Err(e) => errors.push(format!("action {action}: {e}")),
        }
    }
    Err(format!("{name}: no battle stance ({})", errors.join("; ")))
}
fn load(
    request: Request,
    archives: &ArchiveCache,
    cached: Option<Arc<StageScene>>,
    cancel: &impl Fn() -> bool,
) -> Result<Assets, String> {
    let first = Arc::new(load_fighter(
        &request.root,
        &request.fighters[0],
        archives,
        cancel,
    )?);
    let second = if request.fighters[0] == request.fighters[1] {
        Arc::clone(&first)
    } else {
        Arc::new(load_fighter(
            &request.root,
            &request.fighters[1],
            archives,
            cancel,
        )?)
    };
    if cancel() {
        return Err("Cancelled".into());
    }
    let (stage_name, prepared) = preview_data::prepare(&request.root, &request.stage, Kind::Stage);
    let prepared = prepared?;
    let stage = if let Some(scene) = cached {
        scene
    } else {
        let (mut sprites, _) = prepared.open(Some(archives))?;
        Arc::new(StageScene::load_battle(
            StageDefinition::parse(prepared.definition()),
            |id| {
                let index = sprites.find(id).ok_or("Stage sprite not found")?;
                sprite_bitmap(&mut sprites, index)
            },
            cancel,
        )?)
    };
    let layout = BattleLayout::parse(prepared.definition(), &stage);
    Ok(Assets {
        fighters: [first, second],
        palettes: request.palettes,
        stage,
        stage_name,
        layout,
    })
}
#[derive(Default)]
struct Controls {
    cancel: AtomicBool,
    paused: AtomicBool,
    step: AtomicBool,
    reset: AtomicBool,
    input: Mutex<VisualInput>,
}
struct Info {
    names: [String; 2],
    palettes: [Option<u16>; 2],
    stage: String,
    warnings: Vec<String>,
    details: String,
}
struct FramePacket {
    pixels: Pixels,
    origins: [(f32, f32); 2], // normalized relative to stage viewport
    tick: u64,
    dropped: u64,
    render_ms: f64,
}
enum WorkerMessage {
    Ready(Info),
    Frame(FramePacket),
    Error(String),
}

fn run_worker(
    request: Request,
    archives: Arc<ArchiveCache>,
    cached: Option<Arc<StageScene>>,
    controls: Arc<Controls>,
    send: SyncSender<WorkerMessage>,
) {
    let cancel = || controls.cancel.load(Ordering::Acquire);
    let start = Instant::now();
    let assets = match load(request, &archives, cached, &cancel) {
        Ok(a) => a,
        Err(e) => {
            if !cancel() {
                let _ = send.send(WorkerMessage::Error(e));
            }
            return;
        }
    };
    let stage = &assets.stage;
    let unique_bytes = assets.fighters[0].bytes()
        + if Arc::ptr_eq(&assets.fighters[0], &assets.fighters[1]) {
            0
        } else {
            assets.fighters[1].bytes()
        };
    let info = Info {
        names: std::array::from_fn(|i| assets.fighters[i].name.clone()),
        palettes: std::array::from_fn(|i| assets.fighters[i].palette.chosen(assets.palettes[i])),
        stage: assets.stage_name.clone(),
        warnings: stage.warnings().to_vec(),
        details: format!(
            "Battle assets: actions {:?}, {} stage sprites, {} stage layers, {:.2} MiB fighter pixels/colors, {:.2} MiB stage, mirror shared={}, loaded {:.2} ms",
            [
                assets.fighters[0].stance.action,
                assets.fighters[1].stance.action
            ],
            stage.sprite_count(),
            stage.layer_count(),
            unique_bytes as f64 / 1048576.,
            stage.bytes() as f64 / 1048576.,
            Arc::ptr_eq(&assets.fighters[0], &assets.fighters[1]),
            start.elapsed().as_secs_f64() * 1000.
        ),
    };
    if cancel() || send.send(WorkerMessage::Ready(info)).is_err() {
        return;
    }
    let mut state = BattleState::new(stage, assets.layout);
    let mut surface = BattleSurface::new(stage);
    let mut clock = FixedClock::default();
    let mut last = Instant::now();
    let mut first = true;
    loop {
        if cancel() {
            return;
        }
        let now = Instant::now();
        let elapsed = now.saturating_duration_since(last);
        last = now;
        let reset = controls.reset.swap(false, Ordering::AcqRel);
        let paused = controls.paused.load(Ordering::Acquire);
        let step = controls.step.swap(false, Ordering::AcqRel);
        let ticks = if reset {
            state = BattleState::new(stage, assets.layout);
            clock = FixedClock::default();
            0
        } else if paused {
            clock.reset_fraction();
            u32::from(step)
        } else {
            clock.advance(elapsed)
        };
        if ticks > 0 || reset || first {
            let input = *controls.input.lock().unwrap();
            state.advance(stage, assets.layout, input, ticks);
            let local = stage.localcoord();
            let actors: Vec<_> = assets
                .fighters
                .iter()
                .enumerate()
                .filter_map(|(i, f)| {
                    f.pose(
                        state.tick,
                        local.0,
                        state.positions[i],
                        state.facing[i],
                        assets.palettes[i],
                    )
                })
                .collect();
            let render_start = Instant::now();
            let pixels = match surface.render(&state.stage, state.camera, &actors) {
                Ok(p) => p,
                Err(e) => {
                    let _ = send.send(WorkerMessage::Error(e));
                    return;
                }
            };
            let origins = std::array::from_fn(|i| {
                let (x, y) =
                    project_origin(local, stage.ground(), state.camera, state.positions[i]);
                (x / local.0, y / local.1)
            });
            let packet = FramePacket {
                pixels,
                origins,
                tick: state.tick,
                dropped: clock.dropped_ticks,
                render_ms: render_start.elapsed().as_secs_f64() * 1000.,
            };
            match send.try_send(WorkerMessage::Frame(packet)) {
                Ok(()) => first = false,
                Err(TrySendError::Full(_)) => {
                    if reset || paused {
                        first = true;
                    }
                }
                Err(TrySendError::Disconnected(_)) => return,
            }
        }
        if let Some(delay) = FRAME_INTERVAL.checked_sub(now.elapsed()) {
            thread::sleep(delay);
        }
    }
}

pub struct Workbench<'a> {
    creator: &'a TextureCreator<WindowContext>,
    receive: Option<Receiver<WorkerMessage>>,
    controls: Arc<Controls>,
    worker: Option<JoinHandle<()>>,
    texture: Option<Texture<'a>>,
    size: (u32, u32),
    info: Option<Info>,
    error: Option<String>,
    debug: bool,
    origins: [(f32, f32); 2],
    tick: u64,
    dropped: u64,
    metrics_since: Instant,
    frames: u64,
    render_ms: f64,
    measured_fps: f64,
    measured_ms: f64,
}
impl Drop for Workbench<'_> {
    fn drop(&mut self) {
        self.controls.cancel.store(true, Ordering::Release);
        drop(self.receive.take());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
impl<'a> Workbench<'a> {
    pub fn start(
        root: &Path,
        catalog: &Catalog,
        menu: &Menu,
        creator: &'a TextureCreator<WindowContext>,
        archives: Arc<ArchiveCache>,
        cached: Option<Arc<StageScene>>,
    ) -> Result<Self, String> {
        let request = Request::from_menu(root, catalog, menu)?;
        let controls = Arc::new(Controls::default());
        let worker_controls = Arc::clone(&controls);
        let (send, receive) = mpsc::sync_channel(1);
        let worker =
            thread::spawn(move || run_worker(request, archives, cached, worker_controls, send));
        Ok(Self {
            creator,
            receive: Some(receive),
            controls,
            worker: Some(worker),
            texture: None,
            size: (0, 0),
            info: None,
            error: None,
            debug: false,
            origins: [(0., 0.); 2],
            tick: 0,
            dropped: 0,
            metrics_since: Instant::now(),
            frames: 0,
            render_ms: 0.,
            measured_fps: 0.,
            measured_ms: 0.,
        })
    }
    pub fn input(&self, input: VisualInput) {
        *self.controls.input.lock().unwrap() = input;
    }
    pub fn key(&mut self, key: Keycode) {
        match key {
            Keycode::Space => {
                self.controls.paused.fetch_xor(true, Ordering::AcqRel);
            }
            Keycode::N => {
                self.controls.paused.store(true, Ordering::Release);
                self.controls.step.store(true, Ordering::Release);
            }
            Keycode::R => {
                self.controls.reset.store(true, Ordering::Release);
            }
            Keycode::F2 => self.debug = !self.debug,
            _ => {}
        }
    }
    fn poll(&mut self, log: &mut Logger) -> Result<(), String> {
        match self.receive.as_ref().map(Receiver::try_recv) {
            Some(Ok(WorkerMessage::Ready(info))) => {
                log.info(&info.details);
                for w in &info.warnings {
                    log.info(format!("Battle stage: {w}"));
                }
                self.info = Some(info);
                self.metrics_since = Instant::now();
            }
            Some(Ok(WorkerMessage::Frame(packet))) => {
                let size = (packet.pixels.width, packet.pixels.height);
                if self.texture.is_none() || size != self.size {
                    let mut texture = self
                        .creator
                        .create_texture_streaming(PixelFormat::RGBA32, size.0, size.1)
                        .map_err(|e| e.to_string())?;
                    texture.set_scale_mode(ScaleMode::Nearest);
                    self.texture = Some(texture);
                    self.size = size;
                }
                self.texture
                    .as_mut()
                    .unwrap()
                    .update(None, &packet.pixels.rgba, size.0 as usize * 4)
                    .map_err(|e| e.to_string())?;
                self.origins = packet.origins;
                self.tick = packet.tick;
                self.dropped = packet.dropped;
                self.frames += 1;
                self.render_ms += packet.render_ms;
            }
            Some(Ok(WorkerMessage::Error(e))) => {
                log.info(format!("Battle workbench: {e}"));
                self.error = Some(e);
            }
            Some(Err(TryRecvError::Disconnected)) if self.error.is_none() => {
                self.error = Some("Battle worker stopped unexpectedly".into());
            }
            _ => {}
        }
        if self.metrics_since.elapsed() >= Duration::from_secs(2) {
            if self.frames > 0 {
                self.measured_fps = self.frames as f64 / self.metrics_since.elapsed().as_secs_f64();
                self.measured_ms = self.render_ms / self.frames as f64;
                log.info(format!("Battle workbench: {:.1} presented frames/s, mean compositor {:.2} ms, tick {}, dropped {}", self.measured_fps,self.measured_ms,self.tick,self.dropped));
            }
            self.frames = 0;
            self.render_ms = 0.;
            self.metrics_since = Instant::now();
        }
        Ok(())
    }
    pub fn draw(&mut self, canvas: &mut WindowCanvas, log: &mut Logger) -> Result<(), String> {
        self.poll(log)?;
        canvas.set_draw_color(Color::RGB(5, 8, 12));
        canvas.clear();
        if let Some(texture) = &self.texture {
            let scale = (640. / self.size.0 as f32).min(480. / self.size.1 as f32);
            let (w, h) = (self.size.0 as f32 * scale, self.size.1 as f32 * scale);
            let (x, y) = ((640. - w) * 0.5, (480. - h) * 0.5);
            canvas
                .copy(texture, None, FRect::new(x, y, w, h))
                .map_err(|e| e.to_string())?;
            if self.debug {
                canvas.set_draw_color(Color::RGB(255, 224, 70));
                for (ox, oy) in self.origins {
                    if (0. ..=1.).contains(&ox) && (0. ..=1.).contains(&oy) {
                        let (px, py) = (x + ox * w, y + oy * h);
                        canvas
                            .fill_rect(FRect::new(px - 10., py, 20., 1.))
                            .map_err(|e| e.to_string())?;
                        canvas
                            .fill_rect(FRect::new(px, py - 10., 1., 20.))
                            .map_err(|e| e.to_string())?;
                    }
                }
            }
        }
        canvas.set_draw_color(Color::RGB(17, 23, 32));
        canvas
            .fill_rect(FRect::new(0., 0., 640., 38.))
            .map_err(|e| e.to_string())?;
        canvas
            .fill_rect(FRect::new(0., 446., 640., 34.))
            .map_err(|e| e.to_string())?;
        let paused = self.controls.paused.load(Ordering::Acquire);
        label(
            canvas,
            12.,
            8.,
            if paused {
                "BATTLE RENDERER - PAUSED"
            } else {
                "BATTLE RENDERER - VISUAL TEST"
            },
            75,
        )?;
        if let Some(info) = &self.info {
            let p = |i: usize| info.palettes[i].map_or(String::new(), |p| format!(" P{p:02}"));
            label(
                canvas,
                12.,
                23.,
                &format!(
                    "{}{}  vs  {}{} | {}",
                    info.names[0],
                    p(0),
                    info.names[1],
                    p(1),
                    info.stage
                ),
                76,
            )?;
            if self.debug {
                label(
                    canvas,
                    12.,
                    416.,
                    &format!(
                        "TICK {} | {:.1} FPS | {:.2} MS | DROPPED {}",
                        self.tick, self.measured_fps, self.measured_ms, self.dropped
                    ),
                    75,
                )?;
            }
            if !info.warnings.is_empty() {
                label(
                    canvas,
                    12.,
                    432.,
                    &format!(
                        "Stage partially supported: {} warnings (see log)",
                        info.warnings.len()
                    ),
                    75,
                )?;
            }
        }
        if let Some(e) = &self.error {
            label(canvas, 20., 200., "Unable to prepare battle scene", 74)?;
            for (i, line) in e
                .chars()
                .take(210)
                .collect::<Vec<_>>()
                .chunks(70)
                .enumerate()
            {
                let line: String = line.iter().collect();
                label(canvas, 20., 220. + i as f32 * 12., &line, 74)?;
            }
        } else if self.texture.is_none() {
            label(
                canvas,
                20.,
                220.,
                "Loading native stage and idle sprites...",
                74,
            )?;
        }
        label(
            canvas,
            12.,
            451.,
            "A/D P1  LEFT/RIGHT P2  J/L I/K CAMERA  SPACE PAUSE  N STEP",
            66,
        )?;
        label(
            canvas,
            12.,
            466.,
            "R RESET   F2 AXES/TIMING   F11 SCREEN   ESC RETURN",
            65,
        )?;
        canvas.set_draw_color(Color::RGB(32, 76, 75));
        canvas
            .fill_rect(FRect::new(546., 446., 94., 34.))
            .map_err(|e| e.to_string())?;
        label(canvas, 566., 458., "BACK", 8)?;
        Ok(())
    }
}
fn label(canvas: &mut WindowCanvas, x: f32, y: f32, s: &str, max: usize) -> Result<(), String> {
    let s: String = s
        .chars()
        .take(max)
        .map(|c| {
            if c.is_ascii_graphic() || c == ' ' {
                c
            } else {
                '?'
            }
        })
        .collect();
    canvas.set_draw_color(Color::RGB(235, 243, 245));
    canvas
        .draw_debug_text(&s, FPoint::new(x, y))
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "ce-battle-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir_all(root.join("chars")).unwrap();
            std::fs::create_dir_all(root.join("stages")).unwrap();
            // Original tiny SFF2 tile, one indexed opaque pixel. Use it for
            // an idle actor with two ACT colors and for a tiled background.
            let mut b = vec![0; 121];
            b[..12].copy_from_slice(b"ElecbyteSpr\0");
            b[13] = 1;
            b[15] = 2;
            for (at, value) in [
                (36, 68u32),
                (40, 1),
                (44, 96),
                (48, 1),
                (52, 112),
                (56, 9),
                (60, 121),
                (84, 8),
                (88, 1),
                (108, 8),
            ] {
                b[at..at + 4].copy_from_slice(&value.to_le_bytes());
            }
            for (at, value) in [
                (72, 1u16),
                (74, 1),
                (76, 0),
                (78, 1),
                (96, 1),
                (98, 1),
                (100, 2),
            ] {
                b[at..at + 2].copy_from_slice(&value.to_le_bytes());
            }
            b[83] = 8;
            b[112..121].copy_from_slice(&[0, 0, 0, 0, 30, 40, 50, 255, 1]);
            std::fs::write(root.join("chars/test.sff"), &b).unwrap();
            std::fs::write(root.join("stages/test.sff"), &b).unwrap();
            std::fs::write(
                root.join("chars/test.air"),
                "[Begin Action 0]\n0,0,0,0,1\n0,0,0,1,1",
            )
            .unwrap();
            let mut act = vec![0; 768];
            act[762..765].copy_from_slice(&[200, 20, 30]);
            std::fs::write(root.join("chars/alt.act"), act).unwrap();
            std::fs::write(root.join("chars/test.def"),"[Info]\nname=Original\n[Files]\nsprite=test.sff\nanim=test.air\npal2=alt.act\n[CustomEngine Preview]\naction=-1").unwrap();
            std::fs::write(root.join("stages/test.def"),"[StageInfo]\nlocalcoord=320,240\nzoffset=200\n[BGDef]\nspr=test.sff\n[BG tile]\nspriteno=0,0\ntile=1,1").unwrap();
            Self(root)
        }
        fn catalog(&self) -> Catalog {
            Catalog {
                motif: self.0.join("data/system.def"),
                sprite_archive: None,
                name: "Fixture".into(),
                grid_cells: Some(1),
                slots: vec![custom_engine::catalog::Slot {
                    reference: "test".into(),
                    order: None,
                    empty: false,
                    resolved: Some(self.0.join("chars/test.def")),
                }],
                stages: vec![custom_engine::catalog::Stage {
                    reference: "test".into(),
                    resolved: Some(self.0.join("stages/test.def")),
                }],
            }
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    #[ignore = "requires SDL dummy video driver"]
    fn workbench_worker_window_pause_step_reset_and_cancel() {
        let f = Fixture::new();
        let catalog = f.catalog();
        let menu = Menu {
            screen: custom_engine::menu::Screen::Review,
            fighters: [Some(0), Some(0)],
            fighter_palettes: [Some(1), Some(2)],
            stage: Some(0),
            ..Menu::default()
        };
        let request = Request::from_menu(&f.0, &catalog, &menu).unwrap();
        let assets = load(request, &ArchiveCache::default(), None, &|| false).unwrap();
        assert!(Arc::ptr_eq(&assets.fighters[0], &assets.fighters[1]));
        assert_eq!(assets.fighters[0].palette.chosen(Some(2)), Some(2));
        assert_eq!(assets.fighters[0].stance.action, 0); // preview opt-out must not disable battle stance
        let sdl = sdl3::init().unwrap();
        let video = sdl.video().unwrap();
        let window = video
            .window("Original battle fixture", 640, 480)
            .build()
            .unwrap();
        let mut canvas = sdl3::render::create_renderer(window, Some(c"software")).unwrap();
        let creator = canvas.texture_creator();
        let mut log = Logger::open();
        let mut b = Workbench::start(
            &f.0,
            &catalog,
            &menu,
            &creator,
            Arc::new(ArchiveCache::default()),
            None,
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while b.texture.is_none() || b.tick < 2 {
            assert!(
                Instant::now() < deadline,
                "workbench startup timed out: {:?}",
                b.error
            );
            b.draw(&mut canvas, &mut log).unwrap();
            assert!(canvas.present());
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(b.info.as_ref().unwrap().palettes, [Some(1), Some(2)]);
        b.key(Keycode::Space); // pause and flush the final in-flight frame
        for _ in 0..20 {
            b.draw(&mut canvas, &mut log).unwrap();
            thread::sleep(Duration::from_millis(5));
        }
        let paused = b.tick;
        for _ in 0..8 {
            b.draw(&mut canvas, &mut log).unwrap();
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(b.tick, paused);
        b.key(Keycode::N);
        while b.tick == paused {
            assert!(Instant::now() < deadline);
            b.draw(&mut canvas, &mut log).unwrap();
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(b.tick, paused + 1);
        b.key(Keycode::R);
        while b.tick != 0 {
            assert!(Instant::now() < deadline);
            b.draw(&mut canvas, &mut log).unwrap();
            thread::sleep(Duration::from_millis(5));
        }
        b.key(Keycode::F2);
        b.draw(&mut canvas, &mut log).unwrap();
        assert!(canvas.present());
        assert!(b.debug);
        drop(b); // cancel worker and release SDL texture before creator
        let cancelled = Workbench::start(
            &f.0,
            &catalog,
            &menu,
            &creator,
            Arc::new(ArchiveCache::default()),
            None,
        )
        .unwrap();
        drop(cancelled);
    }

    #[test]
    #[ignore = "requires local character and stage files"]
    fn local_battle_assets_and_frame() {
        let path = |key| PathBuf::from(std::env::var_os(key).expect(key));
        let root = path("CE_BATTLE_ROOT");
        let first = path("CE_BATTLE_P1");
        let second = std::env::var_os("CE_BATTLE_P2")
            .map(PathBuf::from)
            .unwrap_or_else(|| first.clone());
        let assets = load(
            Request {
                root,
                fighters: [first, second],
                palettes: [Some(1), Some(2)],
                stage: path("CE_BATTLE_STAGE"),
            },
            &ArchiveCache::default(),
            None,
            &|| false,
        )
        .unwrap();
        let mut state = BattleState::new(&assets.stage, assets.layout);
        let mut surface = BattleSurface::new(&assets.stage);
        let mut count = 0;
        let start = Instant::now();
        for _ in 0..120 {
            let actors: Vec<_> = assets
                .fighters
                .iter()
                .enumerate()
                .filter_map(|(i, f)| {
                    f.pose(
                        state.tick,
                        assets.stage.localcoord().0,
                        state.positions[i],
                        state.facing[i],
                        assets.palettes[i],
                    )
                })
                .collect();
            let frame = surface.render(&state.stage, state.camera, &actors).unwrap();
            assert_eq!(frame.rgba.len(), (frame.width * frame.height * 4) as usize);
            count += 1;
            state.advance(&assets.stage, assets.layout, VisualInput::default(), 1);
        }
        println!(
            "{} / {} on {}: {count} frames in {:.2} ms, {:.2} mean ms, {} stage warnings",
            assets.fighters[0].name,
            assets.fighters[1].name,
            assets.stage_name,
            start.elapsed().as_secs_f64() * 1000.,
            start.elapsed().as_secs_f64() * 1000. / count as f64,
            assets.stage.warnings().len()
        );
    }
}
