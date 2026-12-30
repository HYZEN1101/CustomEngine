mod support;
use custom_engine::{
    battle::{BattleLayout, BattleState, FighterAsset, FighterGeometry, Stance, VisualInput},
    catalog::Def,
    palette::PaletteBank,
    preview_disk::Pixels,
    scene::{Frame, SpriteId, StageBlend, animation},
    sprite_file::Id,
    stage_scene::{
        BattleSurface, Bitmap, Camera, StageDefinition, StageInstance, StageScene, WorldSprite,
    },
};
fn solid(w: u32, h: u32, axis: (i16, i16), color: [u8; 4]) -> Bitmap {
    Bitmap::rgba(w, h, axis, color.repeat((w * h) as usize)).unwrap()
}
fn pixel(p: &Pixels, x: usize, y: usize) -> [u8; 4] {
    let i = (y * p.width as usize + x) * 4;
    p.rgba[i..i + 4].try_into().unwrap()
}
fn frame() -> Frame {
    Frame {
        sprite: Some(SpriteId(0, 0)),
        x: 0,
        y: 0,
        duration: 1,
        flip_x: false,
        flip_y: false,
        blend: None,
        stage_blend: None,
    }
}
fn scene(def: &Def, decode: impl FnMut(Id) -> Result<Bitmap, String>) -> StageScene {
    StageScene::load_battle(StageDefinition::parse(def), decode, || false).unwrap()
}
#[test]
fn foreground_stays_above_native_sprite_even_when_stage_is_static() {
    let d = Def::parse(
        "[StageInfo]\nlocalcoord=320,240\nzoffset=200\n[BG front]\nlayerno=1\nspriteno=1,0\nstart=-1,198\n[BG back]\nspriteno=0,0\nstart=0,0",
    );
    let s = scene(&d, |id| {
        Ok(if id.0 == 0 {
            solid(320, 240, (160, 0), [20, 30, 40, 255])
        } else {
            solid(2, 2, (0, 0), [230, 40, 20, 255])
        })
    });
    let b = solid(4, 4, (2, 4), [20, 200, 50, 255]);
    let a = WorldSprite {
        brightness: 255,
        color_fx: Default::default(),
        all_fx: Default::default(),
        ontop: false,
        angle: 0.,
        bitmap: &b,
        frame: frame(),
        position: (0., 0.),
        scale: (1., 1.),
        facing: 1,
        palette: None,
    };
    let state = StageInstance::new(&s);
    let mut surface = BattleSurface::new(&s);
    let image = surface.render(&state, s.camera(), &[a]).unwrap();
    assert_eq!((image.width, image.height), (320, 240));
    assert_eq!(pixel(&image, 158, 196), [20, 200, 50, 255]);
    assert_eq!(pixel(&image, 159, 198), [230, 40, 20, 255]);
    assert_eq!(pixel(&image, 158, 200), [20, 30, 40, 255]);
    let top = WorldSprite { ontop: true, ..a };
    let top_image = surface.render(&state, s.camera(), &[top]).unwrap();
    assert_eq!(pixel(&top_image, 159, 198), [20, 200, 50, 255]);
    let draws = s.native_draws(&state, s.camera(), &[top]).unwrap();
    assert!(std::ptr::eq(draws.last().unwrap().bitmap, &b));
    let second = surface.render(&state, s.camera(), &[]).unwrap();
    assert_eq!(pixel(&second, 158, 196), [20, 30, 40, 255]); // no stale actor
    assert_eq!(pixel(&second, 159, 198), [230, 40, 20, 255]);
    let mut state = state;
    state.hidden_layers = [true, true];
    let hidden = surface.render(&state, s.camera(), &[a]).unwrap();
    assert_eq!(pixel(&hidden, 159, 198), [20, 200, 50, 255]);
    assert_eq!(pixel(&hidden, 158, 200), [0, 0, 0, 255]);
    assert_eq!(s.native_draws(&state, s.camera(), &[a]).unwrap().len(), 1);
    state.hidden_layers = [false, true];
    let restored = surface.render(&state, s.camera(), &[]).unwrap();
    assert_eq!(pixel(&restored, 159, 198), [20, 30, 40, 255]);
}
#[test]
fn projection_preserves_axes_facing_local_scale_and_camera() {
    let b = solid(5, 8, (1, 7), [10, 20, 30, 255]);
    let mut f = frame();
    f.x = 3;
    f.y = -2;
    let camera = Camera {
        x: 10.,
        y: -2.,
        zoom: 2.,
    };
    let a = WorldSprite {
        brightness: 255,
        color_fx: Default::default(),
        all_fx: Default::default(),
        ontop: false,
        angle: 0.,
        bitmap: &b,
        frame: f,
        position: (20., 0.),
        scale: (1., 1.),
        facing: 1,
        palette: None,
    };
    let p = a.project((320., 240.), 200., camera);
    assert_eq!(p.origin, (180., 204.));
    assert_eq!(p.rect, (184., 186., 10., 16.));
    let mut a = a;
    a.facing = -1;
    let p = a.project((320., 240.), 200., camera);
    assert!(p.flip_x);
    assert_eq!(p.rect, (166., 186., 10., 16.));
    a.frame.flip_x = true;
    let p = a.project((320., 240.), 200., camera);
    assert!(!p.flip_x);
    assert_eq!(p.rect, (172., 186., 10., 16.));
    let geometry = FighterGeometry::parse(
        &Def::parse("[Info]\nlocalcoord=640,480"),
        Some(&Def::parse("[Size]\nxscale=1.5\nyscale=2")),
    );
    assert_eq!(geometry.stage_scale(320.), (0.75, 1.));
}
#[test]
fn indexed_actor_palette_and_exact_blend_are_per_instance() {
    let d = Def::parse("[StageInfo]\nlocalcoord=320,240\nzoffset=200\n[BG back]\nspriteno=0,0");
    let s = scene(&d, |_| Ok(solid(320, 240, (160, 0), [100, 100, 100, 255])));
    let mut normal = vec![[0; 4]; 256];
    normal[1] = [20, 30, 40, 255];
    let mut alt = normal.clone();
    alt[1] = [70, 80, 90, 255];
    let b = Bitmap::indexed(2, 1, (0, 1), vec![0, 1], normal).unwrap();
    let mut f = frame();
    f.stage_blend = Some(StageBlend::Add(256, 128));
    let a = WorldSprite {
        brightness: 255,
        color_fx: Default::default(),
        all_fx: Default::default(),
        ontop: false,
        angle: 0.,
        bitmap: &b,
        frame: f,
        position: (-10., 0.),
        scale: (1., 1.),
        facing: 1,
        palette: Some(&alt),
    };
    let b = WorldSprite {
        ontop: false,
        angle: 0.,
        position: (10., 0.),
        palette: None,
        ..a
    };
    let state = StageInstance::new(&s);
    let image = BattleSurface::new(&s)
        .render(&state, s.camera(), &[a, b])
        .unwrap();
    assert_eq!(pixel(&image, 150, 199), [100, 100, 100, 255]);
    assert_eq!(pixel(&image, 151, 199), [120, 130, 140, 255]);
    assert_eq!(pixel(&image, 171, 199), [70, 80, 90, 255]);
}
#[test]
fn moving_camera_rebuilds_static_background_correctly() {
    let d = Def::parse(
        "[StageInfo]\nlocalcoord=320,240\nzoffset=200\n[BG back]\nspriteno=0,0\nstart=0,0",
    );
    let s = scene(&d, |_| Ok(solid(20, 20, (10, 0), [255, 30, 20, 255])));
    let state = StageInstance::new(&s);
    let mut surface = BattleSurface::new(&s);
    let first = surface.render(&state, s.camera(), &[]).unwrap();
    assert_eq!(pixel(&first, 160, 0), [255, 30, 20, 255]);
    let camera = Camera {
        x: 20.,
        ..s.camera()
    };
    let next = surface.render(&state, camera, &[]).unwrap();
    assert_eq!(pixel(&next, 160, 0), [0, 0, 0, 255]);
    assert_eq!(pixel(&next, 140, 0), [255, 30, 20, 255]);
}
#[test]
fn world_tick_and_reset_use_stage_spawn_and_bounded_motion() {
    let d = Def::parse(
        "[StageInfo]\nlocalcoord=320,240\n[PlayerInfo]\np1startx=-4\np2startx=4\np1starty=-2\nleftbound=-20\nrightbound=20\n[Camera]\nboundleft=-10\nboundright=10\nboundhigh=-6\nboundlow=0\n[BG back]\nspriteno=0,0",
    );
    let s = scene(&d, |_| Ok(solid(1, 1, (0, 0), [1, 2, 3, 255])));
    let layout = BattleLayout::parse(&d, &s);
    let mut state = BattleState::new(&s, layout);
    assert_eq!(state.positions, [(-4., -2.), (4., 0.)]);
    state.manual_camera = true;
    state.advance(
        &s,
        layout,
        VisualInput {
            horizontal: [1, -1],
            camera_x: 1,
            camera_y: -1,
        },
        100,
    );
    assert_eq!(state.tick, 8);
    assert_eq!(state.stage.tick(), 8);
    assert_eq!(state.positions, [(12., -2.), (-12., 0.)]);
    assert_eq!(state.facing, [-1, 1]);
    assert_eq!(state.camera.x, 10.);
    assert_eq!(state.camera.y, -6.);
    let reset = BattleState::new(&s, layout);
    assert_eq!(reset.tick, 0);
    assert_eq!(reset.positions, layout.spawn);
    assert_eq!(reset.camera, layout.camera);
}
#[test]
fn raw_idle_deduplicates_native_sprites_and_preserves_blank_frames() {
    let air = Def::parse("[Begin Action 0]\n0,0,0,0,2\n-1,0,0,0,2\n0,0,0,0,-1,H");
    let mut reads = 0;
    let stance = Stance::load(
        0,
        animation(&air, 0).unwrap(),
        |_| {
            reads += 1;
            Ok((solid(101, 99, (33, 85), [200, 40, 30, 255]), false))
        },
        || false,
    )
    .unwrap();
    assert_eq!(reads, 1);
    assert_eq!(stance.bytes(), 101 * 99 * 4);
    let asset = FighterAsset {
        name: "Original".into(),
        geometry: FighterGeometry {
            local_width: 320.,
            scale: (1., 1.),
        },
        palette: PaletteBank::default(),
        stance,
    };
    assert_eq!(
        asset
            .pose(0, 320., (0., 0.), 1, None)
            .unwrap()
            .bitmap
            .size(),
        (101, 99)
    );
    assert!(asset.pose(2, 320., (0., 0.), 1, None).is_none());
    assert!(
        asset
            .pose(10000, 320., (0., 0.), 1, None)
            .unwrap()
            .frame
            .flip_x
    );
    assert!(
        Stance::load(
            0,
            animation(&air, 0).unwrap(),
            |_| panic!("cancelled decode"),
            || true
        )
        .is_err()
    );
}

