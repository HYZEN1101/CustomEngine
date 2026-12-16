use custom_engine::{
    catalog::Def,
    preview_disk::Pixels,
    sprite_file::{Id, ImageData, SpriteFile},
    stage_scene::{Bitmap, Camera, SCENE_BYTES, StageDefinition, StageInstance, StageScene},
};
fn bitmap(w: u32, h: u32, axis: (i16, i16), color: [u8; 4]) -> Bitmap {
    Bitmap::rgba(w, h, axis, color.repeat((w * h) as usize)).unwrap()
}
fn pixel(p: &Pixels, x: usize, y: usize) -> [u8; 4] {
    let offset = (y * p.width as usize + x) * 4;
    p.rgba[offset..offset + 4].try_into().unwrap()
}
fn scene(def: &str, decode: impl FnMut(Id) -> Result<Bitmap, String>) -> StageScene {
    StageScene::load(StageDefinition::parse(&Def::parse(def)), decode, || false).unwrap()
}

#[test]
fn stage_axes_and_foreground_are_composited_in_world_order() {
    // Foreground is deliberately declared before the background.
    let s = scene(
        "[StageInfo]\nlocalcoord=64,64\n[BG foreground]\nlayerno=1\ntype=normal\nspriteno=1,0\nstart=0,32\n[BG background]\ntype=normal\nspriteno=0,0\nstart=0,0",
        |id| {
            Ok(if id == Id(0, 0) {
                bitmap(64, 64, (32, 0), [20, 40, 60, 255])
            } else {
                bitmap(8, 8, (4, 4), [200, 10, 5, 255])
            })
        },
    );
    let p = s
        .render(&StageInstance::new(&s), s.camera(), 64, 64)
        .unwrap();
    assert_eq!(pixel(&p, 0, 0), [20, 40, 60, 255]);
    assert_eq!(pixel(&p, 28, 28), [200, 10, 5, 255]);
    assert_eq!(pixel(&p, 35, 35), [200, 10, 5, 255]);
    assert_eq!(pixel(&p, 36, 36), [20, 40, 60, 255]);
    assert!(s.warnings().is_empty());
}

#[test]
fn static_tiles_mask_and_exact_add_sub_blending() {
    let s = scene(
        "[StageInfo]\nlocalcoord=64,64\n[BG base]\nspriteno=0,0\ntile=1,1\n[BG dots]\nspriteno=1,0\ntile=1,1\nmask=1\ntrans=addalpha\nalpha=256,128\n[BG subtract]\nspriteno=2,0\ntile=1,1\ntrans=sub",
        |id| {
            Ok(match id.0 {
                0 => bitmap(1, 1, (0, 0), [100, 100, 100, 255]),
                1 => {
                    let mut colors = vec![[0, 0, 0, 0]; 256];
                    colors[1] = [60, 80, 100, 255];
                    Bitmap::indexed(2, 1, (0, 0), vec![0, 1], colors).unwrap()
                }
                _ => bitmap(1, 1, (0, 0), [10, 20, 30, 255]),
            })
        },
    );
    let p = s
        .render(&StageInstance::new(&s), s.camera(), 64, 64)
        .unwrap();
    assert_eq!(pixel(&p, 0, 0), [90, 80, 70, 255]);
    assert_eq!(pixel(&p, 1, 0), [100, 110, 120, 255]);
    assert_eq!(pixel(&p, 63, 63), [100, 110, 120, 255]);
}

#[test]
fn animated_layer_tiles_and_uses_air_blend_and_velocity() {
    let s = scene(
        "[StageInfo]\nlocalcoord=64,64\n[BG base]\nspriteno=0,0\ntile=1,1\n[BG dots]\ntype=anim\nactionno=1\ntile=1,0\ntilespacing=8,0\nvelocity=1,0\n[Begin Action 1]\n1,0,0,0,2,,A\n1,1,0,0,-1,,S",
        |id| {
            Ok(bitmap(
                1,
                1,
                (0, 0),
                if id.0 == 0 {
                    [100, 100, 100, 255]
                } else {
                    [20, 30, 40, 255]
                },
            ))
        },
    );
    let mut state = StageInstance::new(&s);
    let first = s.render(&state, s.camera(), 64, 64).unwrap();
    assert_eq!(pixel(&first, 32, 0), [120, 130, 140, 255]);
    assert_eq!(pixel(&first, 40, 0), [120, 130, 140, 255]);
    state.advance(&s, 2);
    let second = s.render(&state, s.camera(), 64, 64).unwrap();
    assert_eq!(pixel(&second, 32, 0), [100, 100, 100, 255]);
    assert_eq!(pixel(&second, 34, 0), [80, 70, 60, 255]);
    assert_eq!(state.tick(), 2);
    assert!(s.animated());
}

#[test]
fn parallax_and_camera_delta_change_projected_geometry() {
    let s = scene(
        "[StageInfo]\nlocalcoord=64,64\nzoffset=64\n[BG plane]\ntype=parallax\nspriteno=0,0\nstart=0,0\nxscale=1,2\ndelta=1,1",
        |_| Ok(bitmap(8, 16, (4, 0), [200, 200, 200, 255])),
    );
    let state = StageInstance::new(&s);
    let p = s.render(&state, s.camera(), 64, 64).unwrap();
    assert_eq!(pixel(&p, 25, 0), [0, 0, 0, 255]);
    assert_eq!(pixel(&p, 25, 15), [200, 200, 200, 255]);
    let p = s
        .render(
            &state,
            Camera {
                x: 8.,
                y: 0.,
                zoom: 1.,
            },
            64,
            64,
        )
        .unwrap();
    assert_eq!(pixel(&p, 24, 0), [200, 200, 200, 255]);
    assert_eq!(pixel(&p, 32, 0), [0, 0, 0, 255]);
}

