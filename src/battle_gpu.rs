//! Native SDL renderer: texture allocation/upload occurs only on the UI thread.
//! Cache keys use stable bitmap identities and immutable palette addresses
//! for one workbench. No pointers are dereferenced via keys.
use custom_engine::{
    scene::StageBlend,
    stage_scene::{ColorFx, NativeDraw, NativeQuad},
};
use sdl3::sys::{blendmode::*, render::SDL_SetTextureBlendMode};
use sdl3::{
    pixels::{Color, FColor, PixelFormat},
    render::{
        FPoint, FRect, ScaleMode, Texture, TextureCreator, Vertex, VertexIndices, WindowCanvas,
    },
    video::WindowContext,
};
use std::collections::HashMap;

const TEXTURE_BYTES: usize = 96 * 1024 * 1024;
const TEXTURE_ENTRIES: usize = 1024;
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    bitmap: u64,
    palette: usize,
    mask: bool,
    blend: u32,
    fx: ColorFx,
    baked_brightness: u8,
}
impl Key {
    fn new(draw: &NativeDraw<'_>) -> Self {
        let blend = match draw.mode {
            StageBlend::Normal => 0,
            StageBlend::Sub => 1,
            StageBlend::Add(s, d) => 2 + (u32::from(s) << 10) + u32::from(d),
        };
        Self {
            bitmap: draw.bitmap.cache_id(),
            palette: draw.palette.map_or(0, |p| p.as_ptr() as usize),
            mask: draw.mask,
            blend,
            fx: draw.color_fx,
            baked_brightness: if draw.color_fx == ColorFx::default() {
                255
            } else {
                draw.brightness
            },
        }
    }
}
struct Entry<'a> {
    texture: Texture<'a>,
    bytes: usize,
    used: u64,
}
/// Destination attenuation is alpha-dependent, even for SFF truecolor.
/// For arbitrary AS factors encode premultiplied source and attenuation into
/// texture channels once, not per screen pixel. Rounding can differ by 1–2
/// levels from the integer CPU reference. Subtraction uses reverse subtract.
fn texture_pixels(draw: &NativeDraw<'_>) -> (Vec<u8>, SDL_BlendMode) {
    let mut rgba = draw.bitmap.native_rgba(draw.mask, draw.palette);
    // Tint source texels before alpha/blend encoding, never the entire
    // composited viewport. Untinted draws keep cheap vertex brightness.
    if draw.color_fx != ColorFx::default() {
        for pixel in rgba.chunks_exact_mut(4) {
            if pixel[3] == 0 {
                continue;
            }
            let mut p = [pixel[0], pixel[1], pixel[2], pixel[3]];
            for c in &mut p[..3] {
                *c = ((u16::from(*c) * u16::from(draw.brightness) + 127) / 255) as u8;
            }
            pixel.copy_from_slice(&draw.color_fx.apply(p));
        }
    }
    let mode = match draw.mode {
        StageBlend::Normal => SDL_BLENDMODE_BLEND,
        StageBlend::Add(256, 256) => SDL_BLENDMODE_ADD,
        StageBlend::Add(src, dst) => {
            for p in rgba.chunks_exact_mut(4) {
                let a = u32::from(p[3]);
                for c in &mut p[..3] {
                    *c = ((u32::from(*c) * a * u32::from(src) + 32640) / 65280).min(255) as u8;
                }
                p[3] = ((a * (256 - u32::from(dst)) + 128) / 256) as u8;
            }
            SDL_BLENDMODE_BLEND_PREMULTIPLIED
        }
        StageBlend::Sub => SDL_ComposeCustomBlendMode(
            SDL_BLENDFACTOR_SRC_ALPHA,
            SDL_BLENDFACTOR_ONE,
            SDL_BLENDOPERATION_REV_SUBTRACT,
            SDL_BLENDFACTOR_ZERO,
            SDL_BLENDFACTOR_ONE,
            SDL_BLENDOPERATION_ADD,
        ),
    };
    (rgba, mode)
}