#[test]
fn automatic_camera_keeps_axes_inside_stage_screen_margins_and_bounds() {
    let d = Def::parse(
        "[StageInfo]\nlocalcoord=320,240\nzoffset=200\n[PlayerInfo]\np1startx=-70\np2startx=70\nleftbound=-1000\nrightbound=1000\n[Camera]\nboundleft=-200\nboundright=200\nboundhigh=-40\nboundlow=120\nzoomin=1.2\nzoomout=0.75\n[Bound]\nscreenleft=24\nscreenright=30\n[BG back]\nspriteno=0,0",
    );
    let scene = scene(&d, |_| Ok(solid(1, 1, (0, 0), [0, 0, 0, 255])));
    let layout = BattleLayout::parse(&d, &scene);
    let mut state = BattleState::new(&scene, layout);
    let inputs = [[-1, 1], [1, 1], [-1, -1], [1, -1], [1, 0], [0, -1]];
    for h in inputs {
        for _ in 0..160 {
            state.advance(
                &scene,
                layout,
                VisualInput {
                    horizontal: h,
                    camera_x: 1,
                    camera_y: 1,
                },
                1,
            );
            assert!(state.camera.x >= -200. && state.camera.x <= 200.);
            assert_eq!(state.camera.y, 0.);
            assert!((0.75..=1.2).contains(&state.camera.zoom));
            for p in state.positions {
                let x = custom_engine::stage_scene::project_origin(
                    scene.localcoord(),
                    scene.ground(),
                    state.camera,
                    p,
                )
                .0;
                assert!(
                    (23.99..=290.01).contains(&x),
                    "x={x} camera={:?} positions={:?}",
                    state.camera,
                    state.positions
                );
            }
        }
    }
    state.zoom_by(layout, 100.);
    assert!(state.camera.zoom <= 1.2);
    state.manual_camera = true;
    for _ in 0..20 {
        state.advance(
            &scene,
            layout,
            VisualInput {
                camera_y: 1,
                ..Default::default()
            },
            8,
        );
    }
    assert_eq!(
        state.camera.y, 0.,
        "do not expose scenery below authored ground"
    );
    state.zoom_by(layout, -100.);
    assert_eq!(state.camera.zoom, 0.75);
}

