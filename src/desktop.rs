//! SDL3 desktop proof of concept. The original pixel marker is generated at runtime.
//! The presentation layer only reads simulation state.
use custom_engine::{
    content::ContentReport,
    core::{
        Demo, FixedClock, LOGICAL_HEIGHT, LOGICAL_WIDTH, MAX_X, MAX_Y, MIN_X, MIN_Y, TickInput,
        logical_point,
    },
    diagnostics::{Logger, MemorySample, process_memory},
};
use sdl3::{
    event::{Event, WindowEvent},
    gamepad::{Axis, Button, Gamepad},
    keyboard::{Keycode, Scancode},
    mouse::MouseButton,
    pixels::{Color, PixelFormat},
    render::{BlendMode, FPoint, FRect, ScaleMode, Texture, WindowCanvas, create_renderer},
    sys::render::SDL_LOGICAL_PRESENTATION_LETTERBOX,
    video::FullscreenType,
};
use std::{
    collections::BTreeMap,
    thread,
    time::{Duration, Instant},
};

const WINDOW_WIDTH: u32 = 960;
const WINDOW_HEIGHT: u32 = 720;
const FRAME_INTERVAL: Duration = Duration::from_nanos(16_666_667);
const SPRITE_SIZE: usize = 16;

#[derive(Default)]
struct Stats {
    fps: f64,
    frame_ms: f64,
    tick_ms: f64,
    memory: Option<MemorySample>,
}

fn open_canvas(video: &sdl3::VideoSubsystem, software: bool) -> Result<WindowCanvas, String> {
    let window = video
        .window(
            "Custom Engine v0.1.0 - Phase 1 diagnostics",
            WINDOW_WIDTH,
            WINDOW_HEIGHT,
        )
        .resizable()
        .position_centered()
        .build()
        .map_err(|e| e.to_string())?;
    create_renderer(window, software.then_some(c"software")).map_err(|e| e.to_string())
}

