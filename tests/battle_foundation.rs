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
    let second = surface.render(&state, s.camera(), &[]).unwrap();
    assert_eq!(pixel(&second, 158, 196), [20, 30, 40, 255]); // no stale actor
    assert_eq!(pixel(&second, 159, 198), [230, 40, 20, 255]);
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
        bitmap: &b,
        frame: f,
        position: (-10., 0.),
        scale: (1., 1.),
        facing: 1,
        palette: Some(&alt),
    };
    let b = WorldSprite {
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
