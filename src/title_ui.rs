//! Original game frontend. Imported layers are rendered behind our own interface.
use crate::content_ui;
use custom_engine::{
    battle::VisualInput,
    catalog::{Catalog, Def, resolve},
    command::{BUTTONS, InputFrame, button_bit},
    core::{FixedClock, LOGICAL_HEIGHT, LOGICAL_WIDTH, logical_point},
    diagnostics::Logger,
    menu::{COLUMNS, Menu, Outcome, ROSTER_ROWS, STAGE_ROWS, Screen},
    scene::{Blend, Frame, LayerSource, Scene, SpriteId, tile_axis},
    sff::{Archive, Preview, expand_indexed},
    snd::{OUTPUT_RATE, SoundBank},
};
use sdl3::{
    event::{Event, WindowEvent},
    gamepad::{Axis, Button, Gamepad},
    keyboard::{Keycode, Scancode},
    mouse::MouseButton,
    pixels::{Color, PixelFormat},
    render::{
        BlendMode, FPoint, FRect, ScaleMode, Texture, TextureCreator, WindowCanvas, create_renderer,
    },
    sys::{
        audio::{
            SDL_AUDIO_S16LE, SDL_AudioDeviceID, SDL_AudioSpec, SDL_AudioStream,
            SDL_ClearAudioStream, SDL_DestroyAudioStream, SDL_FlushAudioStream,
            SDL_OpenAudioDeviceStream, SDL_PutAudioStreamData, SDL_ResumeAudioStreamDevice,
        },
        render::SDL_LOGICAL_PRESENTATION_LETTERBOX,
    },
    video::{FullscreenType, WindowContext},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    ptr, thread,
    time::{Duration, Instant},
};

const GPU_BUDGET: usize = 32 * 1024 * 1024;
const TEXTURE_LIMIT: usize = 96;
const FRAME_INTERVAL: Duration = Duration::from_nanos(16_666_667);
const ROSTER_X: i32 = 20;
const ROSTER_Y: i32 = 108;
const CELL_W: i32 = 50;
const CELL_H: i32 = 28;
const STAGE_Y: i32 = 104;
const STAGE_H: i32 = 27;
const HOME_Y: i32 = 152;
const HOME_H: i32 = 48;

fn ink() -> Color {
    Color::RGB(245, 247, 249)
}
fn muted() -> Color {
    Color::RGB(166, 186, 199)
}
fn accent() -> Color {
    Color::RGB(94, 230, 201)
}
fn alert() -> Color {
    Color::RGB(255, 174, 112)
}
fn panel() -> Color {
    Color::RGB(17, 23, 32)
}

struct Cached<'a> {
    texture: Texture<'a>,
    w: u32,
    h: u32,
    bytes: usize,
    used: u64,
}

struct Cache<'a> {
    creator: &'a TextureCreator<WindowContext>,
    entries: BTreeMap<usize, Cached<'a>>,
    failed: BTreeSet<usize>,
    bytes: usize,
    serial: u64,
}

impl<'a> Cache<'a> {
    fn new(creator: &'a TextureCreator<WindowContext>) -> Self {
        Self {
            creator,
            entries: BTreeMap::new(),
            failed: BTreeSet::new(),
            bytes: 0,
            serial: 0,
        }
    }

    fn decode(&self, archive: &Archive, index: usize) -> Result<Cached<'a>, String> {
        let (w, h) = archive.dimensions(index)?;
        let (pixels, palette) = match archive.preview(index)? {
            Preview::Indexed { pixels, palette } => (pixels, palette),
            Preview::Png { bytes, palette } => (content_ui::png_indices(bytes, w, h)?, palette),
        };
        let rgba = expand_indexed(&pixels, &palette)?;
        let creator: &'a TextureCreator<WindowContext> = self.creator;
        let mut texture = creator
            .create_texture_static(PixelFormat::RGBA32, w, h)
            .map_err(|e| e.to_string())?;
        texture
            .update(None, &rgba, w as usize * 4)
            .map_err(|e| e.to_string())?;
        texture.set_scale_mode(ScaleMode::Nearest);
        texture.set_blend_mode(BlendMode::Blend);
        Ok(Cached {
            texture,
            w,
            h,
            bytes: rgba.len(),
            used: self.serial,
        })
    }

    fn get(
        &mut self,
        archive: &Archive,
        index: usize,
        log: &mut Logger,
    ) -> Option<&mut Cached<'a>> {
        self.serial = self.serial.saturating_add(1);
        if self.failed.contains(&index) {
            return None;
        }
        if !self.entries.contains_key(&index) {
            // Reserve the GPU budget before uploading the new texture.
            let size = archive
                .dimensions(index)
                .map(|(w, h)| w as usize * h as usize * 4);
            let size = match size {
                Ok(n) if n <= GPU_BUDGET => n,
                Ok(_) => {
                    self.failed.insert(index);
                    return None;
                }
                Err(e) => {
                    self.failed.insert(index);
                    log.info(format!("Title sprite {index}: {e}"));
                    return None;
                }
            };
            while self.bytes + size > GPU_BUDGET || self.entries.len() >= TEXTURE_LIMIT {
                let Some(old) = self
                    .entries
                    .iter()
                    .min_by_key(|(_, e)| e.used)
                    .map(|(&i, _)| i)
                else {
                    break;
                };
                if let Some(evicted) = self.entries.remove(&old) {
                    self.bytes -= evicted.bytes;
                }
            }
            match self.decode(archive, index) {
                Ok(entry) => {
                    self.bytes += entry.bytes;
                    log.info(format!(
                        "Title sprite {index} uploaded: {}x{}",
                        entry.w, entry.h
                    ));
                    self.entries.insert(index, entry);
                }
                Err(e) => {
                    self.failed.insert(index);
                    log.info(format!("Title sprite {index} unavailable: {e}"));
                    return None;
                }
            }
        }
        let entry = self.entries.get_mut(&index)?;
        entry.used = self.serial;
        Some(entry)
    }
}