pub fn run(
    report: &ContentReport,
    software: bool,
    smoke_frames: Option<u32>,
    log: &mut Logger,
) -> Result<(), String> {
    let sdl = sdl3::init().map_err(|e| e.to_string())?;
    let video = sdl.video().map_err(|e| e.to_string())?;
    let mut canvas = match open_canvas(&video, software) {
        Ok(canvas) => canvas,
        Err(error) if !software => {
            log.info(format!(
                "Default renderer unavailable: {error}; trying software renderer."
            ));
            open_canvas(&video, true)?
        }
        Err(error) => return Err(error),
    };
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

    let texture_creator = canvas.texture_creator();
    let mut sprite = texture_creator
        .create_texture_static(PixelFormat::RGBA32, SPRITE_SIZE as u32, SPRITE_SIZE as u32)
        .map_err(|e| e.to_string())?;
    sprite
        .update(None, &make_sprite(), SPRITE_SIZE * 4)
        .map_err(|e| e.to_string())?;
    sprite.set_scale_mode(ScaleMode::Nearest);
    sprite.set_blend_mode(BlendMode::Blend);

    let mut pump = sdl.event_pump().map_err(|e| e.to_string())?;
    let gamepad_subsystem = match sdl.gamepad() {
        Ok(gamepad) => Some(gamepad),
        Err(error) => {
            log.info(format!("Gamepad subsystem unavailable: {error}"));
            None
        }
    };
    let mut pads: BTreeMap<u32, Gamepad> = BTreeMap::new();
    if let Some(subsystem) = &gamepad_subsystem
        && subsystem.has_gamepad()
    {
        match subsystem.gamepads() {
            Ok(ids) => {
                for id in ids {
                    match subsystem.open(id) {
                        Ok(pad) => {
                            pads.insert(id.value(), pad);
                        }
                        Err(error) => log.info(format!("Gamepad {}: {error}", id.value())),
                    }
                }
            }
            Err(error) => log.info(format!("Gamepad enumeration: {error}")),
        }
    }

    let mouse = sdl.mouse();
    let mut clock = FixedClock::default();
    let mut demo = Demo::default();
    let mut paused = false;
    let mut focused = true;
    let mut requested_fullscreen = false;
    let mut pending_click = None;
    let mut stats = Stats {
        memory: process_memory(),
        ..Stats::default()
    };
    let mut last_frame = Instant::now();
    let mut report_at = Instant::now();
    let mut frames = 0_u32;
    let mut frame_count = 0_u64;
    let mut seconds_sum = 0.0;
    let mut tick_sum_ms = 0.0;

    log.info("Desktop ready. Arrow keys or D-pad: move. Space/Start: pause. N: step. R/Back: reset. F11: fullscreen. Esc: quit.");

    'running: loop {
        let frame_start = Instant::now();
        let elapsed = frame_start.saturating_duration_since(last_frame);
        last_frame = frame_start;
        let mut step_requested = false;
        for event in pump.poll_iter() {
            match event {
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
                    pending_click = None;
                }
                Event::Window {
                    win_event: WindowEvent::FocusGained,
                    ..
                } => focused = true,
                Event::KeyDown {
                    keycode: Some(key),
                    repeat: false,
                    ..
                } => match key {
                    Keycode::Escape => break 'running,
                    Keycode::F11 => {
                        let next = !requested_fullscreen;
                        match canvas.window_mut().set_fullscreen(next) {
                            Ok(()) => {
                                requested_fullscreen = next;
                                pending_click = None;
                                mouse.show_cursor(!next);
                                log.info(if next {
                                    "Fullscreen requested; mouse input disabled."
                                } else {
                                    "Windowed mode requested."
                                });
                            }
                            Err(error) => log.info(format!("Fullscreen change failed: {error}")),
                        }
                    }
                    Keycode::Space => {
                        paused = !paused;
                        clock.reset_fraction();
                    }
                    Keycode::N if paused => step_requested = true,
                    Keycode::R => {
                        demo = Demo::default();
                        clock = FixedClock::default();
                        pending_click = None;
                    }
                    _ => {}
                },
                Event::MouseButtonDown {
                    mouse_btn: MouseButton::Left,
                    x,
                    y,
                    ..
                } if focused
                    && !requested_fullscreen
                    && canvas.window().fullscreen_state() == FullscreenType::Off =>
                {
                    if let Some((x, y)) = logical_point(canvas.window().size(), x, y) {
                        // Clicks outside the demo arena must not change simulation state.
                        if (MIN_X..=MAX_X).contains(&x) && (MIN_Y..=MAX_Y).contains(&y) {
                            pending_click = Some((x, y));
                        }
                    }
                }
                Event::ControllerDeviceAdded { which, .. } => {
                    if let Some(subsystem) = &gamepad_subsystem
                        && let std::collections::btree_map::Entry::Vacant(e) = pads.entry(which)
                    {
                        match subsystem.open(sdl3::joystick::JoystickId::new(which)) {
                            Ok(pad) => {
                                e.insert(pad);
                                log.info(format!("Gamepad {which} connected."));
                            }
                            Err(error) => log.info(format!("Gamepad {which}: {error}")),
                        }
                    }
                }
                Event::ControllerDeviceRemoved { which, .. } => {
                    pads.remove(&which);
                    log.info(format!("Gamepad {which} disconnected."));
                }
                Event::ControllerButtonDown { which, button, .. }
                    if focused && pads.contains_key(&which) =>
                {
                    match button {
                        Button::Start => {
                            paused = !paused;
                            clock.reset_fraction();
                        }
                        Button::Back => {
                            demo = Demo::default();
                            clock = FixedClock::default();
                            pending_click = None;
                        }
                        Button::South if paused => step_requested = true,
                        _ => {}
                    }
                }
                _ => {}
            }
        }

        // Actual window flags supplement the requested mode, including in-progress transitions.
        let fullscreen =
            requested_fullscreen || canvas.window().fullscreen_state() != FullscreenType::Off;
        if fullscreen {
            pending_click = None;
        }
        mouse.show_cursor(!fullscreen);
        let keys = pump.keyboard_state();
        let pad_direction = |button, axis, negative| {
            pads.values().any(|pad| {
                let value = pad.axis(axis);
                pad.button(button)
                    || if negative {
                        value < -12_000
                    } else {
                        value > 12_000
                    }
            })
        };
        let mut input = if focused {
            TickInput {
                left: keys.is_scancode_pressed(Scancode::Left)
                    || pad_direction(Button::DPadLeft, Axis::LeftX, true),
                right: keys.is_scancode_pressed(Scancode::Right)
                    || pad_direction(Button::DPadRight, Axis::LeftX, false),
                up: keys.is_scancode_pressed(Scancode::Up)
                    || pad_direction(Button::DPadUp, Axis::LeftY, true),
                down: keys.is_scancode_pressed(Scancode::Down)
                    || pad_direction(Button::DPadDown, Axis::LeftY, false),
                click: None,
            }
        } else {
            TickInput::default()
        };

        let tick_count = if paused {
            clock.reset_fraction();
            u32::from(step_requested)
        } else {
            clock.advance(elapsed)
        };
        let tick_start = Instant::now();
        for _ in 0..tick_count {
            input.click = pending_click.take();
            demo.step(input);
        }
        tick_sum_ms += tick_start.elapsed().as_secs_f64() * 1000.0;
        frames += 1;
        seconds_sum += elapsed.as_secs_f64();
        if report_at.elapsed() >= Duration::from_secs(1) {
            stats.fps = if seconds_sum > 0.0 {
                f64::from(frames) / seconds_sum
            } else {
                0.0
            };
            stats.frame_ms = seconds_sum * 1000.0 / f64::from(frames);
            stats.tick_ms = tick_sum_ms / f64::from(frames);
            stats.memory = process_memory();
            frames = 0;
            seconds_sum = 0.0;
            tick_sum_ms = 0.0;
            report_at = Instant::now();
        }

        draw(
            &mut canvas,
            &sprite,
            report,
            demo,
            &clock,
            &stats,
            paused,
            fullscreen,
            pads.len(),
        )?;
        if !canvas.present() {
            return Err(format!(
                "SDL render presentation failed: {}",
                sdl3::get_error()
            ));
        }
        frame_count += 1;
        if smoke_frames.is_some_and(|max| frame_count >= u64::from(max)) {
            log.info(format!("Smoke test presented {frame_count} frames."));
            break;
        }
        if let Some(remaining) = FRAME_INTERVAL.checked_sub(frame_start.elapsed()) {
            thread::sleep(remaining);
        }
    }
    mouse.show_cursor(true);
    if smoke_frames.is_some_and(|expected| frame_count < u64::from(expected)) {
        return Err(format!(
            "Smoke test ended early after {frame_count} presented frames"
        ));
    }
    Ok(())
}