pub struct NativeRenderer<'a> {
    creator: &'a TextureCreator<WindowContext>,
    entries: HashMap<Key, Entry<'a>>,
    bytes: usize,
    frame: u64,
    uploads: u64,
    evictions: u64,
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
}
impl<'a> NativeRenderer<'a> {
    pub fn new(creator: &'a TextureCreator<WindowContext>) -> Self {
        Self {
            creator,
            entries: HashMap::new(),
            bytes: 0,
            frame: 0,
            uploads: 0,
            evictions: 0,
            vertices: Vec::new(),
            indices: Vec::new(),
        }
    }
    pub fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }
    pub fn stats(&self) -> (usize, usize, u64, u64) {
        (self.entries.len(), self.bytes, self.uploads, self.evictions)
    }
    fn ensure(&mut self, draw: &NativeDraw<'_>) -> Result<Key, String> {
        let key = Key::new(draw);
        if let Some(entry) = self.entries.get_mut(&key) {
            entry.used = self.frame;
            return Ok(key);
        }
        let (w, h) = draw.bitmap.size();
        let bytes = (w as usize)
            .checked_mul(h as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or("Native texture dimensions overflow")?;
        if bytes > TEXTURE_BYTES {
            return Err("Single native texture exceeds GPU cache budget".into());
        }
        while self.bytes + bytes > TEXTURE_BYTES || self.entries.len() >= TEXTURE_ENTRIES {
            // Never evict a texture already used in this frame. If the
            // visible working set itself exceeds capacity, fall back instead
            // of thrashing/uploads every frame.
            let victim = self
                .entries
                .iter()
                .filter(|(_, v)| v.used != self.frame)
                .min_by_key(|(_, v)| v.used)
                .map(|(k, _)| *k)
                .ok_or("Visible native textures exceed GPU cache budget")?;
            self.bytes -= self.entries.remove(&victim).unwrap().bytes;
            self.evictions += 1;
        }
        let (rgba, blend) = texture_pixels(draw);
        let mut texture = self
            .creator
            .create_texture_static(PixelFormat::RGBA32, w, h)
            .map_err(|e| e.to_string())?;
        texture.set_scale_mode(ScaleMode::Nearest);
        // The wrapper's BlendMode enum does not represent every SDL3 mode.
        // Unlike its setter, the raw SDL result can report unsupported modes.
        // SAFETY: texture is valid, exclusively owned on the render thread.
        if !unsafe { SDL_SetTextureBlendMode(texture.raw(), blend) } {
            return Err(format!(
                "SDL renderer does not support stage blend {:?}: {}",
                draw.mode,
                sdl3::get_error()
            ));
        }
        texture
            .update(None, &rgba, w as usize * 4)
            .map_err(|e| e.to_string())?;
        self.entries.insert(
            key,
            Entry {
                texture,
                bytes,
                used: self.frame,
            },
        );
        self.bytes += bytes;
        self.uploads += 1;
        Ok(key)
    }

    pub fn render(
        &mut self,
        canvas: &mut WindowCanvas,
        viewport: FRect,
        local: (f32, f32),
        background: [u8; 3],
        draws: &[NativeDraw<'_>],
    ) -> Result<(), String> {
        self.frame = self.frame.wrapping_add(1);
        // Mark every already-resident texture needed this frame before
        // allocating new ones. Otherwise LRU could evict one of the later
        // draws and re-upload it unnecessarily.
        for draw in draws {
            if let Some(entry) = self.entries.get_mut(&Key::new(draw)) {
                entry.used = self.frame;
            }
        }
        // Resolve all textures before submitting any commands, so a failure
        // before presentation can cleanly use the reference renderer instead.
        let keys = draws
            .iter()
            .map(|d| self.ensure(d))
            .collect::<Result<Vec<_>, _>>()?;
        canvas.set_draw_color(Color::RGB(background[0], background[1], background[2]));
        canvas.fill_rect(viewport).map_err(|e| e.to_string())?;
        let clip = sdl3::rect::Rect::new(
            viewport.x.ceil() as i32,
            viewport.y.ceil() as i32,
            (viewport.x + viewport.w).floor().max(viewport.x.ceil()) as u32
                - viewport.x.ceil().max(0.) as u32,
            (viewport.y + viewport.h).floor().max(viewport.y.ceil()) as u32
                - viewport.y.ceil().max(0.) as u32,
        );
        let rotated = draws
            .iter()
            .any(|d| d.quads.iter().any(|q| q.rotation.is_some()));
        let old_clip = canvas.clip_rect();
        let render = (|| -> Result<(), String> {
            for (draw, key) in draws.iter().zip(keys) {
                if rotated {
                    canvas.set_clip_rect(if draw.quads.iter().any(|q| q.rotation.is_some()) {
                        clip.into()
                    } else {
                        old_clip
                    });
                }
                self.vertices.clear();
                self.indices.clear();
                // Axis-aligned quads are clipped by the shared command builder;
                // rotated ones use the renderer's viewport clip.
                // SDL scales logical geometry without an intermediate framebuffer.
                for q in &draw.quads {
                    push_quad(
                        &mut self.vertices,
                        &mut self.indices,
                        *q,
                        viewport,
                        local,
                        if draw.color_fx == ColorFx::default() {
                            draw.brightness
                        } else {
                            255
                        },
                    );
                }
                if !self.indices.is_empty() {
                    canvas
                        .render_geometry(
                            &self.vertices,
                            Some(&self.entries[&key].texture),
                            VertexIndices::U32(&self.indices),
                        )
                        .map_err(|e| e.to_string())?;
                }
            }
            Ok(())
        })();
        if rotated {
            canvas.set_clip_rect(old_clip);
        }
        render
    }
}
fn push_quad(
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u32>,
    q: NativeQuad,
    v: FRect,
    local: (f32, f32),
    brightness: u8,
) {
    let brightness = f32::from(brightness) / 255.;
    let [x0, y0, x1, y1] = q.rect;
    let [u0, v0, u1, v1] = q.uv;
    let base = vertices.len() as u32;
    for (x, y, u, t) in [
        (x0, y0, u0, v0),
        (x1, y0, u1, v0),
        (x1, y1, u1, v1),
        (x0, y1, u0, v1),
    ] {
        let (x, y) = q.rotation.map_or((x, y), |r| {
            custom_engine::stage_scene::rotate_point(x, y, r)
        });
        vertices.push(Vertex {
            position: FPoint::new(v.x + x / local.0 * v.w, v.y + y / local.1 * v.h),
            color: FColor::RGBA(brightness, brightness, brightness, 1.),
            tex_coord: FPoint::new(u, t),
        });
    }
    indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use custom_engine::stage_scene::Bitmap;

    fn draw<'a>(
        b: &'a Bitmap,
        palette: Option<&'a [[u8; 4]]>,
        mode: StageBlend,
        rect: [f32; 4],
        uv: [f32; 4],
    ) -> NativeDraw<'a> {
        NativeDraw {
            brightness: 255,
            color_fx: Default::default(),
            bitmap: b,
            palette,
            mode,
            mask: true,
            quads: vec![NativeQuad {
                rect,
                uv,
                rotation: None,
            }],
        }
    }
    #[test]
    fn stage_tint_is_cached_separately_from_unmodified_intro_art() {
        let b = Bitmap::rgba(2, 1, (0, 0), vec![255, 128, 64, 255, 1, 2, 3, 0]).unwrap();
        let mut d = draw(&b, None, StageBlend::Normal, [0.; 4], [0.; 4]);
        let clean = Key::new(&d);
        d.color_fx.mul = [100; 3];
        assert!(clean != Key::new(&d));
        assert_eq!(texture_pixels(&d).0, [99, 50, 25, 255, 1, 2, 3, 0]);
        let tinted = Key::new(&d);
        d.brightness = 128;
        assert!(tinted != Key::new(&d));
        assert_eq!(texture_pixels(&d).0, [50, 25, 12, 255, 1, 2, 3, 0]);
        d.color_fx = Default::default();
        assert!(clean == Key::new(&d));
        assert_eq!(texture_pixels(&d).0, [255, 128, 64, 255, 1, 2, 3, 0]);
    }
    #[test]
    fn blend_upload_encodes_source_factor_and_destination_attenuation() {
        let b = Bitmap::rgba(2, 1, (0, 0), vec![200, 100, 50, 128, 255, 255, 255, 0]).unwrap();
        let d = draw(
            &b,
            None,
            StageBlend::Add(128, 128),
            [0., 0., 2., 1.],
            [0., 0., 1., 1.],
        );
        let (rgba, mode) = texture_pixels(&d);
        assert!(mode == SDL_BLENDMODE_BLEND_PREMULTIPLIED);
        assert_eq!(rgba, [50, 25, 13, 64, 0, 0, 0, 0]);
        let normal = draw(
            &b,
            None,
            StageBlend::Normal,
            [0., 0., 2., 1.],
            [0., 0., 1., 1.],
        );
        assert_eq!(
            texture_pixels(&normal).0,
            [200, 100, 50, 128, 255, 255, 255, 0]
        );
    }

    #[test]
    #[ignore = "requires SDL dummy video driver"]
    fn native_texture_pixels_and_cache() {
        let sdl = sdl3::init().unwrap();
        let video = sdl.video().unwrap();
        let window = video
            .window("Original GPU fixture", 64, 64)
            .build()
            .unwrap();
        let mut canvas = sdl3::render::create_renderer(window, Some(c"software")).unwrap();
        let creator = canvas.texture_creator();
        let mut renderer = NativeRenderer::new(&creator);
        let mut normal = vec![[0; 4]; 256];
        normal[1] = [200, 20, 30, 255];
        let mut alt = normal.clone();
        alt[1] = [20, 200, 50, 255];
        let b = Bitmap::indexed(2, 1, (0, 0), vec![0, 1], normal).unwrap();
        let fine = Bitmap::rgba(
            4,
            1,
            (0, 0),
            vec![
                10, 20, 30, 255, 50, 60, 70, 255, 90, 100, 110, 255, 130, 140, 150, 255,
            ],
        )
        .unwrap();
        let a = draw(
            &b,
            None,
            StageBlend::Normal,
            [0., 0., 32., 32.],
            [0., 0., 1., 1.],
        );
        let c = draw(
            &b,
            Some(&alt),
            StageBlend::Normal,
            [32., 0., 64., 32.],
            [1., 0., 0., 1.],
        );
        let d = draw(
            &fine,
            None,
            StageBlend::Normal,
            [0., 32., 64., 64.],
            [0., 0., 1., 1.],
        );
        let draws = [a, c, d];
        let viewport = FRect::new(0., 0., 64., 64.);
        renderer
            .render(&mut canvas, viewport, (64., 64.), [4, 5, 6], &draws)
            .unwrap();
        let surface = canvas
            .read_pixels(None)
            .unwrap()
            .convert_format(PixelFormat::RGBA32)
            .unwrap();
        let stride = surface.pitch() as usize;
        surface.with_lock(|bytes| {
            let pixel = |x: usize, y: usize| {
                let i = y * stride + x * 4;
                &bytes[i..i + 3]
            };
            assert_eq!(pixel(8, 8), [4, 5, 6]);
            assert_eq!(pixel(24, 8), [200, 20, 30]);
            assert_eq!(pixel(40, 8), [20, 200, 50]);
            assert_eq!(pixel(56, 8), [4, 5, 6]);
            for (x, col) in [
                (8, [10, 20, 30]),
                (24, [50, 60, 70]),
                (40, [90, 100, 110]),
                (56, [130, 140, 150]),
            ] {
                assert_eq!(pixel(x, 48), col);
            }
        });
        assert_eq!(renderer.stats(), (3, 32, 3, 0));
        assert!(canvas.present());
        renderer
            .render(&mut canvas, viewport, (64., 64.), [4, 5, 6], &draws)
            .unwrap();
        assert_eq!(renderer.stats(), (3, 32, 3, 0));
        renderer.clear();
        assert_eq!(renderer.stats().1, 0);
    }
}