#[test]
fn native_plan_preserves_cpu_order_clip_tiles_parallax_and_flips() {
    let d = Def::parse(
        "[StageInfo]\nlocalcoord=320,240\nzoffset=200\n[BG base]\nspriteno=0,0\nstart=-160,0\ntile=1,1\ntilespacing=1,-1\n[BG parallax]\ntype=parallax\nspriteno=1,0\nstart=0,190\nxscale=1,2\ntile=1,0\nwindow=100,180,219,199\n[BG front]\nlayerno=1\ntype=anim\nactionno=5\nstart=-3,197\n[Begin Action 5]\n2,0,0,0,-1,H",
    );
    let s = scene(&d, |id| {
        let (w, h) = match id.0 {
            0 => (13, 11),
            1 => (23, 10),
            _ => (7, 4),
        };
        let data = (0..w * h)
            .flat_map(|i| {
                [
                    id.0 as u8 * 80 + 10,
                    (i % w * 9) as u8,
                    (i / w * 11) as u8,
                    255,
                ]
            })
            .collect();
        Bitmap::rgba(w, h, (0, 0), data)
    });
    let actor_bitmap = solid(8, 8, (4, 8), [255, 0, 25, 255]);
    let actor = WorldSprite {
        brightness: 255,
        color_fx: Default::default(),
        all_fx: Default::default(),
        ontop: false,
        angle: 0.,
        bitmap: &actor_bitmap,
        frame: frame(),
        position: (0., 0.),
        scale: (1., 1.),
        facing: -1,
        palette: None,
    };
    let state = StageInstance::new(&s);
    let camera = Camera {
        x: 5.25,
        y: 0.,
        zoom: 1.,
    };
    let cpu = BattleSurface::new(&s)
        .render(&state, camera, &[actor])
        .unwrap();
    let draws = s.native_draws(&state, camera, &[actor]).unwrap();
    assert_eq!(draws.len(), 4);
    assert!(std::ptr::eq(draws[2].bitmap, &actor_bitmap));
    assert!(draws[2].quads[0].uv[0] > draws[2].quads[0].uv[2]);
    // Independently rasterize command UVs at reference pixel centers.
    // This compares the shared camera and per-layer clipping, spacing, flip
    // and painter order without needing a particular SDL driver.
    let mut out = [0, 0, 0, 255].repeat(320 * 240);
    for draw in &draws {
        let tex = draw.bitmap.native_rgba(draw.mask, draw.palette);
        let (w, h) = draw.bitmap.size();
        for q in &draw.quads {
            let [l, t, r, b] = q.rect;
            let [u, v, u1, v1] = q.uv;
            assert!(l >= 0. && t >= 0. && r <= 320. && b <= 240.);
            for y in t.floor() as usize..(b.ceil() as usize).min(240) {
                let py = y as f32 + 0.5;
                if py < t || py >= b {
                    continue;
                }
                let iy = ((v + (v1 - v) * (py - t) / (b - t)) * h as f32)
                    .floor()
                    .clamp(0., h as f32 - 1.) as usize;
                for x in l.floor() as usize..(r.ceil() as usize).min(320) {
                    let px = x as f32 + 0.5;
                    if px < l || px >= r {
                        continue;
                    }
                    let ix = ((u + (u1 - u) * (px - l) / (r - l)) * w as f32)
                        .floor()
                        .clamp(0., w as f32 - 1.) as usize;
                    let i = (iy * w as usize + ix) * 4;
                    out[(y * 320 + x) * 4..(y * 320 + x + 1) * 4].copy_from_slice(&tex[i..i + 4]);
                }
            }
        }
    }
    let mismatches = out
        .chunks_exact(4)
        .zip(cpu.rgba.chunks_exact(4))
        .filter(|(a, b)| a != b)
        .count();
    // Nearest-sample ties in varying-scale strips may round to either pixel.
    assert!(mismatches < 40, "geometry differed on {mismatches} pixels");
}