/// The stream owns its playback device; SDL copies cue bytes during PutAudioStreamData.
struct Cues {
    stream: *mut SDL_AudioStream,
    samples: BTreeMap<(u16, u16), Vec<u8>>,
}

impl Drop for Cues {
    fn drop(&mut self) {
        // SAFETY: uniquely owned non-null stream opened by SDL; no callback is installed.
        unsafe {
            SDL_DestroyAudioStream(self.stream);
        }
    }
}

impl Cues {
    fn open(
        root: &Path,
        catalog: &Catalog,
        scene: &Scene,
        log: &mut Logger,
    ) -> Result<Self, String> {
        let reference = scene
            .sound_reference
            .as_deref()
            .ok_or("No configured menu sound bank")?;
        let base = catalog.motif.parent().ok_or("Motif parent missing")?;
        let path = resolve(root, base, reference)?;
        let bank = SoundBank::load(&path)?;
        let mut samples = BTreeMap::new();
        for id in [scene.cue_move, scene.cue_confirm, scene.cue_cancel]
            .into_iter()
            .flatten()
        {
            if samples.contains_key(&(id.0, id.1)) {
                continue;
            }
            match bank.cue(id) {
                Ok(bytes) => {
                    samples.insert((id.0, id.1), bytes);
                }
                Err(e) => log.info(format!("Sound {},{} skipped: {e}", id.0, id.1)),
            }
        }
        if samples.is_empty() {
            return Err("No decodable configured menu cues".into());
        }
        let spec = SDL_AudioSpec {
            format: SDL_AUDIO_S16LE,
            channels: 2,
            freq: OUTPUT_RATE as i32,
        };
        // SAFETY: valid source spec, no callback, playback stream is owned by Cues.
        let stream = unsafe {
            SDL_OpenAudioDeviceStream(
                SDL_AudioDeviceID::DEFAULT_PLAYBACK,
                &spec,
                None,
                ptr::null_mut(),
            )
        };
        if stream.is_null() {
            return Err(sdl3::get_error().to_string());
        }
        let player = Self { stream, samples };
        // SAFETY: stream is live; resumes the associated playback device.
        if !unsafe { SDL_ResumeAudioStreamDevice(player.stream) } {
            return Err(sdl3::get_error().to_string());
        }
        log.info(format!(
            "Menu sound ready: {} decoded cues from {} records",
            player.samples.len(),
            bank.count()
        ));
        Ok(player)
    }

    fn clear(&self) {
        // SAFETY: live stream; dropping pending samples does not invalidate the stream.
        unsafe {
            SDL_ClearAudioStream(self.stream);
        }
    }

    fn play(&self, id: Option<SpriteId>) {
        let Some(id) = id else {
            return;
        };
        let Some(bytes) = self.samples.get(&(id.0, id.1)) else {
            return;
        };
        self.clear();
        // SAFETY: bounded, initialized samples; SDL copies them before returning.
        unsafe {
            if SDL_PutAudioStreamData(self.stream, bytes.as_ptr().cast(), bytes.len() as i32) {
                SDL_FlushAudioStream(self.stream);
            }
        }
    }
}

enum Launch {
    Exit,
    Studio,
}

pub fn run(
    root: &Path,
    catalog: &Catalog,
    software: bool,
    smoke_frames: Option<u32>,
    log: &mut Logger,
) -> Result<(), String> {
    loop {
        match title(root, catalog, software, smoke_frames, log)? {
            Launch::Exit => return Ok(()),
            Launch::Studio => content_ui::run(catalog, software, None, log)?,
        }
    }
}

