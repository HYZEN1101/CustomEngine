//! Original content browser: one preview texture at a time, no bulk fighter loading.
use custom_engine::{
    catalog::Catalog,
    core::{LOGICAL_HEIGHT, LOGICAL_WIDTH, logical_point},
    diagnostics::Logger,
    sff::{Archive, Preview, expand_indexed},
};
use sdl3::{
    event::{Event, WindowEvent},
    gamepad::{Button, Gamepad},
    keyboard::Keycode,
    mouse::MouseButton,
    pixels::{Color, PixelFormat},
    render::{BlendMode, FPoint, FRect, ScaleMode, Texture, WindowCanvas, create_renderer},
    sys::{
        iostream::SDL_IOFromConstMem,
        pixels::SDL_PIXELFORMAT_INDEX8,
        render::SDL_LOGICAL_PRESENTATION_LETTERBOX,
        surface::{
            SDL_DestroySurface, SDL_LoadPNG_IO, SDL_LockSurface, SDL_Surface, SDL_UnlockSurface,
        },
    },
    video::FullscreenType,
};
use std::{
    collections::BTreeMap,
    thread,
    time::{Duration, Instant},
};

const PAGE: usize = 12;
fn ink() -> Color {
    Color::RGB(236, 239, 242)
}
fn muted() -> Color {
    Color::RGB(157, 170, 183)
}
fn accent() -> Color {
    Color::RGB(92, 223, 194)
}
fn warn() -> Color {
    Color::RGB(245, 178, 95)
}

struct Surface(*mut SDL_Surface);
impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: only this guard owns the non-null pointer returned by SDL.
        unsafe { SDL_DestroySurface(self.0) }
    }
}

