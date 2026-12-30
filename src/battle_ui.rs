//! Same-window workbench. Decode on a cancellable loader; simulation and native
//! SDL texture rendering run on the same UI thread and fixed clock.
use crate::{
    battle_audio::{BattleAudio, Command as AudioCommand},
    battle_gpu::NativeRenderer,
    battle_stream::SpriteStream,
    preview_ui::sprite_bitmap,
};
use custom_engine::{
    audio::{AudioPlan, AudioSettings, SoundEvent},
    battle::{
        ActionVisuals, BattleLayout, BattleState, FightFx, FighterAsset, FighterGeometry, Stance,
        VisualInput,
    },
    catalog::{Catalog, Def, resolve},
    command::{CommandBank, CommandState, InputFrame},
    core::FixedClock,
    diagnostics::Logger,
    expression_import::CompiledTriggers,
    menu::Menu,
    palette::load_bank,
    preview_data::{self, Kind},
    round_runtime::RoundTiming,
    script::CharacterScripts,
    sprite_file::{ArchiveCache, Id},
    stage_scene::{BattleSurface, StageDefinition, StageScene, project_origin},
    state_runtime::{LiveMatch, RuntimeProgram},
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
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

struct Request {
    root: PathBuf,
    fighters: [PathBuf; 2],
    palettes: [Option<u16>; 2],
    stage: PathBuf,
    motif: Option<PathBuf>,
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
            motif: Some(catalog.motif.clone()),
        })
    }
}
struct Assets {
    fighters: [Arc<FighterAsset>; 2],
    palettes: [Option<u16>; 2],
    stage: Arc<StageScene>,
    stage_name: String,
    layout: BattleLayout,
    audio: AudioPlan,
    scripts: [Option<Arc<CharacterScripts>>; 2],
    expressions: [Option<Arc<CompiledTriggers>>; 2],
    commands: [Option<Arc<CommandBank>>; 2],
    script_errors: [Option<String>; 2],
    runtime: [Option<Arc<RuntimeProgram>>; 2],
    action_visuals: [Option<Arc<ActionVisuals>>; 2],
    action_archives: [Option<PathBuf>; 2],
    round_timing: RoundTiming,
    round_source: String,
    fightfx: Option<FightFx>,
    fightfx_error: Option<String>,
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
    let mut palette = load_bank(root, path, prepared.definition(), &mut sprites, cancel)?;
    palette.load_effects(&mut sprites, cancel)?;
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
fn load_action_visuals(
    fighter: &FighterAsset,
    program: &RuntimeProgram,
    opponent: Option<&RuntimeProgram>,
    archive: &Path,
    archives: &ArchiveCache,
    cancel: &impl Fn() -> bool,
) -> Result<ActionVisuals, String> {
    let (mut sprites, _) = archives.open(archive)?;
    Ok(ActionVisuals::load_for_match(
        &fighter.stance,
        program,
        opponent,
        |id| {
            let index = sprites.find(id).ok_or("Action sprite missing")?;
            let recolor =
                sprites.uses_character_palette(index) && !fighter.palette.info.slots.is_empty();
            sprite_bitmap(&mut sprites, index).map(|b| (b, recolor))
        },
        cancel,
    ))
}
fn load_fightfx(
    root: &Path,
    fight: &Path,
    motif: Option<&Path>,
    runtime: &[Option<Arc<RuntimeProgram>>; 2],
    archives: &ArchiveCache,
    cancel: &impl Fn() -> bool,
) -> Result<FightFx, String> {
    let def = Def::load(fight)?;
    let find = |key: &str| -> Result<PathBuf, String> {
        let name = def
            .get("files", key)
            .ok_or_else(|| format!("Missing {key} in fight.def"))?;
        [
            fight.parent().ok_or("No fight.def parent")?,
            root,
            root.join("data").as_path(),
        ]
        .into_iter()
        .find_map(|base| resolve(root, base, name).ok().filter(|p| p.is_file()))
        .ok_or_else(|| format!("Missing {key}: {name}"))
    };
    let air = find("fightfx.air")?;
    let sff = find("fightfx.sff")?;
    let actions = custom_engine::scene::animations(&Def::load(&air)?);
    let (mut sprites, _) = archives.open(&sff)?;
    let number = |raw: Option<&str>, default: f32| {
        raw.and_then(|v| v.trim().parse::<f32>().ok())
            .filter(|n| n.is_finite() && *n > 0.)
            .unwrap_or(default)
    };
    let scale = number(def.get("fightfx", "scale"), 1.).clamp(0.01, 16.);
    let motif_def = motif.and_then(|p| Def::load(p).ok());
    let local_width = number(
        motif_def
            .as_ref()
            .and_then(|d| d.get("info", "localcoord"))
            .and_then(|s| s.split(',').next()),
        320.,
    )
    .clamp(64., 4096.);
    let preferred = runtime.iter().flatten().flat_map(|p| {
        p.spark_actions(true)
            .into_iter()
            .chain(p.common_effect_actions())
    });
    Ok(FightFx::load(
        actions,
        preferred,
        scale,
        local_width,
        |id| {
            let index = sprites.find(id).ok_or("Fightfx sprite missing")?;
            sprite_bitmap(&mut sprites, index)
        },
        cancel,
    ))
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
    let mut audio = AudioPlan::load(
        &request.root,
        &request.fighters,
        &request.stage,
        prepared.definition(),
    );
    // Script import runs on the existing cancellable asset worker, never the
    // 60 Hz render loop. Unusable scripts must not break the visual workbench.
    let mut scripts = [None, None];
    let mut expressions = [None, None];
    let mut commands = [None, None];
    let mut script_errors = [None, None];
    let mut runtime = [None, None];
    let mut action_visuals = [None, None];
    let mut action_archives = [None, None];
    for i in 0..2 {
        if cancel() {
            return Err("Cancelled".into());
        }
        if i == 1 && request.fighters[0] == request.fighters[1] {
            scripts[1] = scripts[0].clone();
            expressions[1] = expressions[0].clone();
            commands[1] = commands[0].clone();
            script_errors[1] = script_errors[0].clone();
            runtime[1] = runtime[0].clone();
            action_visuals[1] = action_visuals[0].clone();
            action_archives[1] = action_archives[0].clone();
            continue;
        }
        match CharacterScripts::load(&request.root, &request.fighters[i], cancel) {
            Ok(package) => {
                let compiled = CompiledTriggers::compile(&package, cancel)?;
                let compiled = Arc::new(compiled);
                expressions[i] = Some(compiled.clone());
                let (_, prepared) =
                    preview_data::prepare(&request.root, &request.fighters[i], Kind::Large);
                let build_runtime = || -> Result<_, String> {
                    let prepared = prepared?;
                    let air = prepared.air.as_ref().ok_or("AIR missing")?;
                    let actions = custom_engine::scene::animations(&Def::load(air)?);
                    let program =
                        Arc::new(RuntimeProgram::build(&package, compiled, actions, cancel)?);
                    // Both runtime programs must be known before warming
                    // artwork: ChangeAnim2 uses the other actor's timeline.
                    Ok((program, prepared.archive))
                };
                match build_runtime() {
                    Ok((program, archive)) => {
                        runtime[i] = Some(program);
                        action_archives[i] = Some(archive);
                    }
                    Err(e) => {
                        if cancel() {
                            return Err("Cancelled".into());
                        }
                        script_errors[i] = Some(format!("State runtime: {e}"));
                    }
                }
                commands[i] = Some(Arc::new(CommandBank::compile(&package, cancel)?));
                scripts[i] = Some(Arc::new(package));
            }
            Err(e) => {
                if cancel() {
                    return Err("Cancelled".into());
                }
                script_errors[i] = Some(e);
            }
        }
    }
    for i in 0..2 {
        if cancel() {
            return Err("Cancelled".into());
        }
        if i == 1 && request.fighters[0] == request.fighters[1] {
            action_visuals[1] = action_visuals[0].clone();
            runtime[1] = runtime[0].clone();
            action_archives[1] = action_archives[0].clone();
            script_errors[1] = script_errors[0].clone();
            continue;
        }
        let (Some(program), Some(archive)) = (&runtime[i], &action_archives[i]) else {
            continue;
        };
        let fighter = if i == 0 { &first } else { &second };
        match load_action_visuals(
            fighter,
            program,
            runtime[1 - i].as_deref(),
            archive,
            archives,
            cancel,
        ) {
            Ok(visuals) => action_visuals[i] = Some(Arc::new(visuals)),
            Err(e) => {
                if cancel() {
                    return Err("Cancelled".into());
                }
                script_errors[i] = Some(format!("Action artwork: {e}"));
                runtime[i] = None;
                action_archives[i] = None;
            }
        }
    }
    // The motif chooses the fight definition. Resolve inside the content
    // root and parse on the asset worker, never in the frame loop.
    let fight_path = request
        .motif
        .as_ref()
        .and_then(|motif| {
            let def = Def::load(motif).ok()?;
            let reference = def.get("files", "fight").unwrap_or("fight.def");
            [motif.parent()?, request.root.as_path()]
                .into_iter()
                .find_map(|base| {
                    resolve(&request.root, base, reference)
                        .ok()
                        .filter(|p| p.is_file())
                })
        })
        .or_else(|| resolve(&request.root, &request.root, "data/fight.def").ok());
    if let Some(path) = &fight_path {
        audio.load_common(&request.root, path);
    }
    let (round_timing, round_source) = fight_path
        .as_ref()
        .and_then(|path| {
            Def::load(path)
                .ok()
                .map(|def| (RoundTiming::from_def(&def), path.display().to_string()))
        })
        .unwrap_or_else(|| {
            (
                RoundTiming::default(),
                "default lab timing (fight.def unavailable)".into(),
            )
        });
    let (fightfx, fightfx_error) = match fight_path
        .as_ref()
        .ok_or_else(|| "fight.def unavailable".to_owned())
        .and_then(|path| {
            load_fightfx(
                &request.root,
                path,
                request.motif.as_deref(),
                &runtime,
                archives,
                cancel,
            )
        }) {
        Ok(fx) => (Some(fx), None),
        Err(error) => (None, Some(error)),
    };
    if cancel() {
        return Err("Cancelled".into());
    }
    Ok(Assets {
        fighters: [first, second],
        palettes: request.palettes,
        stage,
        stage_name,
        layout,
        audio,
        scripts,
        expressions,
        commands,
        script_errors,
        runtime,
        action_visuals,
        action_archives,
        round_timing,
        round_source,
        fightfx,
        fightfx_error,
    })
}
struct Info {
    names: [String; 2],
    palettes: [Option<u16>; 2],
    stage: String,
    warnings: Vec<String>,
    details: String,
}
enum WorkerMessage {
    Ready(Assets, Info),
    Error(String),
}

fn run_worker(
    request: Request,
    archives: Arc<ArchiveCache>,
    cached: Option<Arc<StageScene>>,
    cancelled: Arc<AtomicBool>,
    send: SyncSender<WorkerMessage>,
) {
    let cancel = || cancelled.load(Ordering::Acquire);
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
        warnings: {
            let mut warnings = stage.warnings().to_vec();
            if let Some(error) = &assets.fightfx_error {
                warnings.push(format!("Common hit sparks unavailable: {error}"));
            }
            warnings
        },
        details: format!(
            "Battle assets: actions {:?}, {} stage sprites, {} stage layers, {:.2} MiB fighter pixels/colors, {:.2} MiB stage, mirror shared={}, fightfx {} actions / {:.2} MiB, loaded {:.2} ms",
            [
                assets.fighters[0].stance.action,
                assets.fighters[1].stance.action
            ],
            stage.sprite_count(),
            stage.layer_count(),
            unique_bytes as f64 / 1048576.,
            stage.bytes() as f64 / 1048576.,
            Arc::ptr_eq(&assets.fighters[0], &assets.fighters[1]),
            assets.fightfx.as_ref().map_or(0, |fx| fx.actions.len()),
            assets.fightfx.as_ref().map_or(0, |fx| fx.bytes) as f64 / 1048576.,
            start.elapsed().as_secs_f64() * 1000.
        ),
    };
    if !cancel() {
        let _ = send.send(WorkerMessage::Ready(assets, info));
    }
}