#[test]
fn looping_controller_visibility_and_clipping() {
    let s = scene(
        "[StageInfo]\nlocalcoord=64,64\n[BG base]\nid=7\nspriteno=0,0\ntile=1,1\nwindow=0,0,15,15\n[BGCtrlDef test]\nctrlid=7\nlooptime=4\n[BGCtrl show]\ntype=visible\ntime=0\nvalue=1\n[BGCtrl hide]\ntype=visible\ntime=2\nvalue=0",
        |_| Ok(bitmap(1, 1, (0, 0), [255, 0, 0, 255])),
    );
    let mut state = StageInstance::new(&s);
    let p = s.render(&state, s.camera(), 64, 64).unwrap();
    assert_eq!(pixel(&p, 15, 15), [255, 0, 0, 255]);
    assert_eq!(pixel(&p, 16, 15), [0, 0, 0, 255]);
    state.advance(&s, 2);
    assert_eq!(
        pixel(&s.render(&state, s.camera(), 64, 64).unwrap(), 0, 0),
        [0, 0, 0, 255]
    );
    state.advance(&s, 2);
    assert_eq!(
        pixel(&s.render(&state, s.camera(), 64, 64).unwrap(), 0, 0),
        [255, 0, 0, 255]
    );
}

#[test]
fn bounds_partial_sprites_and_cancellation() {
    let def =
        Def::parse("[StageInfo]\nlocalcoord=640,360\n[BG a]\nspriteno=0,0\n[BG b]\nspriteno=0,1");
    let mut calls = 0;
    let s = StageScene::load(
        StageDefinition::parse(&def),
        |id| {
            calls += 1;
            if id.1 == 1 {
                return Err("missing".into());
            }
            Ok(bitmap(1, 1, (0, 0), [10, 20, 30, 255]))
        },
        || false,
    )
    .unwrap();
    assert_eq!(calls, 2);
    assert_eq!(s.preview_size((256, 192)), (256, 144));
    assert!(s.bytes() <= SCENE_BYTES);
    assert_eq!(s.warnings().len(), 1);
    assert!(
        s.render(&StageInstance::new(&s), s.camera(), 257, 192)
            .is_err()
    );
    assert!(
        StageScene::load(
            StageDefinition::parse(&def),
            |_| panic!("cancelled decode"),
            || true
        )
        .is_err()
    );
}

// Optional local compatibility test. No third-party stage or art is included
// in the repository; point these two variables at your own files.
#[test]
#[ignore = "requires a local indexed SFF stage pair"]
fn local_stage_pair_composes_and_animates() {
    let def = Def::load(std::path::Path::new(
        &std::env::var("CE_STAGE_DEF").unwrap(),
    ))
    .unwrap();
    let mut archive = SpriteFile::open(std::path::Path::new(
        &std::env::var("CE_STAGE_SFF").unwrap(),
    ))
    .unwrap();
    let s = StageScene::load(
        StageDefinition::parse(&def),
        |id| {
            let i = archive.find(id).ok_or("missing sprite")?;
            let axis = archive.axis(i).unwrap();
            let image = archive.decode(i)?;
            match image.data {
                ImageData::Indexed(p, c) => Bitmap::indexed(image.width, image.height, axis, p, c),
                ImageData::Rgba(p) => Bitmap::rgba(image.width, image.height, axis, p),
                _ => Err("Local test requires decoded indexed or RGBA images".into()),
            }
        },
        || false,
    )
    .unwrap();
    let mut state = StageInstance::new(&s);
    let first = s.preview(&state).unwrap();
    state.advance(&s, 60);
    let next = s.preview(&state).unwrap();
    println!(
        "{} layers, {} sprites, {} bytes, camera {:?}, warnings: {:?}",
        s.layer_count(),
        s.sprite_count(),
        s.bytes(),
        s.camera(),
        s.warnings()
    );
    assert!(s.warnings().is_empty());
    assert!(s.animated());
    assert_ne!(first.rgba, next.rgba);
    let (w, h) = s.preview_size((256, 192));
    assert_eq!(next, s.render(&state, s.camera(), w, h).unwrap());
    let start = std::time::Instant::now();
    for _ in 0..120 {
        state.advance(&s, 1);
        std::hint::black_box(s.preview(&state).unwrap());
    }
    println!(
        "120 preview frames: {:.2} ms/frame",
        start.elapsed().as_secs_f64() * 1000. / 120.
    );
    if let Ok(path) = std::env::var("CE_STAGE_PPM") {
        use std::io::Write;
        let mut file = std::fs::File::create(path).unwrap();
        writeln!(file, "P6\n{} {}\n255", first.width, first.height).unwrap();
        for p in first.rgba.chunks_exact(4) {
            file.write_all(&p[..3]).unwrap();
        }
    }
}

#[test]
fn cached_static_prefix_matches_full_composition() {
    let s = scene(
        "[StageInfo]\nlocalcoord=64,64\n[BG sky]\nspriteno=0,0\ntile=1,1\n[BG moving]\nspriteno=1,0\nvelocity=2,1\ntile=1,1\ntrans=add1\n[BG overlay]\nspriteno=2,0\nlayerno=1\ntile=1,1\ntrans=sub",
        |id| Ok(bitmap(4, 4, (2, 2), [20 + 50 * id.0 as u8, 30, 80, 255])),
    );
    let mut state = StageInstance::new(&s);
    let (w, h) = s.preview_size((256, 192));
    for _ in 0..5 {
        assert_eq!(
            s.preview(&state).unwrap(),
            s.render(&state, s.camera(), w, h).unwrap()
        );
        state.advance(&s, 1);
    }
}