#[test]
fn pathological_tiling_is_bounded_and_cpu_reference_still_works() {
    let d = Def::parse("[StageInfo]\nlocalcoord=320,240\n[BG tile]\nspriteno=0,0\ntile=1,1");
    let s = scene(&d, |_| Ok(solid(1, 1, (0, 0), [5, 6, 7, 255])));
    let state = StageInstance::new(&s);
    assert!(s.native_draws(&state, s.camera(), &[]).is_err());
    let p = BattleSurface::new(&s)
        .render(&state, s.camera(), &[])
        .unwrap();
    assert_eq!(pixel(&p, 319, 239), [5, 6, 7, 255]);
}

#[test]
fn camera_tension_and_vertical_follow_never_rewrite_world_axes() {
    let d = Def::parse(
        "[StageInfo]\nlocalcoord=320,240\nzoffset=200\n[PlayerInfo]\np1startx=-60\np2startx=60\nleftbound=-500\nrightbound=500\n[Camera]\nboundleft=-200\nboundright=200\nboundhigh=-90\ntension=50\nfloortension=10\nverticalfollow=0.5\n[BG back]\nspriteno=0,0",
    );
    let scene = scene(&d, |_| Ok(solid(1, 1, (0, 0), [0, 0, 0, 255])));
    let layout = BattleLayout::parse(&d, &scene);
    let mut s = BattleState::new(&scene, layout);
    s.positions = [(-20., 0.), (60., 0.)];
    s.advance_view(&scene, layout, VisualInput::default(), [[true; 2]; 2]);
    assert_eq!(s.camera.x, 0., "no center tracking within tension");
    s.positions = [(-20., -70.), (140., 0.)];
    let positions = s.positions;
    for _ in 0..180 {
        s.advance_view(&scene, layout, VisualInput::default(), [[true; 2]; 2]);
    }
    assert!((s.camera.x - 30.).abs() < 0.01);
    assert!((s.camera.y + 30.).abs() < 0.01);
    let camera = s.camera;
    s.positions[1].0 = 400.;
    s.positions[0].1 = -180.;
    s.advance_view(
        &scene,
        layout,
        VisualInput::default(),
        [[true, false], [false, true]],
    );
    assert_eq!(s.positions, [(-20., -180.), (400., 0.)]);
    assert!(
        s.camera.y > camera.y,
        "untracked jumper must not drive vertical follow"
    );
    let before = s.positions;
    s.manual_camera = true;
    s.advance_view(
        &scene,
        layout,
        VisualInput {
            camera_x: -1,
            camera_y: -1,
            ..Default::default()
        },
        [[true; 2]; 2],
    );
    s.manual_camera = false;
    s.follow(layout);
    s.zoom_by(layout, 0.5);
    assert_eq!(s.positions, before);
    assert_ne!(s.positions, positions);
}