fn title(
    root: &Path,
    catalog: &Catalog,
    software: bool,
    smoke_frames: Option<u32>,
    log: &mut Logger,
) -> Result<Launch, String> {
    let scene = Scene::title(&Def::load(&catalog.motif)?);
    for warning in &scene.warnings {
        log.info(warning);
    }
    log.info(format!(
        "Title scene: {} layers, {} actions",
        scene.layers.len(),
        scene.actions.len()
    ));
    let archive = catalog
        .sprite_archive
        .as_deref()
        .and_then(|path| match Archive::load(path) {
            Ok(a) => Some(a),
            Err(e) => {
                log.info(format!("Title artwork unavailable: {e}"));
                None
            }
        });
    let mut sprite_index = BTreeMap::new();
    if let Some(a) = &archive {
        for (i, s) in a.sprites.iter().enumerate() {
            sprite_index.entry((s.group, s.number)).or_insert(i);
        }
    }
    let sdl = sdl3::init().map_err(|e| e.to_string())?;
    let video = sdl.video().map_err(|e| e.to_string())?;
    let create = |software: bool| {
        let window = video
            .window("Custom Engine — Match Hub", 960, 720)
            .resizable()
            .position_centered()
            .build()
            .map_err(|e| e.to_string())?;
        create_renderer(window, software.then_some(c"software")).map_err(|e| e.to_string())
    };
    let mut canvas = create(software).or_else(|e| {
        if software {
            Err(e)
        } else {
            log.info(format!("Title renderer fallback: {e}"));
            create(true)
        }
    })?;
    canvas
        .set_logical_size(
            LOGICAL_WIDTH,
            LOGICAL_HEIGHT,
            SDL_LOGICAL_PRESENTATION_LETTERBOX,
        )
        .map_err(|e| e.to_string())?;
    canvas
        .window_mut()
        .set_minimum_size(320, 240)
        .map_err(|e| e.to_string())?;
    let creator = canvas.texture_creator();
    let mut cache = Cache::new(&creator);
    let mut previews = crate::preview_ui::PreviewCache::new(root, &creator, log);
    let mut pump = sdl.event_pump().map_err(|e| e.to_string())?;
    let audio = sdl.audio().ok();
    let cues = audio
        .as_ref()
        .and_then(|_| match Cues::open(root, catalog, &scene, log) {
            Ok(c) => Some(c),
            Err(e) => {
                log.info(format!("Menu audio unavailable: {e}"));
                None
            }
        });
    let pad_system = sdl.gamepad().ok();
    let mut pads: BTreeMap<u32, Gamepad> = BTreeMap::new();
    if let Some(system) = &pad_system
        && let Ok(ids) = system.gamepads()
    {
        for id in ids {
            if let Ok(pad) = system.open(id) {
                pads.insert(id.value(), pad);
            }
        }
    }
    let mut pad_slots: [Option<u32>; 2] = [None, None];
    for (i, &id) in pads.keys().take(2).enumerate() {
        pad_slots[i] = Some(id);
    }
    let mouse = sdl.mouse();
    let mut menu = Menu::default();
    let mut fullscreen_requested = false;
    let mut focused = true;
    let mut tick = 0_u64;
    let mut clock = FixedClock::default();
    let mut last_frame = Instant::now();
    let mut frames = 0_u64;
    let mut launch = Launch::Exit;
    let mut battle: Option<crate::battle_ui::Workbench<'_>> = None;
    'running: loop {
        let frame_start = Instant::now();
        let advance = clock.advance(frame_start.saturating_duration_since(last_frame));
        last_frame = frame_start;
        if menu.animate {
            tick = tick.saturating_add(u64::from(advance));
        }
        for event in pump.poll_iter() {
            let outcome = match event {
                Event::Quit { .. }
                | Event::Window {
                    win_event: WindowEvent::CloseRequested,
                    ..
                } => break 'running,
                Event::Window {
                    win_event: WindowEvent::FocusLost,
                    ..
                } => {
                    focused = false;
                    if let Some(b) = &mut battle {
                        b.clear_command_input();
                    }
                    Outcome::None
                }
                Event::Window {
                    win_event: WindowEvent::FocusGained,
                    ..
                } => {
                    focused = true;
                    if let Some(b) = &mut battle {
                        b.clear_command_input();
                    }
                    Outcome::None
                }
                Event::KeyDown {
                    keycode: Some(Keycode::F11),
                    repeat: false,
                    ..
                } => {
                    let next = !fullscreen_requested;
                    if canvas.window_mut().set_fullscreen(next).is_ok() {
                        fullscreen_requested = next;
                    }
                    Outcome::None
                }
                Event::KeyDown {
                    keycode: Some(key),
                    scancode,
                    repeat: false,
                    ..
                } if focused && battle.is_some() => {
                    if key == Keycode::Escape {
                        battle = None;
                    } else if let Some(b) = &mut battle {
                        if let Some((p, mask)) = scancode.and_then(key_button) {
                            b.latch_button(p, mask);
                        }
                        b.key(key);
                    }
                    Outcome::None
                }
                Event::KeyDown {
                    keycode: Some(key),
                    repeat: false,
                    ..
                } if focused => match key {
                    Keycode::Q => previews.cycle_palette(&mut menu, -1),
                    Keycode::E => previews.cycle_palette(&mut menu, 1),
                    _ => key_action(&mut menu, catalog, key),
                },
                Event::ControllerButtonDown { which, button, .. }
                    if focused && battle.is_some() && pads.contains_key(&which) =>
                {
                    if let Some(player) = pad_slots.iter().position(|&id| id == Some(which)) {
                        if button == Button::Back {
                            battle = None;
                        } else if let Some(b) = &mut battle {
                            if button == Button::Start {
                                b.key(Keycode::Space);
                            } else {
                                b.latch_button(player, pad_button(button));
                            }
                        }
                    }
                    Outcome::None
                }
                Event::ControllerButtonDown { which, button, .. }
                    if focused && pads.contains_key(&which) =>
                {
                    match button {
                        Button::DPadUp => key_action(&mut menu, catalog, Keycode::Up),
                        Button::DPadDown => key_action(&mut menu, catalog, Keycode::Down),
                        Button::DPadLeft => key_action(&mut menu, catalog, Keycode::Left),
                        Button::DPadRight => key_action(&mut menu, catalog, Keycode::Right),
                        Button::South | Button::Start => menu.confirm(catalog),
                        Button::East | Button::Back => menu.back(),
                        Button::West => previews.cycle_palette(&mut menu, -1),
                        Button::North => previews.cycle_palette(&mut menu, 1),
                        Button::LeftShoulder => key_action(&mut menu, catalog, Keycode::PageUp),
                        Button::RightShoulder => key_action(&mut menu, catalog, Keycode::PageDown),
                        _ => Outcome::None,
                    }
                }
                Event::ControllerDeviceAdded { which, .. } => {
                    if let Some(system) = &pad_system
                        && let std::collections::btree_map::Entry::Vacant(entry) = pads.entry(which)
                        && let Ok(pad) = system.open(sdl3::joystick::JoystickId::new(which))
                    {
                        entry.insert(pad);
                        if let Some(slot) = pad_slots.iter_mut().find(|s| s.is_none()) {
                            *slot = Some(which);
                            if let Some(b) = &mut battle {
                                b.clear_command_input();
                            }
                        }
                    }
                    Outcome::None
                }
                Event::ControllerDeviceRemoved { which, .. } => {
                    pads.remove(&which);
                    if let Some(i) = pad_slots.iter().position(|&s| s == Some(which)) {
                        // P2 never silently becomes P1 when P1 disconnects.
                        pad_slots[i] = pads
                            .keys()
                            .copied()
                            .find(|id| !pad_slots.contains(&Some(*id)));
                        if let Some(b) = &mut battle {
                            b.clear_command_input();
                        }
                    }
                    Outcome::None
                }
                Event::MouseButtonDown {
                    mouse_btn: MouseButton::Left,
                    x,
                    y,
                    ..
                } if battle.is_some()
                    && focused
                    && !fullscreen_requested
                    && canvas.window().fullscreen_state() == FullscreenType::Off =>
                {
                    if logical_point(canvas.window().size(), x, y)
                        .is_some_and(|(x, y)| x >= 546 && y >= 446)
                    {
                        battle = None;
                    }
                    Outcome::None
                }
                Event::MouseButtonDown { .. } if battle.is_some() => Outcome::None,
                Event::MouseButtonDown {
                    mouse_btn: MouseButton::Left,
                    x,
                    y,
                    ..
                } if focused
                    && !fullscreen_requested
                    && canvas.window().fullscreen_state() == FullscreenType::Off =>
                {
                    if let Some((x, y)) = logical_point(canvas.window().size(), x, y) {
                        if matches!(menu.screen, Screen::FighterOne | Screen::FighterTwo)
                            && (396..410).contains(&y)
                            && (126..156).contains(&x)
                        {
                            previews.cycle_palette(&mut menu, -1)
                        } else if matches!(menu.screen, Screen::FighterOne | Screen::FighterTwo)
                            && (396..410).contains(&y)
                            && (424..454).contains(&x)
                        {
                            previews.cycle_palette(&mut menu, 1)
                        } else {
                            click(&mut menu, catalog, x, y)
                        }
                    } else {
                        Outcome::None
                    }
                }
                _ => Outcome::None,
            };
            if let Some(player) = &cues {
                if !menu.cues {
                    player.clear();
                } else {
                    player.play(match outcome {
                        Outcome::Move => scene.cue_move,
                        Outcome::Cancel => scene.cue_cancel,
                        Outcome::Confirm | Outcome::Studio | Outcome::Workbench => {
                            scene.cue_confirm
                        }
                        _ => None,
                    });
                }
            }
            match outcome {
                Outcome::Exit => break 'running,
                Outcome::Studio => {
                    launch = Launch::Studio;
                    break 'running;
                }
                Outcome::Workbench if battle.is_none() => {
                    if let Some(index) = menu.stage {
                        let (archives, cached) = previews.battle_resources(index);
                        match crate::battle_ui::Workbench::start(
                            root,
                            catalog,
                            &menu,
                            &creator,
                            archives,
                            cached,
                            audio.is_some(),
                        ) {
                            Ok(workbench) => battle = Some(workbench),
                            Err(e) => {
                                log.info(format!("Battle launch: {e}"));
                                menu.status = e;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        let fullscreen =
            fullscreen_requested || canvas.window().fullscreen_state() != FullscreenType::Off;
        mouse.show_cursor(!fullscreen);
        if let Some(workbench) = &mut battle {
            let mut input = VisualInput::default();
            let mut command_frames = [InputFrame::default(); 2];
            if focused {
                let keys = pump.keyboard_state();
                let axis = |left, right| {
                    i8::from(keys.is_scancode_pressed(right))
                        - i8::from(keys.is_scancode_pressed(left))
                };
                input.horizontal = [
                    axis(Scancode::A, Scancode::D),
                    axis(Scancode::Left, Scancode::Right),
                ];
                input.camera_x = axis(Scancode::J, Scancode::L);
                input.camera_y = axis(Scancode::I, Scancode::K);
                let vertical = [
                    axis(Scancode::W, Scancode::S),
                    axis(Scancode::Up, Scancode::Down),
                ];
                for (i, frame) in command_frames.iter_mut().enumerate() {
                    frame.x = input.horizontal[i];
                    frame.y = vertical[i];
                    for (j, &key) in BUTTONS.iter().enumerate() {
                        let pressed = if i == 0 {
                            keys.is_scancode_pressed(P1_BUTTON_KEYS[j])
                        } else {
                            keys.is_scancode_pressed(P2_BUTTON_KEYS[j])
                                || keys.is_scancode_pressed(P2_ALT_KEYS[j])
                        };
                        if pressed {
                            frame.buttons |= button_bit(key);
                        }
                    }
                    if let Some(pad) = pad_slots[i].and_then(|id| pads.get(&id)) {
                        let dx = i8::from(pad.button(Button::DPadRight))
                            - i8::from(pad.button(Button::DPadLeft));
                        let dy = i8::from(pad.button(Button::DPadDown))
                            - i8::from(pad.button(Button::DPadUp));
                        let px = if dx != 0 {
                            dx
                        } else {
                            axis_dir(pad.axis(Axis::LeftX))
                        };
                        let py = if dy != 0 {
                            dy
                        } else {
                            axis_dir(pad.axis(Axis::LeftY))
                        };
                        frame.x = (frame.x + px).clamp(-1, 1);
                        frame.y = (frame.y + py).clamp(-1, 1);
                        for (button, key) in PAD_KEYS {
                            if pad.button(button) {
                                frame.buttons |= button_bit(key);
                            }
                        }
                        if pad.axis(Axis::TriggerLeft) > 16000 {
                            frame.buttons |= button_bit('d');
                        }
                        if pad.axis(Axis::TriggerRight) > 16000 {
                            frame.buttons |= button_bit('w');
                        }
                    }
                    input.horizontal[i] = frame.x;
                }
            }
            workbench.input(input, command_frames, focused);
            workbench.draw(&mut canvas, log)?;
            menu.audio = workbench.audio_settings();
        } else {
            let (r, g, b) = scene.background;
            canvas.set_draw_color(Color::RGB(r, g, b));
            canvas.clear();
            if let Some(a) = &archive {
                draw_layers(&mut canvas, &scene, a, &sprite_index, &mut cache, tick, log)?;
            }
            draw_interface(&mut canvas, catalog, &menu, fullscreen, cues.is_some())?;
            previews.draw(&mut canvas, catalog, &menu, log)?;
        }
        if !canvas.present() {
            return Err(sdl3::get_error().to_string());
        }
        frames += 1;
        if smoke_frames.is_some_and(|n| frames >= u64::from(n)) {
            break;
        }
        if let Some(delay) = FRAME_INTERVAL.checked_sub(frame_start.elapsed()) {
            if battle.is_some() {
                // SDL's precise timer avoids Windows sleep overshoot while
                // gameplay is active. The fixed simulation clock remains exact.
                unsafe {
                    sdl3::sys::timer::SDL_DelayPrecise(delay.as_nanos() as u64);
                }
            } else {
                thread::sleep(delay);
            }
        }
    }
    drop(battle);
    previews.report(log);
    mouse.show_cursor(true);
    if smoke_frames.is_some_and(|n| frames < u64::from(n)) {
        return Err("Title smoke test ended early".into());
    }
    log.info(format!("Title scene presented {frames} frames. Peak limit: {} MiB cached textures; {} cached at shutdown.", GPU_BUDGET/1048576,cache.entries.len()));
    Ok(launch)
}

// These temporary workbench bindings intentionally avoid its camera, audio,
// pause and reset shortcuts. Configurable bindings arrive with gameplay.
const P1_BUTTON_KEYS: [Scancode; 10] = [
    Scancode::Z,
    Scancode::X,
    Scancode::C,
    Scancode::V,
    Scancode::B,
    Scancode::G,
    Scancode::F,
    Scancode::T,
    Scancode::Y,
    Scancode::H,
];
const P2_BUTTON_KEYS: [Scancode; 10] = [
    Scancode::Kp1,
    Scancode::Kp2,
    Scancode::Kp3,
    Scancode::Kp4,
    Scancode::Kp5,
    Scancode::Kp6,
    Scancode::Kp0,
    Scancode::Kp7,
    Scancode::Kp8,
    Scancode::Kp9,
];
const P2_ALT_KEYS: [Scancode; 10] = [
    Scancode::_1,
    Scancode::_2,
    Scancode::_3,
    Scancode::_4,
    Scancode::_5,
    Scancode::_6,
    Scancode::_0,
    Scancode::_7,
    Scancode::_8,
    Scancode::_9,
];
const PAD_KEYS: [(Button, char); 8] = [
    (Button::South, 'a'),
    (Button::East, 'b'),
    (Button::RightShoulder, 'c'),
    (Button::West, 'x'),
    (Button::North, 'y'),
    (Button::LeftShoulder, 'z'),
    (Button::LeftStick, 's'),
    (Button::RightStick, 'm'),
];
fn key_button(key: Scancode) -> Option<(usize, u16)> {
    for (i, keys) in [P1_BUTTON_KEYS, P2_BUTTON_KEYS, P2_ALT_KEYS]
        .iter()
        .enumerate()
    {
        if let Some(j) = keys.iter().position(|&k| k == key) {
            return Some((i.min(1), 1 << j));
        }
    }
    None
}
fn axis_dir(value: i16) -> i8 {
    if value > 16000 {
        1
    } else if value < -16000 {
        -1
    } else {
        0
    }
}
fn pad_button(button: Button) -> u16 {
    PAD_KEYS
        .iter()
        .find(|(b, _)| *b == button)
        .map_or(0, |(_, c)| button_bit(*c))
}
fn key_action(menu: &mut Menu, catalog: &Catalog, key: Keycode) -> Outcome {
    let roster = matches!(menu.screen, Screen::FighterOne | Screen::FighterTwo);
    match key {
        Keycode::Escape => menu.back(),
        Keycode::Return | Keycode::KpEnter | Keycode::Space => menu.confirm(catalog),
        Keycode::Up => menu.move_by(catalog, if roster { -(COLUMNS as isize) } else { -1 }),
        Keycode::Down => menu.move_by(catalog, if roster { COLUMNS as isize } else { 1 }),
        Keycode::Left => menu
            .option_adjust(-5)
            .unwrap_or_else(|| menu.move_by(catalog, -1)),
        Keycode::Right => menu
            .option_adjust(5)
            .unwrap_or_else(|| menu.move_by(catalog, 1)),
        Keycode::PageUp => menu.move_by(
            catalog,
            if roster {
                -(COLUMNS as isize * ROSTER_ROWS as isize)
            } else {
                -(STAGE_ROWS as isize)
            },
        ),
        Keycode::PageDown => menu.move_by(
            catalog,
            if roster {
                (COLUMNS * ROSTER_ROWS) as isize
            } else {
                STAGE_ROWS as isize
            },
        ),
        _ => Outcome::None,
    }
}

fn click(menu: &mut Menu, catalog: &Catalog, x: i32, y: i32) -> Outcome {
    if menu.screen == Screen::Stage && (360..620).contains(&x) && (104..374).contains(&y) {
        return Outcome::None;
    }
    if (430..466).contains(&y) {
        if (18..150).contains(&x) {
            return menu.back();
        }
        if (490..622).contains(&x) {
            return menu.confirm(catalog);
        }
    }
    match menu.screen {
        Screen::Home if (20..286).contains(&x) && (HOME_Y..HOME_Y + 4 * HOME_H).contains(&y) => {
            menu.select(catalog, ((y - HOME_Y) / HOME_H) as usize);
            menu.confirm(catalog)
        }
        Screen::FighterOne | Screen::FighterTwo
            if (ROSTER_X..ROSTER_X + CELL_W * COLUMNS as i32).contains(&x)
                && (ROSTER_Y..ROSTER_Y + CELL_H * ROSTER_ROWS as i32).contains(&y) =>
        {
            let page = menu.cursor / (COLUMNS * ROSTER_ROWS);
            let row = ((y - ROSTER_Y) / CELL_H) as usize;
            let col = ((x - ROSTER_X) / CELL_W) as usize;
            menu.select(catalog, page * COLUMNS * ROSTER_ROWS + row * COLUMNS + col)
        }
        Screen::Stage
            if (20..620).contains(&x)
                && (STAGE_Y..STAGE_Y + STAGE_H * STAGE_ROWS as i32).contains(&y) =>
        {
            let page = menu.cursor / STAGE_ROWS;
            menu.select(
                catalog,
                page * STAGE_ROWS + ((y - STAGE_Y) / STAGE_H) as usize,
            )
        }
        Screen::Options if (20..620).contains(&x) && (112..304).contains(&y) => {
            let index = ((y - 112) / 48) as usize;
            menu.select(catalog, index);
            if index >= 2 {
                // Left/right ends of a numeric row adjust the setting.
                if x >= 450 {
                    menu.option_adjust(if x < 535 { -5 } else { 5 })
                        .unwrap_or(Outcome::None)
                } else {
                    Outcome::Move
                }
            } else {
                menu.confirm(catalog)
            }
        }
        _ => Outcome::None,
    }
}

fn draw_layers(
    canvas: &mut WindowCanvas,
    scene: &Scene,
    archive: &Archive,
    indices: &BTreeMap<(u16, u16), usize>,
    cache: &mut Cache<'_>,
    tick: u64,
    log: &mut Logger,
) -> Result<(), String> {
    let (sx, sy) = (
        LOGICAL_WIDTH as f32 / scene.localcoord.0,
        LOGICAL_HEIGHT as f32 / scene.localcoord.1,
    );
    // Bound the entire scene's draw count even if a malformed motif tiles tiny images.
    let mut remaining = 1024usize;
    for layer in &scene.layers {
        if remaining == 0 {
            break;
        }
        let frame = match layer.source {
            LayerSource::Sprite(id) => Frame {
                sprite: Some(id),
                x: 0,
                y: 0,
                duration: -1,
                flip_x: false,
                flip_y: false,
                blend: None,
                stage_blend: None,
            },
            LayerSource::Action(id) => {
                let Some(action) = scene.actions.get(&id) else {
                    continue;
                };
                *action.frame_at(tick)
            }
        };
        let Some(id) = frame.sprite else {
            continue;
        };
        let Some(&index) = indices.get(&(id.0, id.1)) else {
            continue;
        };
        let Some(sprite) = cache.get(archive, index, log) else {
            continue;
        };
        let metadata = &archive.sprites[index];
        let axis_x = if frame.flip_x {
            sprite.w as f32 - f32::from(metadata.axis_x)
        } else {
            f32::from(metadata.axis_x)
        };
        let axis_y = if frame.flip_y {
            sprite.h as f32 - f32::from(metadata.axis_y)
        } else {
            f32::from(metadata.axis_y)
        };
        let w = sprite.w as f32 * sx;
        let h = sprite.h as f32 * sy;
        let position = (
            scene.localcoord.0 / 2.
                + layer.start.0
                + layer.velocity.0 * tick as f32
                + frame.x as f32
                - axis_x,
            layer.start.1 + layer.velocity.1 * tick as f32 + frame.y as f32 - axis_y,
        );
        let xs = tile_axis(
            position.0 * sx,
            w,
            layer.spacing.0 * sx,
            LOGICAL_WIDTH as f32,
            layer.tile.0,
        );
        let ys = tile_axis(
            position.1 * sy,
            h,
            layer.spacing.1 * sy,
            LOGICAL_HEIGHT as f32,
            layer.tile.1,
        );
        match frame.blend.unwrap_or(layer.blend) {
            Blend::Normal => {
                sprite.texture.set_blend_mode(BlendMode::Blend);
                sprite.texture.set_alpha_mod(255);
            }
            Blend::Add(a) => {
                sprite.texture.set_blend_mode(BlendMode::Add);
                sprite.texture.set_alpha_mod(a);
            }
            Blend::Alpha(a) => {
                sprite.texture.set_blend_mode(BlendMode::Blend);
                sprite.texture.set_alpha_mod(a);
            }
        }
        'tiles: for y in ys {
            for &x in &xs {
                if remaining == 0 {
                    break 'tiles;
                }
                canvas
                    .copy_ex(
                        &sprite.texture,
                        None,
                        FRect::new(x, y, w, h),
                        0.,
                        None,
                        frame.flip_x,
                        frame.flip_y,
                    )
                    .map_err(|e| e.to_string())?;
                remaining -= 1;
            }
        }
    }
    Ok(())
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

// Original compact 5x7 bitmap lettering. No embedded third-party font assets.
fn glyph(c: char) -> [u8; 7] {
    match c.to_ascii_uppercase() {
        'A' => [14, 17, 17, 31, 17, 17, 17],
        'B' => [30, 17, 17, 30, 17, 17, 30],
        'C' => [14, 17, 16, 16, 16, 17, 14],
        'D' => [30, 17, 17, 17, 17, 17, 30],
        'E' => [31, 16, 16, 30, 16, 16, 31],
        'F' => [31, 16, 16, 30, 16, 16, 16],
        'G' => [14, 17, 16, 23, 17, 17, 14],
        'H' => [17, 17, 17, 31, 17, 17, 17],
        'I' => [31, 4, 4, 4, 4, 4, 31],
        'J' => [7, 2, 2, 2, 18, 18, 12],
        'K' => [17, 18, 20, 24, 20, 18, 17],
        'L' => [16, 16, 16, 16, 16, 16, 31],
        'M' => [17, 27, 21, 21, 17, 17, 17],
        'N' => [17, 25, 21, 19, 17, 17, 17],
        'O' => [14, 17, 17, 17, 17, 17, 14],
        'P' => [30, 17, 17, 30, 16, 16, 16],
        'Q' => [14, 17, 17, 17, 21, 18, 13],
        'R' => [30, 17, 17, 30, 20, 18, 17],
        'S' => [15, 16, 16, 14, 1, 1, 30],
        'T' => [31, 4, 4, 4, 4, 4, 4],
        'U' => [17, 17, 17, 17, 17, 17, 14],
        'V' => [17, 17, 17, 17, 17, 10, 4],
        'W' => [17, 17, 17, 21, 21, 27, 17],
        'X' => [17, 17, 10, 4, 10, 17, 17],
        'Y' => [17, 17, 10, 4, 4, 4, 4],
        'Z' => [31, 1, 2, 4, 8, 16, 31],
        '0' => [14, 17, 19, 21, 25, 17, 14],
        '1' => [4, 12, 4, 4, 4, 4, 14],
        '2' => [14, 17, 1, 2, 4, 8, 31],
        '3' => [30, 1, 1, 14, 1, 1, 30],
        '4' => [2, 6, 10, 18, 31, 2, 2],
        '5' => [31, 16, 16, 30, 1, 1, 30],
        '6' => [14, 16, 16, 30, 17, 17, 14],
        '7' => [31, 1, 2, 4, 8, 8, 8],
        '8' => [14, 17, 17, 14, 17, 17, 14],
        '9' => [14, 17, 17, 15, 1, 1, 14],
        '-' => [0, 0, 0, 31, 0, 0, 0],
        '/' => [1, 1, 2, 4, 8, 16, 16],
        ':' => [0, 4, 4, 0, 4, 4, 0],
        ' ' => [0; 7],
        _ => [14, 17, 1, 2, 4, 0, 4],
    }
}

fn heading(
    canvas: &mut WindowCanvas,
    x: f32,
    y: f32,
    color: Color,
    value: &str,
    scale: f32,
) -> Result<(), String> {
    // A bounded title string; each letter is a compact 5x7 bitmap.
    canvas.set_draw_color(color);
    for (i, c) in value.chars().take(46).enumerate() {
        for (row, bits) in glyph(c).into_iter().enumerate() {
            for column in 0..5 {
                if bits & (1 << (4 - column)) != 0 {
                    canvas
                        .fill_rect(FRect::new(
                            x + (i * 6 + column) as f32 * scale,
                            y + row as f32 * scale,
                            scale,
                            scale,
                        ))
                        .map_err(|e| e.to_string())?;
                }
            }
        }
    }
    Ok(())
}

fn draw_interface(
    canvas: &mut WindowCanvas,
    catalog: &Catalog,
    menu: &Menu,
    fullscreen: bool,
    audio_available: bool,
) -> Result<(), String> {
    rect(canvas, panel(), 0., 0., 640., 82.)?;
    rect(canvas, accent(), 0., 80., 640., 2.)?;
    let title = match menu.screen {
        Screen::Home => "CUSTOM ENGINE",
        Screen::FighterOne => "CHOOSE FIGHTER 1",
        Screen::FighterTwo => "CHOOSE FIGHTER 2",
        Screen::Stage => "CHOOSE ARENA",
        Screen::Review => "MATCH PREVIEW",
        Screen::Options => "OPTIONS",
    };
    heading(canvas, 20., 15., ink(), title, 3.)?;
    text(canvas, 20., 52., muted(), &catalog.name, 75)?;
    let available = catalog
        .slots
        .iter()
        .filter(|s| s.resolved.is_some())
        .count();
    let stages = catalog
        .stages
        .iter()
        .filter(|s| s.resolved.is_some())
        .count();
    match menu.screen {
        Screen::Home => {
            rect(canvas, panel(), 14., 126., 286., 234.)?;
            text(canvas, 23., 136., muted(), "MAIN MENU", 30)?;
            for (i, label) in ["MATCH SETUP", "ASSET STUDIO", "OPTIONS", "EXIT"]
                .into_iter()
                .enumerate()
            {
                let y = HOME_Y as f32 + i as f32 * HOME_H as f32;
                let active = menu.cursor == i;
                rect(
                    canvas,
                    if active {
                        Color::RGB(30, 70, 72)
                    } else {
                        Color::RGB(31, 39, 50)
                    },
                    20.,
                    y,
                    266.,
                    42.,
                )?;
                if active {
                    rect(canvas, accent(), 20., y, 4., 42.)?;
                }
                heading(
                    canvas,
                    31.,
                    y + 12.,
                    if active { accent() } else { ink() },
                    label,
                    2.,
                )?;
            }
            rect(canvas, panel(), 329., 341., 291., 67.)?;
            text(
                canvas,
                341.,
                354.,
                accent(),
                &format!("{available} FIGHTERS  /  {stages} ARENAS"),
                33,
            )?;
            text(
                canvas,
                341.,
                375.,
                muted(),
                "LOCAL CONTENT  |  SETUP ONLY",
                33,
            )?;
            text(
                canvas,
                341.,
                392.,
                muted(),
                "Combat engine is not ready yet.",
                33,
            )?;
        }
        Screen::FighterOne | Screen::FighterTwo => {
            rect(canvas, panel(), 14., 91., 612., 248.)?;
            let count = menu.count(catalog);
            let page = menu.cursor / (ROSTER_ROWS * COLUMNS);
            text(
                canvas,
                20.,
                94.,
                muted(),
                &format!(
                    "SLOT {} / {}   PAGE {} / {}   GREEN: AVAILABLE",
                    if count == 0 { 0 } else { menu.cursor + 1 },
                    count,
                    page + 1,
                    count.div_ceil(ROSTER_ROWS * COLUMNS).max(1)
                ),
                74,
            )?;
            let start = page * ROSTER_ROWS * COLUMNS;
            for i in 0..ROSTER_ROWS * COLUMNS {
                let index = start + i;
                if index >= count {
                    break;
                }
                let x = (ROSTER_X + (i % COLUMNS) as i32 * CELL_W) as f32;
                let y = (ROSTER_Y + (i / COLUMNS) as i32 * CELL_H) as f32;
                let slot = catalog.slots.get(index);
                let valid = slot.is_some_and(|s| s.resolved.is_some());
                let stale = slot.is_some_and(|s| !s.empty && s.resolved.is_none());
                let selected = menu.cursor == index;
                let color = if valid {
                    Color::RGB(32, 79, 75)
                } else if stale {
                    Color::RGB(70, 42, 46)
                } else {
                    Color::RGB(41, 45, 55)
                };
                if selected {
                    rect(canvas, accent(), x, y, 48., 26.)?;
                }
                rect(canvas, color, x + 2., y + 2., 44., 22.)?;
                text(
                    canvas,
                    x + 7.,
                    y + 9.,
                    if valid { ink() } else { muted() },
                    &format!("{:03}{}", index + 1, if stale { "!" } else { "" }),
                    5,
                )?;
            }
            rect(canvas, panel(), 14., 349., 612., 64.)?;
            let selected = catalog.slots.get(menu.cursor);
            let reference = selected.map_or("Unlisted grid slot", |s| {
                if s.empty {
                    "Explicit empty slot"
                } else {
                    s.reference.as_str()
                }
            });
            text(canvas, 22., 359., ink(), reference, 74)?;
            text(
                canvas,
                22.,
                380.,
                if selected.is_some_and(|s| s.resolved.is_some()) {
                    accent()
                } else {
                    alert()
                },
                if selected.is_some_and(|s| s.resolved.is_some()) {
                    "READY TO CONFIRM"
                } else if selected.is_some_and(|s| !s.empty) {
                    "STALE OR UNRESOLVED - CANNOT CONFIRM"
                } else {
                    "EMPTY SLOT - CANNOT CONFIRM"
                },
                74,
            )?;
        }
        Screen::Stage => {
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
                74,
            )?;
            for i in page * STAGE_ROWS..(page * STAGE_ROWS + STAGE_ROWS).min(catalog.stages.len()) {
                let y = STAGE_Y as f32 + (i % STAGE_ROWS) as f32 * STAGE_H as f32;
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
                    600.,
                    25.,
                )?;
                text(
                    canvas,
                    30.,
                    y + 8.,
                    ink(),
                    &format!("{:03}  {}", i + 1, stage.reference),
                    61,
                )?;
                text(
                    canvas,
                    535.,
                    y + 8.,
                    if stage.resolved.is_some() {
                        accent()
                    } else {
                        alert()
                    },
                    if stage.resolved.is_some() {
                        "READY"
                    } else {
                        "MISSING"
                    },
                    10,
                )?;
            }
            text(
                canvas,
                22.,
                385.,
                muted(),
                "Stage previews enabled; battle rendering pending.",
                74,
            )?;
        }
        Screen::Review => {
            rect(canvas, panel(), 20., 114., 600., 282.)?;
            for (i, choice) in menu.fighters.iter().enumerate() {
                let y = 145. + i as f32 * 78.;
                heading(
                    canvas,
                    35.,
                    y,
                    accent(),
                    if i == 0 { "PLAYER 1" } else { "PLAYER 2" },
                    2.,
                )?;
                let name = choice
                    .and_then(|index| catalog.slots.get(index))
                    .map_or("Not selected", |slot| slot.reference.as_str());
                text(canvas, 35., y + 25., ink(), name, 70)?;
            }
            heading(canvas, 35., 303., accent(), "ARENA", 2.)?;
            let stage = menu
                .stage
                .and_then(|i| catalog.stages.get(i))
                .map_or("Not selected", |s| s.reference.as_str());
            text(canvas, 35., 328., ink(), stage, 70)?;
            text(
                canvas,
                35.,
                369.,
                alert(),
                "Enter: start battle rendering test.",
                70,
            )?;
        }
        Screen::Options => {
            rect(canvas, panel(), 14., 100., 612., 255.)?;
            for (i, (name, value)) in [
                (
                    "MENU SOUNDS",
                    if menu.cues { "ON".into() } else { "OFF".into() },
                ),
                (
                    "MENU ANIMATION",
                    if menu.animate {
                        "ON".into()
                    } else {
                        "OFF".into()
                    },
                ),
                ("BATTLE MUSIC", format!("-  {}%  +", menu.audio.music)),
                ("BATTLE SFX", format!("-  {}%  +", menu.audio.effects)),
            ]
            .into_iter()
            .enumerate()
            {
                let y = 112. + i as f32 * 48.;
                rect(
                    canvas,
                    if menu.cursor == i {
                        Color::RGB(30, 70, 72)
                    } else {
                        Color::RGB(29, 37, 50)
                    },
                    20.,
                    y,
                    600.,
                    42.,
                )?;
                heading(canvas, 30., y + 12., ink(), name, 2.)?;
                heading(
                    canvas,
                    if i >= 2 { 450. } else { 550. },
                    y + 12.,
                    accent(),
                    &value,
                    2.,
                )?;
            }
            text(
                canvas,
                24.,
                314.,
                muted(),
                if audio_available {
                    "Left/right adjusts battle volume; Enter mutes/restores."
                } else {
                    "Menu cues unavailable; battle audio tested on launch."
                },
                74,
            )?;
        }
    }
    if !menu.status.is_empty() {
        rect(canvas, panel(), 14., 411., 612., 17.)?;
        text(canvas, 20., 415., alert(), &menu.status, 74)?;
    }
    rect(canvas, panel(), 0., 430., 640., 50.)?;
    rect(canvas, Color::RGB(32, 44, 57), 18., 438., 132., 28.)?;
    text(
        canvas,
        29.,
        447.,
        ink(),
        if menu.screen == Screen::Home {
            "ESC  EXIT"
        } else {
            "ESC  BACK"
        },
        15,
    )?;
    rect(canvas, Color::RGB(32, 76, 75), 490., 438., 132., 28.)?;
    text(canvas, 502., 447., accent(), "ENTER  SELECT", 15)?;
    text(
        canvas,
        162.,
        440.,
        muted(),
        "ARROWS / D-PAD  |  F11 SCREEN",
        39,
    )?;
    text(
        canvas,
        162.,
        455.,
        muted(),
        if fullscreen {
            "Mouse disabled in fullscreen"
        } else {
            "Click to navigate in windowed mode"
        },
        39,
    )?;
    Ok(())
}