fn make_sprite() -> [u8; SPRITE_SIZE * SPRITE_SIZE * 4] {
    let mut pixels = [0; SPRITE_SIZE * SPRITE_SIZE * 4];
    for y in 0..SPRITE_SIZE {
        for x in 0..SPRITE_SIZE {
            let color: [u8; 4] = if (2..14).contains(&x) && (2..14).contains(&y) {
                if x == 2 || x == 13 || y == 2 || y == 13 {
                    [91, 213, 231, 255]
                } else if (5..11).contains(&x) && (5..11).contains(&y) {
                    [233, 249, 252, 255]
                } else {
                    [33, 112, 145, 255]
                }
            } else {
                [0, 0, 0, 0]
            };
            let index = (y * SPRITE_SIZE + x) * 4;
            pixels[index..index + 4].copy_from_slice(&color);
        }
    }
    pixels
}

fn text(
    canvas: &mut WindowCanvas,
    color: Color,
    x: f32,
    y: f32,
    value: &str,
) -> Result<(), String> {
    canvas.set_draw_color(color);
    canvas
        .draw_debug_text(value, FPoint::new(x, y))
        .map_err(|e| e.to_string())
}

fn rect(canvas: &mut WindowCanvas, color: Color, bounds: FRect) -> Result<(), String> {
    canvas.set_draw_color(color);
    canvas.fill_rect(bounds).map_err(|e| e.to_string())
}

fn ascii_label(value: &str, limit: usize) -> String {
    let mut output: String = value
        .chars()
        .take(limit)
        .map(|c| {
            if c.is_ascii_graphic() || c == ' ' {
                c
            } else {
                '?'
            }
        })
        .collect();
    if value.chars().count() > limit && limit > 3 {
        output.truncate(limit - 3);
        output.push_str("...");
    }
    output
}