#[test]
fn automatic_zoom_uses_tension_and_can_close_beyond_start_zoom() {
    let d = Def::parse(
        "[StageInfo]\nlocalcoord=320,240\nzoffset=200\n[PlayerInfo]\np1startx=-30\np2startx=30\nleftbound=-500\nrightbound=500\n[Camera]\nboundleft=-200\nboundright=200\nboundhigh=-200\nstartzoom=0.8\nzoomin=1.25\nzoomout=0.6\ntension=50\n[BG back]\nspriteno=0,0",
    );
    let scene = scene(&d, |_| Ok(solid(1, 1, (0, 0), [0, 0, 0, 255])));
    let layout = BattleLayout::parse(&d, &scene);
    let mut state = BattleState::new(&scene, layout);
    assert!((state.camera.zoom - 0.8).abs() < 0.001);
    for _ in 0..180 {
        state.advance_view(&scene, layout, VisualInput::default(), [[true; 2]; 2]);
    }
    assert!((state.camera.zoom - 1.25).abs() < 0.001);
    state.positions = [(-150., 0.), (150., 0.)];
    let before = state.positions;
    for _ in 0..180 {
        state.advance_view(&scene, layout, VisualInput::default(), [[true; 2]; 2]);
    }
    assert!((state.camera.zoom - 0.8).abs() < 0.001);
    assert_eq!(state.positions, before);
}

#[test]
fn vertical_tension_can_zoom_to_track_high_and_low_roots() {
    let d = Def::parse(
        "[StageInfo]\nlocalcoord=320,240\nzoffset=200\n[PlayerInfo]\np1startx=-30\np2startx=30\nleftbound=-500\nrightbound=500\n[Camera]\nboundleft=-200\nboundright=200\nboundhigh=-250\nboundlow=0\nzoomin=1\nzoomout=0.5\ntensionhigh=40\ntensionlow=20\n[BG back]\nspriteno=0,0",
    );
    let scene = scene(&d, |_| Ok(solid(1, 1, (0, 0), [0, 0, 0, 255])));
    let layout = BattleLayout::parse(&d, &scene);
    let mut state = BattleState::new(&scene, layout);
    state.positions[0].1 = -300.;
    let positions = state.positions;
    for _ in 0..240 {
        state.advance_view(&scene, layout, VisualInput::default(), [[true; 2]; 2]);
    }
    assert!(
        (state.camera.zoom - 2. / 3.).abs() < 0.001,
        "{:?}",
        state.camera
    );
    assert!((state.camera.y + 40.).abs() < 0.01, "{:?}", state.camera);
    assert_eq!(state.positions, positions);
    for _ in 0..240 {
        state.advance_view(
            &scene,
            layout,
            VisualInput::default(),
            [[true, false], [true, true]],
        );
    }
    assert!((state.camera.zoom - 1.).abs() < 0.001);
    assert_eq!(state.positions, positions);
}