pub(crate) fn png_indices(bytes: &[u8], w: u32, h: u32) -> Result<Vec<u8>, String> {
    // SAFETY: the stream borrows bytes for this synchronous call; closeio=true
    // closes the stream even on failure. PNG header and dimensions were bounded
    // by Archive::preview. SDL's decoder is for trusted local assets only.
    let raw = unsafe {
        let stream = SDL_IOFromConstMem(bytes.as_ptr().cast(), bytes.len());
        if stream.is_null() {
            return Err(sdl3::get_error().to_string());
        }
        SDL_LoadPNG_IO(stream, true)
    };
    if raw.is_null() {
        return Err(sdl3::get_error().to_string());
    }
    let surface = Surface(raw);
    // SAFETY: SDL returned a live unique surface, owned until the guard drops.
    unsafe {
        if !SDL_LockSurface(surface.0) {
            return Err(sdl3::get_error().to_string());
        }
        let result = (|| {
            let s = &*surface.0;
            if s.format != SDL_PIXELFORMAT_INDEX8
                || s.w != w as i32
                || s.h != h as i32
                || s.pitch < w as i32
                || s.pitch > 65_536
                || s.pixels.is_null()
            {
                return Err("SDL decoded an unexpected PNG pixel format".into());
            }
            let mut indices = Vec::with_capacity((w * h) as usize);
            let base = s.pixels.cast::<u8>();
            let pitch = s.pitch as usize;
            for y in 0..h as usize {
                // SDL owns at least pitch * h bytes; read only the valid row pixels.
                let row = std::slice::from_raw_parts(base.add(y * pitch), w as usize);
                indices.extend_from_slice(row);
            }
            Ok(indices)
        })();
        SDL_UnlockSurface(surface.0);
        result
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Sprites,
    Roster,
    Stages,
}
impl Tab {
    fn next(self) -> Self {
        match self {
            Self::Sprites => Self::Roster,
            Self::Roster => Self::Stages,
            Self::Stages => Self::Sprites,
        }
    }
}
struct Selection {
    tab: Tab,
    cursor: [usize; 3],
}
impl Selection {
    fn tab_index(&self) -> usize {
        match self.tab {
            Tab::Sprites => 0,
            Tab::Roster => 1,
            Tab::Stages => 2,
        }
    }
    fn index(&self) -> usize {
        self.cursor[self.tab_index()]
    }
    fn count(&self, catalog: &Catalog, archive: Option<&Archive>) -> usize {
        match self.tab {
            Tab::Sprites => archive.map_or(0, |a| a.sprites.len()),
            Tab::Roster => catalog.slots.len(),
            Tab::Stages => catalog.stages.len(),
        }
    }
    fn jump(&mut self, delta: isize, count: usize) {
        let i = self.tab_index();
        self.cursor[i] = self.cursor[i]
            .saturating_add_signed(delta)
            .min(count.saturating_sub(1));
    }
    fn select(&mut self, index: usize, count: usize) {
        let i = self.tab_index();
        self.cursor[i] = index.min(count.saturating_sub(1));
    }
}

fn label(
    canvas: &mut WindowCanvas,
    x: f32,
    y: f32,
    color: Color,
    value: &str,
    max: usize,
) -> Result<(), String> {
    let value: String = value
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
    canvas.set_draw_color(color);
    canvas
        .draw_debug_text(&value, FPoint::new(x, y))
        .map_err(|e| e.to_string())
}
fn rect(canvas: &mut WindowCanvas, color: Color, bounds: FRect) -> Result<(), String> {
    canvas.set_draw_color(color);
    canvas.fill_rect(bounds).map_err(|e| e.to_string())
}

pub fn run(
    catalog: &Catalog,
    software: bool,
    smoke_frames: Option<u32>,
    log: &mut Logger,
) -> Result<(), String> {
    log.info(catalog.summary());
    let mut error = String::new();
    let archive = catalog
        .sprite_archive
        .as_deref()
        .and_then(|p| match Archive::load(p) {
            Ok(a) => Some(a),
            Err(e) => {
                log.info(format!("Sprite archive: {e}"));
                error = e;
                None
            }
        });
    if archive.is_none() && error.is_empty() {
        error = "No screenpack sprite archive found".into();
    }
    let sdl = sdl3::init().map_err(|e| e.to_string())?;
    let video = sdl.video().map_err(|e| e.to_string())?;
    let create = |software: bool| {
        let window = video
            .window("Custom Engine - Content Studio", 960, 720)
            .position_centered()
            .resizable()
            .build()
            .map_err(|e| e.to_string())?;
        create_renderer(window, software.then_some(c"software")).map_err(|e| e.to_string())
    };
    let mut canvas = create(software).or_else(|e| {
        if software {
            Err(e)
        } else {
            log.info(format!("Renderer fallback: {e}"));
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
    let mut pump = sdl.event_pump().map_err(|e| e.to_string())?;
    let mouse = sdl.mouse();
    let pad_system = sdl.gamepad().ok();
    let mut pads: BTreeMap<u32, Gamepad> = BTreeMap::new();
    if let Some(system) = &pad_system {
        if let Ok(ids) = system.gamepads() {
            for id in ids {
                if let Ok(pad) = system.open(id) {
                    pads.insert(id.value(), pad);
                }
            }
        }
    }
    let first = archive
        .as_ref()
        .and_then(|a| (0..a.sprites.len()).find(|&i| a.can_preview(i)))
        .unwrap_or(0);
    let mut selection = Selection {
        tab: Tab::Sprites,
        cursor: [first, 0, 0],
    };
    let mut loaded = None;
    let mut texture: Option<(Texture<'_>, u32, u32)> = None;
    let mut frames = 0_u32;
    let mut fullscreen_requested = false;
    'running: loop {
        let frame_start = Instant::now();
        for event in pump.poll_iter() {
            let count = selection.count(catalog, archive.as_ref());
            let mut key = None;
            match event {
                Event::Quit { .. }
                | Event::Window {
                    win_event: WindowEvent::CloseRequested,
                    ..
                } => break 'running,
                Event::KeyDown {
                    keycode: Some(k),
                    repeat: false,
                    ..
                } => key = Some(k),
                Event::ControllerDeviceAdded { which, .. } => {
                    if let Some(system) = &pad_system {
                        if let std::collections::btree_map::Entry::Vacant(entry) = pads.entry(which)
                        {
                            if let Ok(pad) = system.open(sdl3::joystick::JoystickId::new(which)) {
                                entry.insert(pad);
                            }
                        }
                    }
                }
                Event::ControllerDeviceRemoved { which, .. } => {
                    pads.remove(&which);
                }
                Event::ControllerButtonDown { button, .. } => {
                    key = match button {
                        Button::DPadUp => Some(Keycode::Up),
                        Button::DPadDown => Some(Keycode::Down),
                        Button::DPadLeft => Some(Keycode::PageUp),
                        Button::DPadRight => Some(Keycode::PageDown),
                        Button::RightShoulder => Some(Keycode::Tab),
                        Button::Back => Some(Keycode::Escape),
                        _ => None,
                    };
                }
                Event::MouseButtonDown {
                    mouse_btn: MouseButton::Left,
                    x,
                    y,
                    ..
                } if !fullscreen_requested
                    && canvas.window().fullscreen_state() == FullscreenType::Off =>
                {
                    if let Some((x, y)) = logical_point(canvas.window().size(), x, y) {
                        if (61..94).contains(&y) {
                            selection.tab = match x {
                                16..=213 => Tab::Sprites,
                                221..=418 => Tab::Roster,
                                426..=623 => Tab::Stages,
                                _ => selection.tab,
                            };
                        } else if (16..=310).contains(&x)
                            && (124..124 + PAGE as i32 * 24).contains(&y)
                        {
                            let start = selection.index() / PAGE * PAGE;
                            let index = start + (y - 124) as usize / 24;
                            if index < count {
                                selection.select(index, count);
                            }
                        }
                    }
                }
                _ => {}
            }
            if let Some(key) = key {
                match key {
                    Keycode::Escape => break 'running,
                    Keycode::Tab => selection.tab = selection.tab.next(),
                    Keycode::Up => selection.jump(-1, count),
                    Keycode::Down => selection.jump(1, count),
                    Keycode::PageUp => selection.jump(-(PAGE as isize), count),
                    Keycode::PageDown => selection.jump(PAGE as isize, count),
                    Keycode::F11 => {
                        let next = !fullscreen_requested;
                        if canvas.window_mut().set_fullscreen(next).is_ok() {
                            fullscreen_requested = next;
                        }
                    }
                    _ => {}
                }
            }
        }
        let fullscreen =
            fullscreen_requested || canvas.window().fullscreen_state() != FullscreenType::Off;
        mouse.show_cursor(!fullscreen);
        // Drop old GPU texture before decoding a new preview. At most one texture
        // and one decoded sprite are resident, even for a very large roster.
        if selection.tab == Tab::Sprites {
            if loaded != Some(selection.index()) {
                texture = None;
                loaded = Some(selection.index());
                if let Some(a) = &archive {
                    let preview = (|| {
                        let (w, h) = a.dimensions(selection.index())?;
                        let (indices, palette) = match a.preview(selection.index())? {
                            Preview::Indexed { pixels, palette } => (pixels, palette),
                            Preview::Png { bytes, palette } => (png_indices(bytes, w, h)?, palette),
                        };
                        let rgba = expand_indexed(&indices, &palette)?;
                        let mut sprite = creator
                            .create_texture_static(PixelFormat::RGBA32, w, h)
                            .map_err(|e| e.to_string())?;
                        sprite
                            .update(None, &rgba, w as usize * 4)
                            .map_err(|e| e.to_string())?;
                        sprite.set_scale_mode(ScaleMode::Nearest);
                        sprite.set_blend_mode(BlendMode::Blend);
                        Ok::<_, String>((sprite, w, h))
                    })();
                    match preview {
                        Ok(t) => {
                            log.info(format!(
                                "Preview {} ready: {}x{}",
                                selection.index(),
                                t.1,
                                t.2
                            ));
                            texture = Some(t);
                            error.clear();
                        }
                        Err(e) => {
                            error = e;
                            log.info(format!("Preview {}: {error}", selection.index()));
                        }
                    }
                }
            }
        } else {
            texture = None;
            loaded = None;
        }
        draw(
            &mut canvas,
            catalog,
            archive.as_ref(),
            &selection,
            texture.as_ref(),
            &error,
            fullscreen,
        )?;
        if !canvas.present() {
            return Err(sdl3::get_error().to_string());
        }
        frames += 1;
        if smoke_frames.is_some_and(|n| frames >= n) {
            break;
        }
        if let Some(delay) = Duration::from_millis(16).checked_sub(frame_start.elapsed()) {
            thread::sleep(delay);
        }
    }
    mouse.show_cursor(true);
    if smoke_frames.is_some_and(|n| frames < n) {
        return Err("Content smoke test ended early".into());
    }
    log.info(format!("Content studio presented {frames} frames; closed."));
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw(
    canvas: &mut WindowCanvas,
    catalog: &Catalog,
    archive: Option<&Archive>,
    selection: &Selection,
    texture: Option<&(Texture<'_>, u32, u32)>,
    error: &str,
    fullscreen: bool,
) -> Result<(), String> {
    canvas.set_draw_color(Color::RGB(13, 18, 27));
    canvas.clear();
    label(
        canvas,
        16.,
        14.,
        accent(),
        "CUSTOM ENGINE     /     CONTENT STUDIO",
        76,
    )?;
    label(canvas, 16., 33., ink(), &catalog.name, 76)?;
    let totals = [
        archive.map_or(0, |a| a.sprites.len()),
        catalog.slots.len(),
        catalog.stages.len(),
    ];
    for (i, tab) in [Tab::Sprites, Tab::Roster, Tab::Stages]
        .into_iter()
        .enumerate()
    {
        let x = 16. + i as f32 * 205.;
        rect(
            canvas,
            if selection.tab == tab {
                Color::RGB(32, 78, 75)
            } else {
                Color::RGB(29, 37, 50)
            },
            FRect::new(x, 61., 198., 33.),
        )?;
        label(
            canvas,
            x + 12.,
            74.,
            ink(),
            &format!("{}  {}", ["ARTWORK", "ROSTER", "STAGES"][i], totals[i]),
            23,
        )?;
    }
    let count = selection.count(catalog, archive);
    let page = selection.index() / PAGE;
    label(
        canvas,
        16.,
        106.,
        muted(),
        &format!(
            "{} / {}   |   Page {}/{}",
            if count == 0 { 0 } else { selection.index() + 1 },
            count,
            page + 1,
            count.div_ceil(PAGE).max(1)
        ),
        36,
    )?;
    for i in page * PAGE..(page * PAGE + PAGE).min(count) {
        let y = 124. + (i % PAGE) as f32 * 24.;
        let active = selection.index() == i;
        rect(
            canvas,
            if active {
                Color::RGB(35, 75, 78)
            } else {
                Color::RGB(24, 32, 44)
            },
            FRect::new(16., y, 294., 22.),
        )?;
        let value = match selection.tab {
            Tab::Sprites => {
                let a = archive.ok_or("Missing sprite archive")?;
                let s = &a.sprites[i];
                format!(
                    "{:>3},{:<3}   {}x{}  {}",
                    s.group,
                    s.number,
                    s.width,
                    s.height,
                    if a.can_preview(i) { "preview" } else { "index" }
                )
            }
            Tab::Roster => {
                let s = &catalog.slots[i];
                format!(
                    "{:03}  {}",
                    i + 1,
                    if s.empty {
                        "(empty)"
                    } else {
                        s.reference.as_str()
                    }
                )
            }
            Tab::Stages => format!("{:03}  {}", i + 1, catalog.stages[i].reference),
        };
        label(
            canvas,
            24.,
            y + 7.,
            if active { ink() } else { muted() },
            &value,
            34,
        )?;
    }
    rect(
        canvas,
        Color::RGB(24, 32, 44),
        FRect::new(322., 106., 302., 306.),
    )?;
    match selection.tab {
        Tab::Sprites => {
            label(canvas, 334., 119., accent(), "SPRITE PREVIEW", 34)?;
            // Neutral checkerboard makes transparent pixels visible.
            for row in 0..14 {
                for col in 0..17 {
                    rect(
                        canvas,
                        if (row + col) % 2 == 0 {
                            Color::RGB(45, 50, 59)
                        } else {
                            Color::RGB(33, 38, 47)
                        },
                        FRect::new(337. + col as f32 * 16., 143. + row as f32 * 16., 16., 16.),
                    )?;
                }
            }
            if let Some((sprite, w, h)) = texture {
                let scale = (272. / *w as f32).min(224. / *h as f32).min(4.);
                let (dw, dh) = (*w as f32 * scale, *h as f32 * scale);
                canvas
                    .copy(
                        sprite,
                        None,
                        FRect::new(473. - dw / 2., 255. - dh / 2., dw, dh),
                    )
                    .map_err(|e| e.to_string())?;
            } else {
                rect(
                    canvas,
                    Color::RGB(13, 18, 27),
                    FRect::new(337., 230., 272., 55.),
                )?;
                label(canvas, 343., 244., warn(), "Preview unavailable", 33)?;
                label(canvas, 343., 261., muted(), error, 33)?;
            }
            if let Some(s) = archive.and_then(|a| a.sprites.get(selection.index())) {
                label(
                    canvas,
                    334.,
                    379.,
                    ink(),
                    &format!("Axis: {}, {}   Format: {}", s.axis_x, s.axis_y, s.format),
                    35,
                )?;
            }
        }
        Tab::Roster => {
            label(canvas, 334., 119., accent(), "CHARACTER MANIFEST", 34)?;
            if let Some(s) = catalog.slots.get(selection.index()) {
                label(canvas, 334., 148., ink(), &s.reference, 35)?;
                label(
                    canvas,
                    334.,
                    174.,
                    if s.resolved.is_some() {
                        accent()
                    } else {
                        warn()
                    },
                    if s.empty {
                        "Empty slot"
                    } else if s.resolved.is_some() {
                        "Definition found"
                    } else {
                        "Definition unresolved"
                    },
                    34,
                )?;
                label(
                    canvas,
                    334.,
                    199.,
                    muted(),
                    &format!(
                        "Arcade order: {}",
                        s.order.map_or("default".into(), |o| o.to_string())
                    ),
                    35,
                )?;
                label(
                    canvas,
                    334.,
                    232.,
                    muted(),
                    "Sprites not loaded at startup.",
                    35,
                )?;
            }
        }
        Tab::Stages => {
            label(canvas, 334., 119., accent(), "STAGE MANIFEST", 34)?;
            if let Some(s) = catalog.stages.get(selection.index()) {
                label(canvas, 334., 148., ink(), &s.reference, 35)?;
                label(
                    canvas,
                    334.,
                    174.,
                    if s.resolved.is_some() {
                        accent()
                    } else {
                        warn()
                    },
                    if s.resolved.is_some() {
                        "Definition found"
                    } else {
                        "Definition unresolved"
                    },
                    35,
                )?;
                label(
                    canvas,
                    334.,
                    232.,
                    muted(),
                    "Stage renderer is not ready yet.",
                    35,
                )?;
            }
        }
    }
    label(
        canvas,
        16.,
        428.,
        ink(),
        "Tab: switch  Up/Down: browse  PgUp/PgDn: page  F11: screen  Esc: exit",
        76,
    )?;
    label(
        canvas,
        16.,
        450.,
        muted(),
        if fullscreen {
            "Mouse disabled in fullscreen"
        } else {
            "Windowed: click tabs or rows"
        },
        76,
    )?;
    Ok(())
}