#[allow(clippy::too_many_arguments)]
fn draw(
    canvas: &mut WindowCanvas,
    sprite: &Texture<'_>,
    report: &ContentReport,
    demo: Demo,
    clock: &FixedClock,
    stats: &Stats,
    paused: bool,
    fullscreen: bool,
    pads: usize,
) -> Result<(), String> {
    let ink = Color::RGB(224, 235, 243);
    let muted = Color::RGB(148, 166, 181);
    let cyan = Color::RGB(93, 214, 228);
    let panel = Color::RGB(25, 38, 54);
    let good = Color::RGB(116, 221, 155);
    let amber = Color::RGB(245, 183, 87);
    canvas.set_draw_color(Color::RGB(12, 19, 29));
    canvas.clear();
    text(canvas, cyan, 16.0, 12.0, "CUSTOM ENGINE  /  PHASE 1")?;
    text(
        canvas,
        muted,
        16.0,
        26.0,
        concat!(
            "v",
            env!("CARGO_PKG_VERSION"),
            "    Diagnostic build - no legacy gameplay yet"
        ),
    )?;
    rect(canvas, panel, FRect::new(16.0, 46.0, 608.0, 84.0))?;
    text(
        canvas,
        ink,
        24.0,
        54.0,
        "CONTENT DIRECTORY (READ-ONLY INSPECTION)",
    )?;
    text(
        canvas,
        if report.layout_detected() {
            good
        } else {
            amber
        },
        24.0,
        70.0,
        &format!(
            "{} | {}/{} paths present",
            if report.layout_detected() {
                "Legacy layout detected"
            } else {
                "No legacy layout detected"
            },
            report.present_count(),
            report.entries.len()
        ),
    )?;
    let path = ascii_label(&report.root.to_string_lossy(), 73);
    text(canvas, muted, 24.0, 86.0, &path)?;
    let missing = report
        .entries
        .iter()
        .filter(|entry| entry.status != custom_engine::content::EntryStatus::Present)
        .map(|entry| entry.relative_path)
        .collect::<Vec<_>>()
        .join(", ");
    text(
        canvas,
        muted,
        24.0,
        102.0,
        &ascii_label(
            &if missing.is_empty() {
                "All expected paths present (not validated).".into()
            } else {
                format!("Check: {missing}")
            },
            73,
        ),
    )?;

    rect(canvas, panel, FRect::new(16.0, 138.0, 608.0, 62.0))?;
    text(
        canvas,
        ink,
        24.0,
        146.0,
        &format!(
            "FPS {:6.1} | frame {:5.2} ms | tick work/frame {:5.2} ms",
            stats.fps, stats.frame_ms, stats.tick_ms
        ),
    )?;
    let memory = stats.memory.map_or_else(
        || "RAM: unavailable on this platform".into(),
        |m| {
            format!(
                "RAM private {:.1} MiB | working set {:.1} MiB",
                m.private_bytes as f64 / 1048576.0,
                m.working_set_bytes as f64 / 1048576.0
            )
        },
    );
    text(canvas, muted, 24.0, 162.0, &memory)?;
    text(
        canvas,
        muted,
        24.0,
        178.0,
        &format!(
            "Ticks {:>8} | dropped {:>6} | pads {} | {}",
            demo.tick,
            clock.dropped_ticks,
            pads,
            if paused { "PAUSED" } else { "RUNNING" }
        ),
    )?;
    rect(
        canvas,
        Color::RGB(18, 29, 41),
        FRect::new(16.0, 208.0, 608.0, 196.0),
    )?;
    canvas.set_draw_color(Color::RGB(61, 87, 103));
    canvas
        .draw_rect(FRect::new(20.0, 216.0, 600.0, 184.0))
        .map_err(|e| e.to_string())?;
    text(
        canvas,
        muted,
        28.0,
        220.0,
        "DETERMINISTIC DEMO - ORIGINAL DIAGNOSTIC SPRITE",
    )?;
    canvas
        .copy(
            sprite,
            None,
            FRect::new(demo.x as f32 - 16.0, demo.y as f32 - 16.0, 32.0, 32.0),
        )
        .map_err(|e| e.to_string())?;
    text(
        canvas,
        ink,
        16.0,
        416.0,
        "Arrows / D-pad / stick: move   Space / Start: pause   R / Back: reset",
    )?;
    text(
        canvas,
        ink,
        16.0,
        432.0,
        "N / South button: step       F11: fullscreen        Esc: exit",
    )?;
    text(
        canvas,
        if fullscreen { amber } else { good },
        16.0,
        452.0,
        if fullscreen {
            "Mouse input disabled in fullscreen."
        } else {
            "Windowed mode: click inside the arena to move the sprite."
        },
    )?;
    Ok(())
}