#[test]
fn visual_world_limits_do_not_drag_idle_opponent_or_change_in_manual_view() {
    let d = Def::parse(
        "[StageInfo]\nlocalcoord=320,240\n[PlayerInfo]\np1startx=-70\np2startx=70\nleftbound=-1000\nrightbound=1000\n[Camera]\nboundleft=-200\nboundright=200\n[BG back]\nspriteno=0,0",
    );
    let scene = scene(&d, |_| Ok(solid(1, 1, (0, 0), [0, 0, 0, 255])));
    let layout = BattleLayout::parse(&d, &scene);
    let mut auto = BattleState::new(&scene, layout);
    let mut manual = BattleState::new(&scene, layout);
    manual.manual_camera = true;
    for _ in 0..200 {
        let input = VisualInput {
            horizontal: [-1, 0],
            camera_x: 1,
            ..Default::default()
        };
        auto.advance(&scene, layout, input, 1);
        manual.advance(&scene, layout, input, 1);
        assert_eq!(auto.positions, manual.positions);
        assert_eq!(auto.positions[1], layout.spawn[1]);
    }
    assert!((auto.positions[1].0 - auto.positions[0].0 - layout.maximum_screen_gap()).abs() < 0.01);
}

#[test]
fn streamed_sprite_lru_is_bounded_and_texture_identity_survives_reuse() {
    use custom_engine::battle::{STREAM_SPRITE_BYTES, STREAM_SPRITE_COUNT, StreamedVisuals};
    let mut cache = StreamedVisuals::default();
    let first = solid(2, 2, (0, 0), [0, 1, 2, 255]);
    let first_id = first.cache_id();
    cache.insert(Id(1, 0), first, false).unwrap();
    for n in 1..STREAM_SPRITE_COUNT {
        cache
            .insert(Id(1, n as u16), solid(2, 2, (0, 0), [3, 4, 5, 255]), false)
            .unwrap();
    }
    assert!(cache.touch(Id(1, 0)));
    let replacement = solid(2, 2, (0, 0), [30, 40, 50, 255]);
    assert_ne!(replacement.cache_id(), first_id);
    cache.insert(Id(2, 0), replacement, false).unwrap();
    assert!(cache.has(Id(1, 0)));
    assert!(!cache.has(Id(1, 1)));
    assert_eq!(cache.count(), STREAM_SPRITE_COUNT);
    for n in 0..5 {
        cache
            .insert(Id(3, n), solid(1024, 512, (0, 0), [0, 0, 0, 255]), false)
            .unwrap();
        assert!(cache.bytes() <= STREAM_SPRITE_BYTES);
    }
}

#[test]
fn rotated_effect_uses_axis_and_native_rotation_matches_cpu() {
    let d = Def::parse("[StageInfo]\nlocalcoord=320,240\nzoffset=200\n[BG base]\nspriteno=0,0");
    let s = scene(&d, |_| Ok(solid(320, 240, (160, 0), [0, 0, 0, 255])));
    let bitmap = solid(2, 1, (0, 0), [255, 0, 0, 255]);
    let effect = WorldSprite {
        brightness: 255,
        color_fx: Default::default(),
        all_fx: Default::default(),
        bitmap: &bitmap,
        frame: frame(),
        position: (0., 0.),
        scale: (1., 1.),
        facing: 1,
        palette: None,
        ontop: true,
        angle: 90.,
    };
    let state = StageInstance::new(&s);
    let image = BattleSurface::new(&s)
        .render(&state, s.camera(), &[effect])
        .unwrap();
    assert_eq!(pixel(&image, 160, 198), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 161, 200), [0, 0, 0, 255]);
    let draws = s.native_draws(&state, s.camera(), &[effect]).unwrap();
    let q = draws.last().unwrap().quads[0];
    let p = custom_engine::stage_scene::rotate_point(q.rect[2], q.rect[1], q.rotation.unwrap());
    assert!((p.0 - 160.).abs() < 0.001 && (p.1 - 198.).abs() < 0.001);
}

#[test]
fn rotated_air_offset_stays_at_translated_axis_for_both_facings() {
    let d = Def::parse("[StageInfo]\nlocalcoord=320,240\nzoffset=200\n[BG base]\nspriteno=0,0");
    let s = scene(&d, |_| Ok(solid(320, 240, (160, 0), [0, 0, 0, 255])));
    let bitmap = solid(8, 4, (2, 1), [255, 0, 0, 255]);
    let state = StageInstance::new(&s);
    for facing in [-1, 1] {
        let mut f = frame();
        f.x = 12;
        f.y = -5;
        f.flip_x = true;
        let effect = WorldSprite {
            brightness: 255,
            color_fx: Default::default(),
            all_fx: Default::default(),
            bitmap: &bitmap,
            frame: f,
            position: (0., 0.),
            scale: (2., 3.),
            facing,
            palette: None,
            ontop: true,
            angle: 45.,
        };
        let draws = s.native_draws(&state, s.camera(), &[effect]).unwrap();
        let rot = draws.last().unwrap().quads[0].rotation.unwrap();
        assert!((rot[0] - (160. + 24. * f32::from(facing))).abs() < 0.001);
        assert!((rot[1] - 185.).abs() < 0.001);
        assert!((rot[2] + 45f32.to_radians() * f32::from(facing)).abs() < 0.001);
    }
}