pub struct Workbench<'a> {
    creator: &'a TextureCreator<WindowContext>,
    receive: Option<Receiver<WorkerMessage>>,
    cancelled: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    assets: Option<Assets>,
    stream_archives: Arc<ArchiveCache>,
    streams: [Option<SpriteStream>; 2],
    state: Option<BattleState>,
    renderer: NativeRenderer<'a>,
    cpu: bool,
    surface: Option<BattleSurface<Arc<StageScene>>>,
    texture: Option<Texture<'a>>,
    size: (u32, u32),
    info: Option<Info>,
    error: Option<String>,
    debug: bool,
    paused: bool,
    step: bool,
    reset: bool,
    skip_intro: bool,
    dirty: bool,
    command_frames: [InputFrame; 2],
    pending_buttons: [u16; 2],
    command_states: [Option<CommandState>; 2],
    collision_debug: bool,
    live: Option<LiveMatch>,
    live_diagnostics: usize,
    last_states: [i32; 2],
    missing_palettes: std::collections::BTreeSet<(usize, Id)>,
    live_logged_actions: std::collections::BTreeSet<(usize, i32)>,
    command_focused: bool,
    clock: FixedClock,
    last_frame: Instant,
    tick: u64,
    dropped: u64,
    metrics_since: Instant,
    frames: u64,
    render_ms: f64,
    measured_fps: f64,
    measured_ms: f64,
    backend: String,
    audio: Option<BattleAudio>,
    audio_available: bool,
    audio_settings: AudioSettings,
}
impl Drop for Workbench<'_> {
    fn drop(&mut self) {
        drop(self.audio.take());
        self.cancelled.store(true, Ordering::Release);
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
        audio_available: bool,
    ) -> Result<Self, String> {
        let request = Request::from_menu(root, catalog, menu)?;
        let cancelled = Arc::new(AtomicBool::new(false));
        let token = Arc::clone(&cancelled);
        let (send, receive) = mpsc::sync_channel(1);
        let stream_archives = archives.clone();
        let worker = thread::spawn(move || run_worker(request, archives, cached, token, send));
        Ok(Self {
            creator,
            receive: Some(receive),
            cancelled,
            worker: Some(worker),
            assets: None,
            stream_archives,
            streams: [None, None],
            state: None,
            renderer: NativeRenderer::new(creator),
            cpu: false,
            surface: None,
            texture: None,
            size: (0, 0),
            info: None,
            error: None,
            debug: false,
            paused: false,
            step: false,
            reset: true,
            skip_intro: false,
            dirty: true,
            command_frames: [InputFrame::default(); 2],
            pending_buttons: [0; 2],
            command_states: [None, None],
            collision_debug: false,
            live: None,
            live_diagnostics: 0,
            last_states: [0; 2],
            missing_palettes: Default::default(),
            live_logged_actions: Default::default(),
            command_focused: true,
            clock: FixedClock::default(),
            last_frame: Instant::now(),
            tick: 0,
            dropped: 0,
            metrics_since: Instant::now(),
            frames: 0,
            render_ms: 0.,
            measured_fps: 0.,
            measured_ms: 0.,
            backend: String::new(),
            audio: None,
            audio_available,
            audio_settings: menu.audio,
        })
    }
    pub fn input(&mut self, frames: [InputFrame; 2], focused: bool) {
        self.command_frames = frames;
        if focused != self.command_focused {
            self.clear_command_input();
        }
        self.command_focused = focused;
    }
    // Capture a short button tap arriving between simulation samples. It is
    // consumed on the next tick only; held state is sampled independently.
    pub fn latch_button(&mut self, player: usize, button: u16) {
        if self.assets.is_some() && self.command_focused && !self.paused {
            self.pending_buttons[player] |= button;
        }
    }
    pub fn clear_command_input(&mut self) {
        self.pending_buttons = [0; 2];
        for state in self.command_states.iter_mut().flatten() {
            state.rebase();
        }
    }
    pub fn audio_settings(&self) -> AudioSettings {
        self.audio_settings
    }
    fn audio_cmd(&mut self, c: AudioCommand) {
        if let Some(audio) = &mut self.audio {
            audio.send(c);
        }
    }
    pub fn key(&mut self, key: Keycode) {
        match key {
            Keycode::Space => {
                self.paused = !self.paused;
                self.pending_buttons = [0; 2];
                self.audio_cmd(AudioCommand::Pause(self.paused));
                self.clock.reset_fraction();
                self.last_frame = Instant::now();
            }
            Keycode::N => {
                self.paused = true;
                self.audio_cmd(AudioCommand::Pause(true));
                self.step = true;
            }
            Keycode::R => {
                self.reset = true;
                self.skip_intro = false;
            }
            Keycode::Return | Keycode::KpEnter => {
                if self.live.as_ref().is_some_and(|m| {
                    m.round_phase() != custom_engine::round_runtime::RoundPhase::Active
                }) {
                    self.skip_intro = true;
                    self.reset = true;
                }
            }
            Keycode::F1 => self.debug = !self.debug,
            Keycode::F2 => self.collision_debug = !self.collision_debug,
            // Workbench-only test convenience, no script or content edits.
            Keycode::F3 => {
                if let Some(live) = &mut self.live {
                    for actor in &mut live.actors {
                        actor.power = actor.power_max;
                    }
                }
            }
            _ => {}
        }
    }
    fn poll(&mut self, log: &mut Logger) {
        match self.receive.as_ref().map(Receiver::try_recv) {
            Some(Ok(WorkerMessage::Ready(assets, info))) => {
                log.info(&info.details);
                for w in &info.warnings {
                    log.info(format!("Battle stage: {w}"));
                }
                let shared = assets.scripts[0]
                    .as_ref()
                    .zip(assets.scripts[1].as_ref())
                    .is_some_and(|(a, b)| Arc::ptr_eq(a, b));
                for i in 0..2 {
                    if let Some(scripts) = &assets.scripts[i] {
                        log.info(format!(
                            "P{} scripts: {} (mirror shared={shared}; parse only)",
                            i + 1,
                            scripts.stats
                        ));
                        if !shared || i == 0 {
                            for d in scripts.diagnostics.items.iter().take(6) {
                                log.info(format!("Script warning: {d}"));
                            }
                            if scripts.diagnostics.total > 6 {
                                log.info(format!(
                                    "{} additional script diagnostics; see --character-scripts",
                                    scripts.diagnostics.total - 6
                                ));
                            }
                        }
                    } else if let Some(error) = &assets.script_errors[i] {
                        log.info(format!("P{} scripts unavailable: {error}", i + 1));
                    }
                }
                for (i, compiled) in assets.expressions.iter().enumerate() {
                    if let Some(c) = compiled {
                        log.info(format!(
                            "P{} expressions: {} (compiled for battle)",
                            i + 1,
                            c.stats
                        ));
                        if !shared || i == 0 {
                            for d in c.diagnostics.iter().take(6) {
                                log.info(format!("Expression warning: {d}"));
                            }
                            let n =
                                c.stats.syntax_errors + c.stats.budget_skips + c.stats.invalid_keys;
                            if n > 6 {
                                log.info(format!("{} additional expression diagnostics; see --character-expressions",n-6));
                            }
                        }
                    }
                }
                for (i, bank) in assets.commands.iter().enumerate() {
                    if let Some(bank) = bank {
                        log.info(format!(
                            "P{} CMD: {} (compiled for battle)",
                            i + 1,
                            bank.stats
                        ));
                        if !shared || i == 0 {
                            for notice in bank.remap_diagnostics.iter().take(6) {
                                log.info(format!("CMD remap: {notice}"));
                            }
                            for warning in bank.diagnostics.iter().take(6) {
                                log.info(format!("CMD warning: {warning}"));
                            }
                        }
                        let mut state = CommandState::new(Arc::clone(bank));
                        state.rebase();
                        self.command_states[i] = Some(state);
                    }
                }
                self.pending_buttons = [0; 2];
                for i in 0..2 {
                    if let (Some(p), Some(v)) = (&assets.runtime[i], &assets.action_visuals[i]) {
                        log.info(format!("P{} live state plan: {} supported, {} unsupported, {} invalid, {} duplicate positive states excluded; {} AIR frames; {} actions render-ready, {:.2} MiB extra pixels",i+1,p.supported,p.unsupported,p.invalid,p.excluded_duplicates,p.action_frames,v.count(),v.bytes() as f64 / 1048576.));
                    } else {
                        log.info(format!(
                            "P{} live state plan unavailable: {:?}",
                            i + 1,
                            assets.script_errors[i]
                        ));
                    }
                }
                for warning in &assets.audio.warnings {
                    log.info(format!("Battle audio: {warning}"));
                }
                if self.audio_available {
                    self.audio = Some(BattleAudio::start(
                        assets.audio.clone(),
                        self.audio_settings,
                        self.paused,
                    ));
                } else {
                    log.info("Battle audio subsystem unavailable");
                }
                self.state = Some(BattleState::new(&assets.stage, assets.layout));
                self.streams = std::array::from_fn(|i| {
                    if i == 1 && Arc::ptr_eq(&assets.fighters[0], &assets.fighters[1]) {
                        return None;
                    }
                    assets.action_archives[i].as_ref().map(|path| {
                        SpriteStream::start(
                            path.clone(),
                            self.stream_archives.clone(),
                            !assets.fighters[i].palette.info.slots.is_empty(),
                        )
                    })
                });
                self.assets = Some(assets);
                self.info = Some(info);
                self.last_frame = Instant::now();
                self.metrics_since = self.last_frame;
                self.receive = None;
            }
            Some(Ok(WorkerMessage::Error(e))) => {
                log.info(format!("Battle workbench: {e}"));
                self.error = Some(e);
                self.receive = None;
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.error = Some("Battle loading worker stopped unexpectedly".into());
                self.receive = None;
            }
            _ => {}
        }
    }
    fn advance(&mut self, log: &mut Logger) {
        let now = Instant::now();
        let elapsed = now.saturating_duration_since(self.last_frame);
        self.last_frame = now;
        let (Some(a), Some(s)) = (&self.assets, &mut self.state) else {
            return;
        };
        if std::mem::take(&mut self.reset) {
            if let Some(audio) = &mut self.audio {
                audio.send(AudioCommand::Reset);
            }
            *s = BattleState::new(&a.stage, a.layout);
            self.live = {
                match (&a.runtime[0], &a.runtime[1]) {
                    (Some(p), Some(q)) => {
                        let scales = std::array::from_fn(|i| {
                            f64::from(a.stage.localcoord().0 / a.fighters[i].geometry.local_width)
                        });
                        let programs = [p.clone(), q.clone()];
                        let idle = std::array::from_fn(|i| a.fighters[i].stance.action);
                        let palettes = std::array::from_fn(|i| {
                            a.fighters[i].palette.chosen(a.palettes[i]).unwrap_or(1)
                        });
                        let mut live = if !std::mem::take(&mut self.skip_intro) {
                            log.info(format!(
                                "Round start timing: {:?} from {}",
                                a.round_timing, a.round_source
                            ));
                            LiveMatch::new_round(
                                programs,
                                s.positions,
                                s.facing,
                                scales,
                                idle,
                                palettes,
                                a.round_timing,
                            )
                        } else {
                            LiveMatch::new_with_palettes(
                                programs,
                                s.positions,
                                s.facing,
                                scales,
                                idle,
                                palettes,
                            )
                        };
                        if let Some(fx) = &a.fightfx {
                            live.set_common_sparks(fx.actions.clone());
                        }
                        live.set_stage_bounds(a.layout.movement_bounds);
                        live.set_combat(true);
                        live.set_screen_limits(
                            a.layout.reachable_bounds(),
                            a.layout.maximum_screen_gap(),
                        );
                        Some(live)
                    }
                    _ => {
                        log.info("Battle runtime unavailable for this pair");
                        self.error = Some(
                            "Character state program unavailable. See log for details.".into(),
                        );
                        None
                    }
                }
            };
            self.live_diagnostics = 0;
            self.live_logged_actions.clear();
            self.last_states =
                std::array::from_fn(|i| self.live.as_ref().map_or(0, |m| m.actors[i].state));
            if let Some(live) = &self.live {
                log.info(format!(
                    "Combat started: {} (reset; hit resolution ON)",
                    live.round_phase().label()
                ));
                // Render the real initial state and axes immediately, including authored intros.
                for i in 0..2 {
                    s.positions[i] = live.stage_position(i);
                    s.facing[i] = live.actors[i].facing;
                }
                s.follow(a.layout);
            }
            self.pending_buttons = [0; 2];
            for command in self.command_states.iter_mut().flatten() {
                command.reset();
                command.rebase();
            }
            self.clock = FixedClock::default();
            self.step = false;
            self.dirty = true;
        } else if self.live.is_some() && self.error.is_none() {
            let step = std::mem::take(&mut self.step);
            let ticks = if self.paused {
                self.clock.reset_fraction();
                u32::from(step)
            } else {
                self.clock.advance(elapsed)
            };
            if ticks > 0 {
                for _ in 0..ticks {
                    if self.command_focused {
                        for (i, commands) in self.command_states.iter_mut().enumerate() {
                            if let Some(c) = commands {
                                let mut frame = self.command_frames[i];
                                frame.buttons |= std::mem::take(&mut self.pending_buttons[i]);
                                let hitpause = self
                                    .live
                                    .as_ref()
                                    .is_some_and(|m| m.actors[i].combat.pause > 0);
                                let end_buffer =
                                    self.live.as_ref().is_some_and(|m| m.end_command_buffer(i));
                                c.advance_with_pause(frame, s.facing[i], hitpause, end_buffer);
                                if self.debug && c.new_names().next().is_some() {
                                    let names =
                                        c.new_names().take(8).collect::<Vec<_>>().join(", ");
                                    let total = c.new_names().count();
                                    let clipped: String = names.chars().take(200).collect();
                                    log.info(format!(
                                        "CMD P{} tick {} {}: {}{}",
                                        i + 1,
                                        s.tick + 1,
                                        frame.held(s.facing[i]),
                                        clipped,
                                        if total > 8 { " ..." } else { "" }
                                    ));
                                }
                            }
                        }
                    }
                    if let Some(live) = &mut self.live {
                        // Focus loss already rebases both buffers; keep the
                        // inactive banks available to negative command triggers.
                        let frames = std::array::from_fn(|i| self.command_states[i].as_ref());
                        let old_phase = live.round_phase();
                        let previous_hits = live.actors.each_ref().map(|actor| actor.combat.hits);
                        let previous_blocks =
                            live.actors.each_ref().map(|actor| actor.combat.blocks);
                        let previous_life = live.actors.each_ref().map(|actor| actor.life);
                        live.set_audio_view(
                            f64::from(s.camera.x),
                            f64::from(a.stage.localcoord().0 * 0.5 / s.camera.zoom.max(0.001)),
                        );
                        if !s.manual_camera {
                            live.set_camera_center(f64::from(s.camera.x));
                            let half = a.stage.localcoord().0 * 0.5;
                            let zoom = s.camera.zoom.max(0.001);
                            let (left, right) = a.layout.screen_margins;
                            live.set_gameplay_edges((
                                f64::from(s.camera.x - (half - left) / zoom),
                                f64::from(s.camera.x + (half - right) / zoom),
                            ));
                        }
                        live.advance(frames);
                        for event in live.drain_sound_events() {
                            if let Some(audio) = &mut self.audio {
                                audio.send(match event {
                                    SoundEvent::StopAll => AudioCommand::StopAll,
                                    SoundEvent::Play(cue) => AudioCommand::Play(cue),
                                    SoundEvent::Stop { owner, channel } => {
                                        AudioCommand::Stop { owner, channel }
                                    }
                                });
                            }
                        }
                        for i in 0..2 {
                            let blocked = live.actors[i].combat.blocks != previous_blocks[i];
                            if blocked || live.actors[i].combat.hits != previous_hits[i] {
                                let j = 1 - i;
                                log.info(format!(
                                    "{} P{} -> P{} tick {} damage {} HP {} state {}",
                                    if blocked { "BLOCK" } else { "HIT" },
                                    i + 1,
                                    j + 1,
                                    live.tick,
                                    previous_life[j] - live.actors[j].life,
                                    live.actors[j].life,
                                    live.actors[j].state
                                ));
                            }
                        }
                        if live.round_mode() && old_phase != live.round_phase() {
                            log.info(format!(
                                "ROUND tick {}: {} -> {} (RoundState={})",
                                live.tick,
                                old_phase.label(),
                                live.round_phase().label(),
                                live.round_phase().state()
                            ));
                        }
                        for i in 0..2 {
                            let actor = &live.actors[i];
                            s.positions[i] = live.stage_position(i);
                            s.facing[i] = actor.facing;
                            if actor.state != self.last_states[i] {
                                if self.debug {
                                    log.info(format!(
                                        "STATE P{} tick {} {} -> {} anim {} ctrl {}",
                                        i + 1,
                                        live.tick,
                                        self.last_states[i],
                                        actor.state,
                                        actor.anim,
                                        actor.ctrl
                                    ));
                                }
                                self.last_states[i] = actor.state;
                            }
                        }
                        for d in &live.diagnostics[self.live_diagnostics..] {
                            log.info(format!("STATE warning: {d}"));
                        }
                        self.live_diagnostics = live.diagnostics.len();
                        s.set_extra_tracking(
                            live.helpers()
                                .map(|h| (live.helper_world_position(h), h.actor.move_camera)),
                        );
                        s.advance_view_clock(
                            &a.stage,
                            a.layout,
                            VisualInput::default(),
                            live.actors.each_ref().map(|actor| actor.move_camera),
                            live.background_paused(),
                        );
                        s.update_cinematic(a.layout, live.script_zoom());
                        s.stage.hidden_layers = live.hidden_stage_layers();
                        s.stage.color_fx = live.background_palette();
                        s.stage.all_fx = live.all_palette();
                        // A zero RGB multiplier makes every stage texel black.
                        // With a black clear and no global tint, drawing those
                        // layers cannot change the result. Leave actor FX intact.
                        if s.stage.color_fx.mul == [0; 3] && s.stage.all_fx == Default::default() {
                            s.stage.hidden_layers = [true; 2];
                            s.stage.color_fx = Default::default();
                        }
                        s.stage.shake_y = live.screen_shake();
                        s.stage.env_color = live.environment_color();
                        s.stage.brightness = if live.darken_owner().is_some() {
                            128
                        } else {
                            255
                        };
                        if live.tick % 120 == 0 {
                            log.info(format!(
                                "STATE tick {} P1 {:?} P2 {:?}",
                                live.tick, live.stats[0], live.stats[1]
                            ));
                        }
                    }
                }
                self.dirty = true;
            }
        }
        self.tick = s.tick;
        self.dropped = self.clock.dropped_ticks;
    }
    fn stream_slot(a: &Assets, i: usize) -> usize {
        if i == 1 && Arc::ptr_eq(&a.fighters[0], &a.fighters[1]) {
            0
        } else {
            i
        }
    }
    fn stream_artwork(&mut self, log: &mut Logger) {
        for stream in self.streams.iter_mut().flatten() {
            if stream.poll(|message| log.info(message)) {
                self.dirty = true;
            }
        }
        let mut wanted: [Vec<Id>; 2] = [Vec::new(), Vec::new()];
        if let (Some(a), Some(live)) = (&self.assets, &self.live) {
            // Current frames first, then up to 12 upcoming tick samples.
            for offset in 0..=12 {
                for (i, actor) in live
                    .actors
                    .iter()
                    .enumerate()
                    .chain(live.helpers().map(|h| (h.root, &h.actor)))
                {
                    if !actor.visible() {
                        continue;
                    }
                    let (Some(program), Some(visuals)) =
                        (&a.runtime[actor.anim_owner], &a.action_visuals[i])
                    else {
                        continue;
                    };
                    if actor.anim_owner == i && visuals.has(actor.anim) {
                        continue;
                    }
                    let Some(animation) = program.action(actor.anim) else {
                        continue;
                    };
                    let frame = animation.frame_at(actor.render_elapsed().saturating_add(offset));
                    if frame.duration == 0 {
                        continue;
                    }
                    let Some(sprite) = frame.sprite else {
                        continue;
                    };
                    let id = Id(sprite.0, sprite.1);
                    if a.fighters[i].has_action_sprite(visuals, id) {
                        continue;
                    }
                    let slot = Self::stream_slot(a, i);
                    if let Some(stream) = &self.streams[slot] {
                        if !stream.visuals.has(id)
                            && !stream.missing(id)
                            && self.live_logged_actions.len() < 32
                            && self.live_logged_actions.insert((i, actor.anim))
                        {
                            log.info(format!(
                                "STATE P{} action {} artwork requested from stream",
                                i + 1,
                                actor.anim
                            ));
                        }
                        if wanted[slot].len() < 96 && !wanted[slot].contains(&id) {
                            wanted[slot].push(id);
                        }
                    }
                }
                for effect in live.explods().iter().filter(|e| !e.common) {
                    let i = effect.owner;
                    let (Some(program), Some(visuals)) = (&a.runtime[i], &a.action_visuals[i])
                    else {
                        continue;
                    };
                    let Some(animation) = program.action(effect.action) else {
                        continue;
                    };
                    let frame = animation.frame_at(effect.frame_time.saturating_add(offset));
                    let Some(sprite) = frame.sprite.filter(|_| frame.duration != 0) else {
                        continue;
                    };
                    let id = Id(sprite.0, sprite.1);
                    if a.fighters[i].has_action_sprite(visuals, id) {
                        continue;
                    }
                    let slot = Self::stream_slot(a, i);
                    if let Some(stream) = &self.streams[slot]
                        && !stream.missing(id)
                        && wanted[slot].len() < 96
                        && !wanted[slot].contains(&id)
                    {
                        wanted[slot].push(id);
                    }
                }
                for effect in live
                    .projectiles()
                    .iter()
                    .filter(|x| x.owner == 1)
                    .chain(live.projectiles().iter().filter(|x| x.owner == 0))
                {
                    let i = effect.owner;
                    let (Some(program), Some(visuals)) = (&a.runtime[i], &a.action_visuals[i])
                    else {
                        continue;
                    };
                    let Some(animation) = program.action(effect.action) else {
                        continue;
                    };
                    let frame = animation.frame_at(effect.frame_time.saturating_add(offset));
                    let Some(sprite) = frame.sprite.filter(|_| frame.duration != 0) else {
                        continue;
                    };
                    let id = Id(sprite.0, sprite.1);
                    if a.fighters[i].has_action_sprite(visuals, id) {
                        continue;
                    }
                    let slot = Self::stream_slot(a, i);
                    if let Some(stream) = &self.streams[slot]
                        && !stream.missing(id)
                        && wanted[slot].len() < 96
                        && !wanted[slot].contains(&id)
                    {
                        wanted[slot].push(id);
                    }
                }
                for spark in live.hit_sparks().iter().filter(|s| !s.reference.common) {
                    let i = spark.owner;
                    let (Some(program), Some(visuals)) = (&a.runtime[i], &a.action_visuals[i])
                    else {
                        continue;
                    };
                    let Some(animation) = program.action(spark.reference.action) else {
                        continue;
                    };
                    let frame = animation.frame_at(spark.elapsed.saturating_add(offset));
                    let Some(sprite) = frame.sprite.filter(|_| frame.duration != 0) else {
                        continue;
                    };
                    let id = Id(sprite.0, sprite.1);
                    if a.fighters[i].has_action_sprite(visuals, id) {
                        continue;
                    }
                    let slot = Self::stream_slot(a, i);
                    if let Some(stream) = &self.streams[slot]
                        && !stream.missing(id)
                        && wanted[slot].len() < 96
                        && !wanted[slot].contains(&id)
                    {
                        wanted[slot].push(id);
                    }
                }
            }
            // Request the first few frames of literal Explods and Projectiles in the current
            // state before their Animelem trigger fires. Current visible
            // images remain ahead of speculation in the stream queue.
            for (i, actor) in live
                .actors
                .iter()
                .enumerate()
                .chain(live.helpers().map(|h| (h.root, &h.actor)))
            {
                let (Some(program), Some(visuals)) =
                    (&a.runtime[actor.state_owner], &a.action_visuals[i])
                else {
                    continue;
                };
                let slot = Self::stream_slot(a, i);
                let Some(stream) = &self.streams[slot] else {
                    continue;
                };
                let effects = program.effect_actions(actor.state, false);
                for offset in 0..4 {
                    for &action in &effects {
                        let Some(frame) = program.action(action).and_then(|a| a.frames.get(offset))
                        else {
                            continue;
                        };
                        let Some(sprite) = frame.sprite.filter(|_| frame.duration != 0) else {
                            continue;
                        };
                        let id = Id(sprite.0, sprite.1);
                        if wanted[slot].len() < 96
                            && !wanted[slot].contains(&id)
                            && !a.fighters[i].has_action_sprite(visuals, id)
                            && !stream.missing(id)
                        {
                            wanted[slot].push(id);
                        }
                    }
                }
            }
        }
        for (stream, ids) in self.streams.iter_mut().zip(wanted) {
            if let Some(stream) = stream {
                stream.request(&ids);
            }
        }
    }
    fn artwork_status(&self, i: usize) -> &'static str {
        let (Some(a), Some(live)) = (&self.assets, &self.live) else {
            return "";
        };
        let actor = &live.actors[i];
        let (Some(program), Some(visuals)) = (&a.runtime[actor.anim_owner], &a.action_visuals[i])
        else {
            return "ART MISSING";
        };
        let Some(animation) = program.action(actor.anim) else {
            return "AIR MISSING";
        };
        let frame = animation.frame_at(actor.render_elapsed());
        if frame.duration == 0 {
            return "";
        }
        let Some(sprite) = frame.sprite else {
            return "";
        };
        let id = Id(sprite.0, sprite.1);
        if a.fighters[i].has_action_sprite(visuals, id) {
            return "";
        }
        match &self.streams[Self::stream_slot(a, i)] {
            Some(stream) if stream.visuals.has(id) => "",
            Some(stream) if !stream.missing(id) => "ART LOADING",
            _ => "ART MISSING",
        }
    }
    fn scene(&mut self, canvas: &mut WindowCanvas, log: &mut Logger) -> Result<(), String> {
        let (Some(a), Some(s)) = (&self.assets, &self.state) else {
            return Ok(());
        };
        let start = Instant::now();
        let local = a.stage.localcoord();
        // Reserve space for the workbench controls instead of painting them
        // over fighters' feet. The game view can use the full window later.
        let top = if self.debug && self.live.is_some() {
            132.
        } else {
            67.
        };
        let available = 446. - top;
        let scale = (640. / local.0).min(available / local.1);
        let (w, h) = (local.0 * scale, local.1 * scale);
        let (x, y) = ((640. - w) * 0.5, top + (available - h) * 0.5);
        let viewport = FRect::new(x, y, w, h);
        let mut ordered: Vec<_> = a
            .fighters
            .iter()
            .enumerate()
            .filter_map(|(i, f)| {
                if let (Some(live), Some(visuals)) = (&self.live, &a.action_visuals[i])
                    && let Some(program) = &a.runtime[live.actors[i].anim_owner]
                {
                    let actor = &live.actors[i];
                    let stream = self.streams[Self::stream_slot(a, i)]
                        .as_ref()
                        .map(|s| &s.visuals);
                    return f
                        .scripted_pose(
                            visuals,
                            stream,
                            program,
                            actor,
                            local.0,
                            s.positions[i],
                            s.facing[i],
                            a.palettes[i],
                        )
                        .map(|mut pose| {
                            if live.darken_owner().is_some_and(|owner| owner != i) {
                                pose.brightness = 128;
                            }
                            apply_actor_palette(&mut pose, actor, f);
                            pose.color_fx = actor.palette_effect();
                            (actor.sprpriority, pose)
                        });
                }
                f.pose(s.tick, local.0, s.positions[i], s.facing[i], a.palettes[i])
                    .map(|pose| (0, pose))
            })
            .collect();
        if let Some(live) = &self.live {
            for helper in live.helpers() {
                let i = helper.root;
                let actor = &helper.actor;
                if !actor.visible() {
                    continue;
                }
                let (Some(program), Some(visuals)) =
                    (&a.runtime[actor.anim_owner], &a.action_visuals[i])
                else {
                    continue;
                };
                let stream = self.streams[Self::stream_slot(a, i)]
                    .as_ref()
                    .map(|s| &s.visuals);
                if let Some(mut pose) = a.fighters[i].action_pose_streamed(
                    visuals,
                    stream,
                    program,
                    actor.anim,
                    actor.render_elapsed(),
                    local.0,
                    live.helper_world_position(helper),
                    actor.facing,
                    Some(actor.palette),
                ) {
                    let factor = local.0 / a.fighters[i].geometry.local_width;
                    let size = [
                        helper.scale[0] * actor.draw_scale[0],
                        helper.scale[1] * actor.draw_scale[1],
                    ];
                    if size.contains(&0.) {
                        continue;
                    }
                    pose.scale = (factor * size[0].abs() as f32, factor * size[1].abs() as f32);
                    pose.frame.flip_x ^= size[0] < 0.;
                    pose.frame.flip_y ^= size[1] < 0.;
                    if size[0] < 0. {
                        pose.frame.x = pose.frame.x.saturating_neg();
                    }
                    if size[1] < 0. {
                        pose.frame.y = pose.frame.y.saturating_neg();
                    }
                    pose.angle = actor.draw_angle as f32;
                    pose.position.0 += actor.draw_offset[0] as f32;
                    pose.position.1 += actor.draw_offset[1] as f32;
                    if live.darken_owner().is_some_and(|owner| owner != i) {
                        pose.brightness = 128;
                    }
                    apply_actor_palette(&mut pose, actor, &a.fighters[i]);
                    pose.color_fx = actor.palette_effect();
                    ordered.push((actor.sprpriority, pose));
                }
            }
            // Projectile AIR blending is independent of the firing helper's Trans.
            for effect in live.projectiles() {
                let i = effect.owner;
                let (Some(program), Some(visuals)) = (&a.runtime[i], &a.action_visuals[i]) else {
                    continue;
                };
                let stream = self.streams[Self::stream_slot(a, i)]
                    .as_ref()
                    .map(|s| &s.visuals);
                if let Some(mut pose) = a.fighters[i].action_pose_streamed(
                    visuals,
                    stream,
                    program,
                    effect.action,
                    effect.frame_time,
                    local.0,
                    (effect.position[0] as f32, effect.position[1] as f32),
                    effect.facing,
                    Some(effect.palette),
                ) {
                    if effect.scale.contains(&0.) {
                        continue;
                    }
                    let factor = local.0 / a.fighters[i].geometry.local_width;
                    pose.scale = (
                        factor * effect.scale[0].abs() as f32,
                        factor * effect.scale[1].abs() as f32,
                    );
                    if effect.scale[0] < 0. {
                        pose.frame.flip_x ^= true;
                        pose.frame.x = pose.frame.x.saturating_neg();
                    }
                    if effect.scale[1] < 0. {
                        pose.frame.flip_y ^= true;
                        pose.frame.y = pose.frame.y.saturating_neg();
                    }
                    if let Some(id) = effect.mappings.lookup(pose.bitmap.palette_source)
                        && let Some(colors) = a.fighters[i].palette.effect_colors(id)
                    {
                        pose.palette = Some(colors);
                    }
                    if !effect.ownpal {
                        pose.color_fx = live.actors[i].palette_effect();
                    }
                    if live.darken_owner().is_some_and(|owner| owner != i) {
                        pose.brightness = 128;
                    }
                    ordered.push((effect.priority, pose));
                }
            }
            for effect in live.explods() {
                let i = effect.owner;
                let (position, screen_scale) = effect.draw_transform(
                    local.0,
                    a.stage.ground() + s.stage.shake_y,
                    s.draw_camera(),
                );
                let (pose, factor) = if effect.common {
                    let Some(fx) = &a.fightfx else {
                        continue;
                    };
                    (
                        fx.action_pose(
                            effect.action,
                            effect.frame_time,
                            local.0,
                            position,
                            effect.facing,
                        ),
                        local.0 / fx.local_width * fx.scale,
                    )
                } else {
                    let (Some(program), Some(visuals)) = (&a.runtime[i], &a.action_visuals[i])
                    else {
                        continue;
                    };
                    let loader = self.streams[Self::stream_slot(a, i)].as_ref();
                    let stream = loader.map(|s| &s.visuals);
                    let Some(animation) = program.action(effect.action) else {
                        continue;
                    };
                    let tick = effect_sample(animation, effect.frame_time, |id| {
                        if a.fighters[i].has_action_sprite(visuals, id)
                            || stream.is_some_and(|s| s.has(id))
                        {
                            Some(true)
                        } else if loader.is_some_and(|s| !s.missing(id)) {
                            Some(false)
                        } else {
                            None
                        }
                    });
                    (
                        a.fighters[i].action_pose_streamed(
                            visuals,
                            stream,
                            program,
                            effect.action,
                            tick,
                            local.0,
                            position,
                            effect.facing,
                            Some(effect.palette),
                        ),
                        local.0 / a.fighters[i].geometry.local_width,
                    )
                };
                if let Some(mut pose) = pose {
                    let factor = factor * screen_scale;
                    if effect.scale.iter().any(|v| *v == 0.) {
                        continue;
                    }
                    pose.scale = (
                        factor * effect.scale[0].abs() as f32,
                        factor * effect.scale[1].abs() as f32,
                    );
                    let (flip_y, turn) =
                        effect_transform(effect.angle, effect.vfacing, effect.scale);
                    pose.frame.flip_x ^= effect.scale[0] < 0.;
                    pose.frame.flip_y ^= flip_y;
                    if effect.scale[0] < 0. {
                        pose.frame.x = pose.frame.x.saturating_neg();
                    }
                    if flip_y {
                        pose.frame.y = pose.frame.y.saturating_neg();
                    }
                    if let Some(blend) = effect.blend {
                        pose.frame.stage_blend = Some(blend);
                    }
                    // Override even independent indexed artwork, on both warm
                    // and streamed paths. Truecolor pixels ignore palettes.
                    if let Some(id) = effect
                        .remappal
                        .or_else(|| effect.mappings.lookup(pose.bitmap.palette_source))
                    {
                        if let Some(colors) = a.fighters[i].palette.effect_colors(id) {
                            pose.palette = Some(colors);
                        } else if self.missing_palettes.len() < 32
                            && self.missing_palettes.insert((i, id))
                        {
                            log.info(format!("P{} Explod {}: unavailable RemapPal {},{}; keeping original colors",i+1,effect.action,id.0,id.1));
                        }
                    }
                    pose.ontop = effect.ontop;
                    pose.angle = turn;
                    if live.darken_owner().is_some_and(|owner| owner != i) {
                        pose.brightness = 128;
                    }
                    pose.color_fx = live.explod_palette_effect(effect);
                    ordered.push((effect.priority, pose));
                }
            }
            for spark in live.hit_sparks() {
                if spark.reference.common {
                    if let Some(pose) = a.fightfx.as_ref().and_then(|fx| fx.pose(spark, local.0)) {
                        ordered.push((0, pose));
                    }
                    continue;
                }
                let i = spark.owner;
                let (Some(program), Some(visuals)) = (&a.runtime[i], &a.action_visuals[i]) else {
                    continue;
                };
                let stream = self.streams[Self::stream_slot(a, i)]
                    .as_ref()
                    .map(|s| &s.visuals);
                if let Some(mut pose) = a.fighters[i].action_pose_streamed(
                    visuals,
                    stream,
                    program,
                    spark.reference.action,
                    spark.elapsed,
                    local.0,
                    (spark.position[0] as f32, spark.position[1] as f32),
                    spark.facing,
                    Some(spark.palette),
                ) {
                    let scale = local.0 / a.fighters[i].geometry.local_width;
                    pose.scale = (scale, scale);
                    pose.ontop = true;
                    ordered.push((0, pose));
                }
            }
        }
        // Legacy normal sprite queues insert before an existing equal priority.
        // Ontop Explods bypass that queue and retain their direct traversal order.
        let mut ordered: Vec<_> = ordered.into_iter().enumerate().collect();
        ordered.sort_by_key(|(submitted, (priority, pose))| {
            sprite_order(*priority, pose.ontop, *submitted)
        });
        let actors: Vec<_> = ordered
            .into_iter()
            .map(|(_, (_, mut pose))| {
                pose.all_fx = s.stage.all_fx;
                pose
            })
            .collect();
        let draw_camera = s.draw_camera();
        let default_fx = custom_engine::stage_scene::ColorFx::default();
        let effects_cpu = s.stage.all_fx != default_fx || s.stage.env_color.is_some();

        if self.backend.is_empty() {
            // SAFETY: Canvas owns a live renderer on this thread. SDL owns
            // the name pointer; copy immediately.
            let ptr = unsafe { sdl3::sys::render::SDL_GetRendererName(canvas.raw()) };
            self.backend = if ptr.is_null() {
                "unknown".into()
            } else {
                unsafe { std::ffi::CStr::from_ptr(ptr) }
                    .to_string_lossy()
                    .into_owned()
            };
            log.info(format!("Battle native renderer: {}", self.backend));
        }
        if !self.cpu && !effects_cpu {
            let result = a
                .stage
                .native_draws(&s.stage, draw_camera, &actors)
                .and_then(|draws| {
                    self.renderer.render(
                        canvas,
                        viewport,
                        local,
                        a.stage.battle_clear(&s.stage),
                        &draws,
                    )
                });
            if let Err(e) = result {
                log.info(format!("Native renderer fallback: {e}"));
                self.cpu = true;
                self.dirty = true;
                self.renderer.clear();
                canvas.set_draw_color(Color::RGB(5, 8, 12));
                canvas.clear();
            }
        }
        if self.cpu || effects_cpu {
            if effects_cpu || self.dirty || self.texture.is_none() {
                let surface = self
                    .surface
                    .get_or_insert_with(|| BattleSurface::new(Arc::clone(&a.stage)));
                let pixels = surface.render(&s.stage, draw_camera, &actors)?;
                let size = (pixels.width, pixels.height);
                if self.texture.is_none() || self.size != size {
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
                    .update(None, &pixels.rgba, size.0 as usize * 4)
                    .map_err(|e| e.to_string())?;
            }
            canvas
                .copy(self.texture.as_ref().unwrap(), None, viewport)
                .map_err(|e| e.to_string())?;
        }
        self.dirty = false;
        self.frames += 1;
        self.render_ms += start.elapsed().as_secs_f64() * 1000.;
        if self.metrics_since.elapsed() >= Duration::from_secs(2) {
            self.measured_fps = self.frames as f64 / self.metrics_since.elapsed().as_secs_f64();
            self.measured_ms = self.render_ms / self.frames as f64;
            let (entries, bytes, uploads, evictions) = self.renderer.stats();
            log.info(format!("Battle workbench: {:.1} draws/s, mean submission {:.2} ms, tick {}, dropped {}, mode {}, {} textures {:.2} MiB, uploads {}, evictions {}, Explods {}, Helpers {}",self.measured_fps,self.measured_ms,self.tick,self.dropped,if self.cpu {"CPU"} else {&self.backend},entries,bytes as f64/1048576.,uploads,evictions,self.live.as_ref().map_or(0, |live| live.explods().len()),self.live.as_ref().map_or(0,|live|live.helpers().count())));
            self.frames = 0;
            self.render_ms = 0.;
            self.metrics_since = Instant::now();
        }
        if self.collision_debug
            && let Some(live) = &self.live
        {
            // Both native and CPU render paths use the same stage projection.
            // Clip debug rectangles to the authored viewport before drawing.
            for attack in [false, true] {
                canvas.set_draw_color(if attack {
                    Color::RGB(255, 65, 78)
                } else {
                    Color::RGB(74, 255, 136)
                });
                for b in (0..2)
                    .flat_map(|i| live.collision_boxes(i, attack))
                    .chain(live.projectile_collision_boxes(attack))
                {
                    let (l, t) = project_origin(
                        local,
                        a.stage.ground() + s.stage.shake_y,
                        draw_camera,
                        (b.left, b.top),
                    );
                    let (r, bottom) = project_origin(
                        local,
                        a.stage.ground() + s.stage.shake_y,
                        draw_camera,
                        (b.right, b.bottom),
                    );
                    if r < 0. || l > local.0 || bottom < 0. || t > local.1 {
                        continue;
                    }
                    let l = l.clamp(0., local.0);
                    let r = r.clamp(0., local.0);
                    let t = t.clamp(0., local.1);
                    let bottom = bottom.clamp(0., local.1);
                    canvas
                        .draw_rect(FRect::new(
                            x + l * scale,
                            y + t * scale,
                            ((r - l) * scale).max(1.),
                            ((bottom - t) * scale).max(1.),
                        ))
                        .map_err(|e| e.to_string())?;
                }
            }
        }
        if self.debug {
            canvas.set_draw_color(Color::RGB(255, 224, 70));
            for pos in s.positions {
                let (ox, oy) =
                    project_origin(local, a.stage.ground() + s.stage.shake_y, draw_camera, pos);
                if (0. ..=local.0).contains(&ox) && (0. ..=local.1).contains(&oy) {
                    let (px, py) = (x + ox / local.0 * w, y + oy / local.1 * h);
                    canvas
                        .fill_rect(FRect::new(px - 8., py, 16., 1.))
                        .map_err(|e| e.to_string())?;
                    canvas
                        .fill_rect(FRect::new(px, py - 8., 1., 16.))
                        .map_err(|e| e.to_string())?;
                }
            }
        }
        Ok(())
    }
    pub fn draw(&mut self, canvas: &mut WindowCanvas, log: &mut Logger) -> Result<(), String> {
        self.poll(log);
        if let Some(audio) = &mut self.audio {
            audio.poll(log);
        }
        self.advance(log);
        self.stream_artwork(log);
        canvas.set_draw_color(Color::RGB(5, 8, 12));
        canvas.clear();
        if self.error.is_none() {
            if let Err(e) = self.scene(canvas, log) {
                log.info(format!("Battle renderer: {e}"));
                self.error = Some(e);
            }
        }
        canvas.set_draw_color(Color::RGB(17, 23, 32));
        canvas
            .fill_rect(FRect::new(0., 0., 640., 38.))
            .map_err(|e| e.to_string())?;
        canvas
            .fill_rect(FRect::new(0., 446., 640., 34.))
            .map_err(|e| e.to_string())?;
        let phase = if self.error.is_some() {
            "UNAVAILABLE"
        } else if self.paused {
            "PAUSED"
        } else if let Some(live) = &self.live {
            match live.round_phase() {
                custom_engine::round_runtime::RoundPhase::Active => "COMBAT TEST",
                _ => "ROUND START - ENTER TO SKIP",
            }
        } else {
            "LOADING"
        };
        let heading = if self.collision_debug {
            format!("{phase} | RED ATTACK / GREEN HURT")
        } else {
            phase.to_owned()
        };
        label(canvas, 12., 8., &heading, 76)?;
        if let Some(info) = &self.info {
            let p = |i: usize| info.palettes[i].map_or(String::new(), |p| format!(" P{p:02}"));
            label(
                canvas,
                12.,
                23.,
                &format!(
                    "{}{} vs {}{} | {}",
                    info.names[0],
                    p(0),
                    info.names[1],
                    p(1),
                    info.stage
                ),
                76,
            )?;
        }
        if let Some(live) = &self.live {
            let y = 38.;
            canvas.set_draw_color(Color::RGB(17, 23, 32));
            canvas
                .fill_rect(FRect::new(0., y, 640., 29.))
                .map_err(|e| e.to_string())?;
            for (i, a) in live.actors.iter().enumerate() {
                let x = 12. + i as f32 * 320.;
                canvas.set_draw_color(Color::RGB(88, 36, 40));
                canvas
                    .fill_rect(FRect::new(x, y + 2., 296., 7.))
                    .map_err(|e| e.to_string())?;
                canvas.set_draw_color(Color::RGB(52, 190, 139));
                let w = 296. * (a.life as f32 / a.life_max as f32).clamp(0., 1.);
                if w > 0. {
                    let left = if i == 1 { x + 296. - w } else { x };
                    canvas
                        .fill_rect(FRect::new(left, y + 2., w, 7.))
                        .map_err(|e| e.to_string())?;
                }
                label(
                    canvas,
                    x,
                    y + 13.,
                    &format!("P{} HP {}/{}  POWER {}", i + 1, a.life, a.life_max, a.power),
                    36,
                )?;
            }
            if self.debug {
                canvas.set_draw_color(Color::RGB(17, 23, 32));
                canvas
                    .fill_rect(FRect::new(0., 67., 640., 65.))
                    .map_err(|e| e.to_string())?;
                label(
                    canvas,
                    12.,
                    69.,
                    &format!(
                        "{} RS{} T{} | {:.1} FPS | DROP {} | {}",
                        live.round_phase().label(),
                        live.round_phase().state(),
                        live.tick,
                        self.measured_fps,
                        self.dropped,
                        if self.cpu { "CPU" } else { &self.backend }
                    ),
                    76,
                )?;
                for (i, actor) in live.actors.iter().enumerate() {
                    let y = 81. + i as f32 * 24.;
                    label(
                        canvas,
                        12.,
                        y,
                        &format!(
                            "P{} ST{} T{} A{} C{} PH{} Y{:.1} V{:.1},{:.1} H{} B{} P{} {}",
                            i + 1,
                            actor.state,
                            actor.time,
                            actor.anim,
                            u8::from(actor.ctrl),
                            actor.physics.to_ascii_uppercase(),
                            actor.position[1],
                            actor.velocity[0],
                            actor.velocity[1],
                            actor.combat.hits,
                            actor.combat.blocks,
                            actor.combat.pause + actor.combat.incoming.shake,
                            self.artwork_status(i)
                        ),
                        76,
                    )?;
                    let cmd = self.command_states[i]
                        .as_ref()
                        .map(|c| c.recent_names().take(3).collect::<Vec<_>>().join(", "))
                        .unwrap_or_default();
                    label(
                        canvas,
                        12.,
                        y + 12.,
                        &format!(
                            "    {} | BOX {}/{} TOUCH {} DEF {} | LAST {}",
                            self.command_frames[i].held(actor.facing),
                            live.collision_boxes(i, true).count(),
                            live.collision_boxes(i, false).count(),
                            u8::from(live.attack_overlap(i)),
                            match actor.combat.attack {
                                None => "-",
                                Some(h) if h.consumed => "USED",
                                Some(_) => "ARM",
                            },
                            if cmd.is_empty() { "-" } else { &cmd }
                        ),
                        76,
                    )?;
                }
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
        } else if self.assets.is_none() {
            label(
                canvas,
                20.,
                220.,
                "Loading battle assets and state plans...",
                74,
            )?;
        }
        label(canvas, 12., 451., "P1 WASD + ZXCVBG | P2 ARROWS + 1-6", 66)?;
        label(
            canvas,
            12.,
            466.,
            "F1 INFO F2 BOX F3 POWER  SPACE PAUSE N STEP R RESET",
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

fn apply_actor_palette<'a>(
    pose: &mut custom_engine::stage_scene::WorldSprite<'a>,
    actor: &custom_engine::state_runtime::Actor,
    fighter: &'a FighterAsset,
) {
    if let Some(id) = actor.mappings.lookup(pose.bitmap.palette_source)
        && let Some(colors) = fighter.palette.effect_colors(id)
    {
        pose.palette = Some(colors);
    }
    if let Some(mode) = actor.draw_blend {
        pose.frame.stage_blend = Some(mode);
    }
}

// VFacing reflects the source around the SFF axis above. It must not
// also reverse the authored sweep. WorldSprite handles horizontal facing.
fn effect_transform(angle: f64, vfacing: i8, scale: [f64; 2]) -> (bool, f32) {
    let turn = if (scale[0] < 0.) ^ (scale[1] < 0.) {
        -angle as f32
    } else {
        angle as f32
    };
    ((vfacing < 0) ^ (scale[1] < 0.), turn)
}

// Only bridge pending artwork, not a missing sprite or a scripted blank.
// Look backwards on this instance's timeline, never into an earlier spawn.
pub(crate) fn effect_sample(
    animation: &custom_engine::scene::Animation,
    now: u64,
    ready: impl Fn(Id) -> Option<bool>,
) -> u64 {
    for tick in (now.saturating_sub(6)..=now).rev() {
        let frame = animation.frame_at(tick);
        let Some(id) = frame.sprite.filter(|_| frame.duration != 0) else {
            break;
        };
        match ready(Id(id.0, id.1)) {
            Some(true) => return tick,
            Some(false) => continue,
            None => break,
        }
    }
    now
}

// Draw back to front. This key is shared by the CPU and native render plans.
fn sprite_order(priority: i32, ontop: bool, submitted: usize) -> (bool, i32, usize) {
    if ontop {
        (true, 0, submitted)
    } else {
        (false, priority, usize::MAX - submitted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inverted_flame_sweeps_above_and_forward_from_axis() {
        let (flip, turn) = effect_transform(90., -1, [1., 1.]);
        assert!(flip);
        // Source point right of and above the axis, after vertical flip.
        let (x, y) =
            custom_engine::stage_scene::rotate_point(40., 60., [0., 0., -turn.to_radians()]);
        assert!((x - 60.).abs() < 0.001 && (y + 40.).abs() < 0.001);
        assert_eq!(effect_transform(120., 1, [1., 1.]), (false, 120.));
    }
    #[test]
    fn effect_sample_bridges_only_pending_contiguous_frames() {
        let a = custom_engine::scene::animation(
            &Def::parse("[Begin Action 1]\n2,0,0,0,1\n2,1,0,0,1\n-1,-1,0,0,1\n2,2,0,0,1"),
            1,
        )
        .unwrap();
        let pending = |id: Id| Some(id.1 == 0);
        assert_eq!(effect_sample(&a, 1, pending), 0);
        assert_eq!(effect_sample(&a, 1, |_| Some(true)), 1);
        assert_eq!(effect_sample(&a, 1, |id| (id.1 == 0).then_some(true)), 1);
        assert_eq!(effect_sample(&a, 2, pending), 2);
        assert_eq!(effect_sample(&a, 3, pending), 3);
    }
    #[test]
    fn equal_priority_kick_effect_draws_before_fighter_and_high_priority_after() {
        // Akuma's state 240 uses body=1, action 231=1 and action 232=10.
        let mut submitted = [
            (1, false, 0, "fighter"),
            (10, false, 1, "front effect"),
            (1, false, 2, "rear effect"),
            (-100, true, 3, "ontop"),
        ];
        submitted.sort_by_key(|&(priority, ontop, index, _)| sprite_order(priority, ontop, index));
        assert_eq!(
            submitted.map(|(_, _, _, label)| label),
            ["rear effect", "fighter", "front effect", "ontop"]
        );
    }

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let root = std::env::temp_dir().join(format!(
                "ce-battle-{}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir(&root).unwrap();
            std::fs::create_dir_all(root.join("chars")).unwrap();
            std::fs::create_dir_all(root.join("stages")).unwrap();
            std::fs::create_dir_all(root.join("data")).unwrap();
            std::fs::write(
                root.join("data/system.def"),
                "[Files]\nfight=round-fixture.def",
            )
            .unwrap();
            std::fs::write(
                root.join("data/round-fixture.def"),
                "[Round]\nstart.waittime=2\nintro.time=3\nctrl.time=2",
            )
            .unwrap();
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
                "[Begin Action 0]\nClsn2Default: 1\nClsn2[0]=-3,-15,3,0\n0,0,0,0,1\n0,0,0,1,1\n[Begin Action 200]\nClsn1: 1\nClsn1[0]=0,-10,180,0\n0,0,7,0,3",
            )
            .unwrap();
            let mut act = vec![0; 768];
            act[762..765].copy_from_slice(&[200, 20, 30]);
            std::fs::write(root.join("chars/alt.act"), act).unwrap();
            std::fs::write(root.join("chars/test.def"),"[Info]\nname=Original\n[Files]\nsprite=test.sff\nanim=test.air\npal2=alt.act\nst=test.cns\ncmd=test.cmd\n[CustomEngine Preview]\naction=-1").unwrap();
            std::fs::write(
                root.join("chars/test.cns"),
                "[Statedef 0]\nanim=0\nctrl=1\n[State 0, fixture]\ntype=Null\ntrigger1=1\n[Statedef 200]\ntype=S\nmovetype=A\nphysics=N\nanim=200\nctrl=0\n[State 200, strike]\ntype=HitDef\ntrigger1=time=0\nattr=S,NA\ndamage=100\npausetime=2,2\nground.hittime=3\n[Statedef 5000]\ntype=S\nmovetype=H\nphysics=N\nanim=0\nctrl=0",
            )
            .unwrap();
            std::fs::write(
                root.join("chars/test.cmd"),
                "[Command]\nname=\"tap\"\ncommand=a\nbuffer.time=3\n[Statedef -1]\n[State -1, tap]\ntype=ChangeState\ntriggerall=ctrl\ntrigger1=command = \"tap\"\nvalue=200",
            )
            .unwrap();
            std::fs::write(root.join("stages/test.def"),"[StageInfo]\nlocalcoord=320,240\nzoffset=200\n[BGDef]\nspr=test.sff\n[BG tile]\nspriteno=0,0\ntile=1,1\nscalestart=16,16").unwrap();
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
    fn common_fightfx_resolves_motif_files_and_shared_pixels() {
        let fixture = Fixture::new();
        let root = &fixture.0;
        let fight = root.join("data/round-fixture.def");
        std::fs::write(
            &fight,
            "[Files]\nfightfx.sff=fx.sff\nfightfx.air=fx.air\n[FightFx]\nscale=2",
        )
        .unwrap();
        std::fs::copy(root.join("chars/test.sff"), root.join("data/fx.sff")).unwrap();
        std::fs::write(root.join("data/fx.air"), "[Begin Action 2]\n0,0,0,0,3\n[Begin Action 40]\n0,0,0,0,4\n[Begin Action 99]\n0,5,0,0,2").unwrap();
        let fx = load_fightfx(
            root,
            &fight,
            Some(&root.join("data/system.def")),
            &[None, None],
            &ArchiveCache::default(),
            &|| false,
        )
        .unwrap();
        assert_eq!(fx.actions.keys().copied().collect::<Vec<_>>(), [2, 40]);
        assert_eq!(fx.scale, 2.);
        assert!(fx.bytes > 0 && fx.bytes < 2048);
    }

    #[test]
    #[ignore = "requires authorized Infernox and Akuma HY files under CE_COMPAT_ROOT"]
    fn local_intro_and_special_effect_warmup() {
        use std::collections::BTreeSet;
        let base = PathBuf::from(std::env::var_os("CE_COMPAT_ROOT").unwrap());
        let archives = ArchiveCache::default();
        for (folder, relative, effects) in [
            (
                "infernox-cd-diagnostic",
                "chars/Infernox-CKOFM/Infernox-CKOFM.def",
                &[8012, 8020, 8021, 8022][..],
            ),
            (
                "akuma-diagnostic",
                "chars/AkumaHY/AkumaHY.def",
                &[1301, 1302, 1502, 1503][..],
            ),
        ] {
            let root = base.join(folder);
            let path = root.join(relative);
            let manifest = Def::load(&path).unwrap();
            let air = resolve(
                &root,
                path.parent().unwrap(),
                manifest.get("files", "anim").unwrap(),
            )
            .unwrap();
            let scripts = CharacterScripts::load(&root, &path, &|| false).unwrap();
            let commands = Arc::new(CommandBank::compile(&scripts, &|| false).unwrap());
            let expressions = Arc::new(CompiledTriggers::compile(&scripts, &|| false).unwrap());
            let program = Arc::new(
                RuntimeProgram::build(
                    &scripts,
                    expressions,
                    custom_engine::scene::animations(&Def::load(&air).unwrap()),
                    &|| false,
                )
                .unwrap(),
            );
            let fighter = load_fighter(&root, &path, &archives, &|| false).unwrap();
            let prepared = preview_data::prepare(&root, &path, Kind::Large).1.unwrap();
            let warm = load_action_visuals(
                &fighter,
                &program,
                Some(&program),
                &prepared.archive,
                &archives,
                &|| false,
            )
            .unwrap();
            for &action in effects {
                let animation = program.action(action).unwrap();
                let ids: BTreeSet<_> = animation
                    .frames
                    .iter()
                    .filter(|f| f.duration != 0)
                    .filter_map(|f| f.sprite.map(|s| Id(s.0, s.1)))
                    .collect();
                let count = ids
                    .iter()
                    .filter(|&&id| fighter.has_action_sprite(&warm, id))
                    .count();
                let first = animation
                    .frames
                    .iter()
                    .filter(|f| f.duration != 0)
                    .find_map(|f| f.sprite)
                    .unwrap();
                eprintln!(
                    "{folder}: effect {action}, {count}/{} distinct sprites warmed; first={}",
                    ids.len(),
                    fighter.has_action_sprite(&warm, Id(first.0, first.1))
                );
                assert!(
                    fighter.has_action_sprite(&warm, Id(first.0, first.1)),
                    "{folder}: missing first frame for action {action}"
                );
            }
            if folder.starts_with("infernox") {
                let mut live = LiveMatch::new_round(
                    [program.clone(), program.clone()],
                    [(-90., 0.), (90., 0.)],
                    [1, -1],
                    [1., 1.],
                    [0, 0],
                    [1, 1],
                    custom_engine::round_runtime::RoundTiming::default(),
                );
                live.set_stage_bounds((-300., 300.));
                let mut cmds = [
                    CommandState::new(commands.clone()),
                    CommandState::new(commands),
                ];
                let mut actions = BTreeSet::new();
                let mut states = BTreeSet::new();
                let mut rotated_particles = 0;
                for _ in 0..600 {
                    for i in 0..2 {
                        cmds[i].advance(
                            custom_engine::command::InputFrame::default(),
                            live.actors[i].facing,
                        );
                    }
                    live.advance([Some(&cmds[0]), Some(&cmds[1])]);
                    states.insert(live.actors[0].state);
                    rotated_particles += live
                        .helpers()
                        .filter(|h| {
                            matches!(h.actor.state, 8553 | 8558) && h.actor.draw_angle.abs() > 0.001
                        })
                        .count();
                    actions.extend(live.explods().iter().map(|e| e.action));
                }
                eprintln!(
                    "Infernox intro states {states:?}, effect actions {actions:?}, diagnostics {:?}",
                    live.diagnostics
                );
                assert!(states.contains(&191));
                assert!(rotated_particles > 0, "intro particle angles must evaluate");
                assert!(
                    live.diagnostics
                        .iter()
                        .all(|s| !s.contains("Unavailable live query: pi"))
                );
                assert!(
                    actions.contains(&8020) || actions.contains(&8021) || actions.contains(&8022)
                );
            }
        }
    }

    #[test]
    #[ignore = "requires authorized Infernox and Akuma HY files under CE_COMPAT_ROOT"]
    fn mixed_grab_reaction_artwork_ready_before_streaming() {
        use custom_engine::command::button_bit;
        let base = PathBuf::from(std::env::var_os("CE_COMPAT_ROOT").unwrap());
        let archives = ArchiveCache::default();
        let prepare = |folder: &str, relative: &str| {
            let root = base.join(folder);
            let path = root.join(relative);
            let manifest = Def::load(&path).unwrap();
            let air = resolve(
                &root,
                path.parent().unwrap(),
                manifest.get("files", "anim").unwrap(),
            )
            .unwrap();
            let scripts = CharacterScripts::load(&root, &path, &|| false).unwrap();
            let commands = Arc::new(CommandBank::compile(&scripts, &|| false).unwrap());
            let expressions = Arc::new(CompiledTriggers::compile(&scripts, &|| false).unwrap());
            let program = Arc::new(
                RuntimeProgram::build(
                    &scripts,
                    expressions,
                    custom_engine::scene::animations(&Def::load(&air).unwrap()),
                    &|| false,
                )
                .unwrap(),
            );
            (program, commands)
        };
        let infernox = prepare(
            "infernox-cd-diagnostic",
            "chars/Infernox-CKOFM/Infernox-CKOFM.def",
        );
        let akuma = prepare("akuma-diagnostic", "chars/AkumaHY/AkumaHY.def");
        let akuma_root = base.join("akuma-diagnostic");
        let akuma_def = akuma_root.join("chars/AkumaHY/AkumaHY.def");
        let fighter = load_fighter(&akuma_root, &akuma_def, &archives, &|| false).unwrap();
        let prepared = preview_data::prepare(&akuma_root, &akuma_def, Kind::Large)
            .1
            .unwrap();
        assert!(infernox.0.foreign_action_ids().contains(&8518));
        let warm = load_action_visuals(
            &fighter,
            &akuma.0,
            Some(&infernox.0),
            &prepared.archive,
            &archives,
            &|| false,
        )
        .unwrap();
        let prior = load_action_visuals(
            &fighter,
            &akuma.0,
            None,
            &prepared.archive,
            &archives,
            &|| false,
        )
        .unwrap();
        for frame in &infernox.0.action(8518).unwrap().frames {
            let sprite = frame.sprite.unwrap();
            let id = Id(sprite.0, sprite.1);
            eprintln!(
                "reaction {id:?}: old={}, new={}",
                fighter.has_action_sprite(&prior, id),
                fighter.has_action_sprite(&warm, id)
            );
            assert!(fighter.has_action_sprite(&warm, id));
        }
        for attacker in 0..2 {
            let j = 1 - attacker;
            let slots = if attacker == 0 {
                [&infernox, &akuma]
            } else {
                [&akuma, &infernox]
            };
            let mut m = LiveMatch::new(
                slots.map(|s| s.0.clone()),
                [(-17., 0.), (17., 0.)],
                [1, -1],
                [1., 1.],
                [0, 0],
            );
            m.set_stage_bounds((-300., 300.));
            m.set_combat(true);
            let mut c = slots.map(|s| CommandState::new(s.1.clone()));
            let mut rotated = 0;
            for tick in 0..180 {
                for (i, cmd) in c.iter_mut().enumerate() {
                    let keys = if i == attacker && tick == 15 {
                        InputFrame {
                            x: m.actors[i].facing,
                            buttons: button_bit('y'),
                            ..Default::default()
                        }
                    } else {
                        InputFrame::default()
                    };
                    cmd.advance(keys, m.actors[i].facing);
                }
                m.advance([Some(&c[0]), Some(&c[1])]);
                let a = &m.actors[j];
                if a.state == 811 {
                    assert_eq!(a.anim, 8518);
                    assert_eq!(a.anim_owner, attacker);
                    assert_eq!(a.draw_angle, 90.);
                    let p = fighter
                        .scripted_pose(
                            &warm,
                            None,
                            &infernox.0,
                            a,
                            320.,
                            (a.position[0] as f32, a.position[1] as f32),
                            a.facing,
                            Some(1),
                        )
                        .expect("cold or invalid grab sprite");
                    assert_eq!(p.angle, 90.);
                    let id = p.frame.sprite.unwrap();
                    assert_eq!(id.0, 5011);
                    rotated += 1;
                }
            }
            eprintln!(
                "Infernox P{}: {rotated} correctly rotated grab ticks",
                attacker + 1
            );
            assert!(rotated > 5);
        }
    }

    #[test]
    #[ignore = "requires local authorized Infernox files"]
    fn infernox_near_and_far_x_artwork() {
        let root = PathBuf::from(std::env::var_os("CE_COMPAT_ROOT").unwrap());
        let path = root.join("chars/Infernox-CKOFM/Infernox-CKOFM.def");
        let archives = ArchiveCache::default();
        let fighter = load_fighter(&root, &path, &archives, &|| false).unwrap();
        let prepared = preview_data::prepare(&root, &path, Kind::Large).1.unwrap();
        let scripts = CharacterScripts::load(&root, &path, &|| false).unwrap();
        let commands = Arc::new(CommandBank::compile(&scripts, &|| false).unwrap());
        let expressions = Arc::new(CompiledTriggers::compile(&scripts, &|| false).unwrap());
        let program = Arc::new(
            RuntimeProgram::build(
                &scripts,
                expressions,
                custom_engine::scene::animations(
                    &Def::load(prepared.air.as_ref().unwrap()).unwrap(),
                ),
                &|| false,
            )
            .unwrap(),
        );
        let (mut sprites, _) = prepared.open(Some(&archives)).unwrap();
        let visuals = ActionVisuals::load(
            &fighter.stance,
            &program,
            |id| {
                let idx = sprites.find(id).ok_or("sprite missing")?;
                let recolor =
                    sprites.uses_character_palette(idx) && !fighter.palette.info.slots.is_empty();
                sprite_bitmap(&mut sprites, idx).map(|b| (b, recolor))
            },
            &|| false,
        );
        println!(
            "prepared {} actions, {:.2} MiB; 200={}, 201={}",
            visuals.count(),
            visuals.bytes() as f64 / 1048576.,
            visuals.has(200),
            visuals.has(201)
        );
        let cold = ActionVisuals::load(
            &fighter.stance,
            &program,
            |_| Err("preload deliberately omitted".into()),
            &|| false,
        );
        let mut stream = SpriteStream::start(
            prepared.archive.clone(),
            Arc::new(ArchiveCache::default()),
            !fighter.palette.info.slots.is_empty(),
        );
        let action = program.action(201).unwrap();
        let (frame_tick, sprite) = (0..13)
            .find_map(|t| {
                let sprite = action.frame_at(t).sprite?;
                let id = Id(sprite.0, sprite.1);
                (!fighter.has_action_sprite(&cold, id)).then_some((t, id))
            })
            .expect("expected some cold X art");
        assert!(
            fighter
                .action_pose(&cold, &program, 201, frame_tick, 320., (0., 0.), 1, Some(1))
                .is_none()
        );
        stream.request(&[sprite]);
        let deadline = Instant::now() + Duration::from_secs(3);
        while !stream.visuals.has(sprite) {
            stream.poll(|message| panic!("{message}"));
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(1));
        }
        let streamed = fighter
            .action_pose_streamed(
                &cold,
                Some(&stream.visuals),
                &program,
                201,
                frame_tick,
                320.,
                (0., 0.),
                1,
                Some(1),
            )
            .unwrap();
        let warm = fighter
            .action_pose(
                &visuals,
                &program,
                201,
                frame_tick,
                320.,
                (0., 0.),
                1,
                Some(1),
            )
            .unwrap();
        assert_eq!(
            streamed.bitmap.native_rgba(true, streamed.palette),
            warm.bitmap.native_rgba(true, warm.palette)
        );
        for (distance, action) in [(30., 200), (140., 201)] {
            let mut m = LiveMatch::new_with_palettes(
                [program.clone(), program.clone()],
                [(-distance / 2., 0.), (distance / 2., 0.)],
                [1, -1],
                [1., 1.],
                [fighter.stance.action; 2],
                [1, 1],
            );
            let mut c = CommandState::new(commands.clone());
            c.advance(
                InputFrame {
                    buttons: custom_engine::command::button_bit('x'),
                    ..Default::default()
                },
                1,
            );
            m.advance([Some(&c), None]);
            println!(
                "distance {distance}: state {}, anim {}, cached {}",
                m.actors[0].state,
                m.actors[0].anim,
                visuals.has(action)
            );
            assert_eq!((m.actors[0].state, m.actors[0].anim), (200, action));
            assert!(visuals.has(action));
            for _ in 0..13 {
                let a = &m.actors[0];
                if a.state == 200 {
                    assert!(
                        fighter
                            .action_pose(
                                &visuals,
                                &program,
                                a.anim,
                                a.render_elapsed(),
                                320.,
                                m.stage_position(0),
                                a.facing,
                                Some(1)
                            )
                            .is_some()
                    );
                }
                c.advance(InputFrame::default(), 1);
                m.advance([Some(&c), None]);
            }
            assert_eq!((m.actors[0].state, m.actors[0].anim), (0, 0));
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
        assert_eq!(
            assets.round_timing,
            RoundTiming {
                start_wait: 2,
                intro_wait: 3,
                control_wait: 2
            }
        );
        assert!(assets.round_source.ends_with("round-fixture.def"));
        assert!(Arc::ptr_eq(
            assets.scripts[0].as_ref().unwrap(),
            assets.scripts[1].as_ref().unwrap()
        ));
        assert_eq!(assets.scripts[0].as_ref().unwrap().stats.states, 4);
        assert!(Arc::ptr_eq(
            assets.expressions[0].as_ref().unwrap(),
            assets.expressions[1].as_ref().unwrap()
        ));
        assert_eq!(assets.expressions[0].as_ref().unwrap().stats.compiled, 4);
        assert!(Arc::ptr_eq(
            assets.commands[0].as_ref().unwrap(),
            assets.commands[1].as_ref().unwrap()
        ));
        assert_eq!(assets.commands[0].as_ref().unwrap().stats.ready, 1);
        assert!(Arc::ptr_eq(
            assets.runtime[0].as_ref().unwrap(),
            assets.runtime[1].as_ref().unwrap()
        ));
        assert!(assets.action_visuals[0].as_ref().unwrap().has(200));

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
            false,
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while b.assets.is_none() || b.tick < 2 {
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
        assert!(
            !b.cpu,
            "native renderer unexpectedly fell back: {:?}",
            b.error
        );
        assert!(b.error.is_none());
        assert!(b.renderer.stats().0 >= 3);
        let uploads = b.renderer.stats().2;
        b.draw(&mut canvas, &mut log).unwrap();
        assert_eq!(b.renderer.stats().2, uploads);
        // Entering the battle already starts the real combat runtime.
        assert!(b.live.as_ref().unwrap().combat_enabled());
        assert!(b.live.as_ref().unwrap().round_mode());
        assert!(!b.debug && !b.collision_debug);
        assert!(!b.state.as_ref().unwrap().manual_camera);
        b.key(Keycode::Space);
        for _ in 0..20 {
            b.draw(&mut canvas, &mut log).unwrap();
            thread::sleep(Duration::from_millis(5));
        }
        let paused = b.tick;
        b.draw(&mut canvas, &mut log).unwrap();
        assert_eq!(b.tick, paused);
        // R restarts authored round timing; the test steps through it without
        // switching modes. The stage camera always follows live axes.
        b.key(Keycode::R);
        b.draw(&mut canvas, &mut log).unwrap();
        assert_eq!(b.tick, 0);
        assert_eq!(b.live.as_ref().unwrap().round_phase().state(), 0);
        for _ in 0..8 {
            b.key(Keycode::N);
            b.draw(&mut canvas, &mut log).unwrap();
        }
        assert_eq!(
            b.live.as_ref().unwrap().round_phase(),
            custom_engine::round_runtime::RoundPhase::Active
        );
        b.input([InputFrame::default(); 2], true);
        b.key(Keycode::N);
        b.draw(&mut canvas, &mut log).unwrap(); // neutral rebase
        let before = b.tick;
        b.input(
            [
                InputFrame {
                    buttons: custom_engine::command::button_bit('a'),
                    ..Default::default()
                },
                InputFrame::default(),
            ],
            true,
        );
        b.key(Keycode::N);
        b.draw(&mut canvas, &mut log).unwrap();
        assert_eq!(b.tick, before + 1);
        assert!(b.command_states[0].as_ref().unwrap().active("tap"));
        let live = b.live.as_ref().unwrap();
        assert_eq!(live.actors[0].state, 200);
        assert_eq!(live.actors[1].state, 5000);
        assert_eq!(live.actors[1].life, 900);
        assert_eq!(live.stats[0].hits, 1);
        // All debugging is view-only: no reload, health or mode change.
        b.key(Keycode::F1);
        b.key(Keycode::F2);
        b.draw(&mut canvas, &mut log).unwrap();
        assert!(b.debug && b.collision_debug);
        assert_eq!(b.tick, before + 1);
        assert_eq!(b.live.as_ref().unwrap().actors[1].life, 900);
        b.key(Keycode::F1);
        b.key(Keycode::F2);
        b.key(Keycode::F9); // removed legacy shortcut must not disable combat
        b.draw(&mut canvas, &mut log).unwrap();
        assert!(!b.debug && !b.collision_debug);
        assert!(b.live.as_ref().unwrap().combat_enabled());
        assert_eq!(b.live.as_ref().unwrap().actors[1].life, 900);
        b.key(Keycode::R);
        b.draw(&mut canvas, &mut log).unwrap();
        assert_eq!(b.live.as_ref().unwrap().round_phase().state(), 0);
        assert_eq!(b.live.as_ref().unwrap().actors[1].life, 1000);
        assert!(!b.command_states[0].as_ref().unwrap().active("tap"));
        b.key(Keycode::Return);
        b.draw(&mut canvas, &mut log).unwrap();
        assert_eq!(
            b.live.as_ref().unwrap().round_phase(),
            custom_engine::round_runtime::RoundPhase::Active
        );
        assert!(b.live.as_ref().unwrap().combat_enabled());
        b.input([InputFrame::default(); 2], false);
        b.key(Keycode::N);
        b.draw(&mut canvas, &mut log).unwrap();
        assert_eq!(b.live.as_ref().unwrap().stats[0].errors, 0);
        assert_eq!(b.live.as_ref().unwrap().actors[0].state, 0);
        assert!(canvas.present());
        drop(b); // cancel worker and release SDL texture before creator
        // Force a bounded geometry failure using a deliberately tiny tile.
        // The same fixture must still draw through the reference path.
        std::fs::write(f.0.join("stages/test.def"),"[StageInfo]\nlocalcoord=320,240\nzoffset=200\n[BGDef]\nspr=test.sff\n[BG tile]\nspriteno=0,0\ntile=1,1").unwrap();
        let mut fallback = Workbench::start(
            &f.0,
            &catalog,
            &menu,
            &creator,
            Arc::new(ArchiveCache::default()),
            None,
            false,
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while fallback.texture.is_none() {
            assert!(
                Instant::now() < deadline,
                "fallback timed out {:?}",
                fallback.error
            );
            fallback.draw(&mut canvas, &mut log).unwrap();
            assert!(canvas.present());
            thread::sleep(Duration::from_millis(5));
        }
        assert!(fallback.cpu && fallback.error.is_none());
        assert_eq!(fallback.renderer.stats().1, 0);
        drop(fallback);
        let cancelled = Workbench::start(
            &f.0,
            &catalog,
            &menu,
            &creator,
            Arc::new(ArchiveCache::default()),
            None,
            false,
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
                motif: None,
            },
            &ArchiveCache::default(),
            None,
            &|| false,
        )
        .unwrap();
        let mut state = BattleState::new(&assets.stage, assets.layout);
        let mut surface = BattleSurface::new(assets.stage.as_ref());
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
        let cpu_elapsed = start.elapsed();
        let mut state = BattleState::new(&assets.stage, assets.layout);
        let start_native = Instant::now();
        let mut most_quads = 0;
        let mut most_layers = 0;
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
            let draws = assets
                .stage
                .native_draws(&state.stage, state.camera, &actors)
                .expect("native stage plan");
            most_layers = most_layers.max(draws.len());
            most_quads = most_quads.max(draws.iter().map(|d| d.quads.len()).sum::<usize>());
            state.advance(&assets.stage, assets.layout, VisualInput::default(), 1);
        }
        println!(
            "Native command preparation: 120 frames, {:.3} mean ms, max {most_layers} draw groups, {most_quads} quads",
            start_native.elapsed().as_secs_f64() * 1000. / 120.
        );
        println!(
            "{} / {} on {}: {count} frames in {:.2} ms, {:.2} mean ms, {} stage warnings",
            assets.fighters[0].name,
            assets.fighters[1].name,
            assets.stage_name,
            cpu_elapsed.as_secs_f64() * 1000.,
            cpu_elapsed.as_secs_f64() * 1000. / count as f64,
            assets.stage.warnings().len()
        );
    }
}