#[test]
fn match_artwork_prefetches_foreign_reaction_and_preserves_transform_without_idle_fallback() {
    use custom_engine::{
        battle::ActionVisuals,
        expression_import::CompiledTriggers,
        scene::animations,
        script::CharacterScripts,
        state_runtime::{LiveMatch, RuntimeProgram},
    };
    use std::{fs, sync::Arc};
    let root = support::reserve_temp("ce-react-art");
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(root.clone());
    fs::write(
        root.join("test.def"),
        "[Info]\nname=Fixture\n[Files]\nst=test.cns",
    )
    .unwrap();
    fs::write(
        root.join("test.cns"),
        r#"
[Statedef 0]
anim=0
[Statedef 811]
type=S
movetype=H
physics=N
[State 811, foreign]
type=ChangeAnim2
trigger1=Time=0
value=ifelse(1,8518,8519)
"#,
    )
    .unwrap();
    let scripts = CharacterScripts::load(&root, &root.join("test.def"), &|| false).unwrap();
    let triggers = Arc::new(CompiledTriggers::compile(&scripts, &|| false).unwrap());
    let own_air = Def::parse("[Begin Action 0]\n0,0,0,0,-1");
    let foreign_air = Def::parse(
        "[Begin Action 0]\n0,0,0,0,-1\n[Begin Action 8518]\n5011,0,0,0,3\n5011,10,0,0,3\n[Begin Action 8519]\n5011,20,0,0,-1",
    );
    let own = Arc::new(
        RuntimeProgram::build(&scripts, triggers.clone(), animations(&own_air), &|| false).unwrap(),
    );
    let enemy = Arc::new(
        RuntimeProgram::build(&scripts, triggers, animations(&foreign_air), &|| false).unwrap(),
    );
    assert_eq!(enemy.foreign_action_ids(), vec![8518, 8519]);
    let asset = FighterAsset {
        name: "receiver".into(),
        geometry: FighterGeometry {
            local_width: 320.,
            scale: (1., 1.),
        },
        palette: PaletteBank::default(),
        stance: Stance::load(
            0,
            animation(&own_air, 0).unwrap(),
            |_| Ok((solid(9, 20, (4, 20), [20, 40, 60, 255]), false)),
            || false,
        )
        .unwrap(),
    };
    let cold = ActionVisuals::load(&asset.stance, &own, |_| Err("not resident".into()), &|| {
        false
    });
    let mut reads = Vec::new();
    let warm = ActionVisuals::load_for_match(
        &asset.stance,
        &own,
        Some(&enemy),
        |id| {
            reads.push(id);
            if id == Id(5011, 0) {
                return Err("sprite missing".into());
            }
            Ok((solid(30, 12, (15, 6), [80, 120, 160, 255]), false))
        },
        &|| false,
    );
    assert_eq!(reads, vec![Id(5011, 0), Id(5011, 10), Id(5011, 20)]);
    assert_eq!(warm.bytes(), 2 * 30 * 12 * 4);
    assert!(
        !warm.has(8518),
        "foreign action must not be marked as native"
    );
    assert!(asset.has_action_sprite(&warm, Id(5011, 10)));
    let mut m = LiveMatch::new(
        [enemy.clone(), own],
        [(-17., 0.), (17., 0.)],
        [1, -1],
        [1., 1.],
        [0, 0],
    );
    let victim = &mut m.actors[1];
    victim.anim = 8519;
    victim.anim_owner = 0;
    victim.draw_angle = 90.;
    let pose = asset
        .scripted_pose(&warm, None, &enemy, victim, 320., (17., -10.), -1, None)
        .unwrap();
    assert_eq!(pose.angle, 90.);
    assert_eq!(pose.frame.sprite, Some(SpriteId(5011, 20)));
    assert_eq!(pose.bitmap.size(), (30, 12));
    assert!(
        asset
            .scripted_pose(&cold, None, &enemy, victim, 320., (17., -10.), -1, None)
            .is_none()
    );
    victim.anim = 8518; // first frame genuinely missing
    assert!(
        asset
            .scripted_pose(&warm, None, &enemy, victim, 320., (17., -10.), -1, None)
            .is_none()
    );
}

#[test]
fn scripted_background_pause_and_darken_invalidate_cpu_base() {
    let d = Def::parse(
        "[StageInfo]\nlocalcoord=320,240\nzoffset=200\n[Camera]\nboundleft=-30\nboundright=30\n[BG back]\nspriteno=0,0\nstart=0,0",
    );
    let scene = scene(&d, |_| Ok(solid(320, 240, (160, 0), [100, 80, 60, 255])));
    let layout = BattleLayout::parse(&d, &scene);
    let mut state = BattleState::new(&scene, layout);
    state.manual_camera = true;
    let original = state.camera;
    let input = VisualInput {
        camera_x: 1,
        ..Default::default()
    };
    state.advance_view_clock(&scene, layout, input, [[true; 2]; 2], true);
    assert_ne!(state.camera, original);
    assert_eq!(state.stage.tick(), 0);
    assert_eq!(state.tick, 1);
    state.advance_view_clock(&scene, layout, input, [[true; 2]; 2], false);
    assert_eq!(state.stage.tick(), 1);
    assert_ne!(state.camera, original);
    let bitmap = solid(4, 4, (2, 4), [200, 100, 50, 255]);
    let owner = WorldSprite {
        brightness: 255,
        color_fx: Default::default(),
        all_fx: Default::default(),
        bitmap: &bitmap,
        frame: frame(),
        position: (0., 0.),
        scale: (1., 1.),
        facing: 1,
        palette: None,
        ontop: false,
        angle: 0.,
    };
    let other = WorldSprite {
        brightness: 128,
        color_fx: Default::default(),
        all_fx: Default::default(),
        position: (10., 0.),
        ..owner
    };
    let mut surface = BattleSurface::new(&scene);
    let first = surface
        .render(&state.stage, original, &[owner, other])
        .unwrap();
    assert_eq!(pixel(&first, 0, 0), [100, 80, 60, 255]);
    state.stage.brightness = 128;
    let dim = surface
        .render(&state.stage, original, &[owner, other])
        .unwrap();
    assert_eq!(pixel(&dim, 0, 0), [50, 40, 30, 255]);
    assert_eq!(pixel(&dim, 159, 198), [200, 100, 50, 255]);
    assert_eq!(pixel(&dim, 169, 198), [100, 50, 25, 255]);
    let draws = scene
        .native_draws(&state.stage, original, &[owner, other])
        .unwrap();
    assert_eq!(
        draws.iter().map(|d| d.brightness).collect::<Vec<_>>(),
        [128, 255, 128]
    );
    state.stage.brightness = 255;
    let restored = surface
        .render(&state.stage, original, &[owner, other])
        .unwrap();
    assert_eq!(first.rgba, restored.rgba);
}

#[test]
fn script_zoom_and_shake_are_visual_and_palette_changes_invalidate_prefix() {
    use custom_engine::{stage_scene::ColorFx, state_runtime::ScriptZoom};
    let d = Def::parse(
        "[StageInfo]\nlocalcoord=320,240\nzoffset=200\n[Camera]\nboundleft=-100\nboundright=100\n[BG back]\nspriteno=0,0\nstart=0,0",
    );
    let scene = scene(&d, |_| Ok(solid(320, 240, (160, 0), [100, 80, 60, 255])));
    let layout = BattleLayout::parse(&d, &scene);
    let mut state = BattleState::new(&scene, layout);
    let camera = state.camera;
    let positions = state.positions;
    state.update_cinematic(
        layout,
        Some(ScriptZoom {
            offset: [50., 0.],
            scale: 2.,
            lag: 0.,
        }),
    );
    assert!(state.draw_camera().zoom > camera.zoom);
    assert_eq!(state.camera, camera);
    assert_eq!(state.positions, positions);
    state.update_cinematic(layout, None);
    assert_eq!(state.draw_camera(), camera);
    let mut surface = BattleSurface::new(&scene);
    let first = surface.render(&state.stage, camera, &[]).unwrap();
    state.stage.color_fx = ColorFx {
        mul: [128, 64, 256],
        ..Default::default()
    };
    let colored = surface.render(&state.stage, camera, &[]).unwrap();
    assert_eq!(pixel(&colored, 160, 20), [50, 20, 60, 255]);
    state.stage.color_fx = Default::default();
    let reverted = surface.render(&state.stage, camera, &[]).unwrap();
    assert_eq!(first.rgba, reverted.rgba);
    state.stage.env_color = Some(([13, 14, 15], true));
    let flash = surface.render(&state.stage, camera, &[]).unwrap();
    assert_eq!(pixel(&flash, 160, 20), [13, 14, 15, 255]);
    assert_eq!(
        ColorFx {
            invert: true,
            ..Default::default()
        }
        .apply([12, 34, 56, 0]),
        [12, 34, 56, 0]
    );
    assert_eq!(
        ColorFx {
            invert: true,
            ..Default::default()
        }
        .apply([12, 34, 56, 255]),
        [243, 221, 199, 255]
    );
}
