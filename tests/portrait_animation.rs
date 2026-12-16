use custom_engine::{
    catalog::Def,
    portrait::{self, PORTRAIT_BYTES},
    scene::{Blend, animation},
    sprite_file::Id,
    stage_scene::Bitmap,
};

fn pixels(w: u32, h: u32, axis: (i16, i16), color: [u8; 4]) -> Bitmap {
    Bitmap::rgba(w, h, axis, color.repeat((w * h) as usize)).unwrap()
}
fn action(text: &str) -> custom_engine::scene::Animation {
    animation(&Def::parse(text), 0).unwrap()
}
fn get(p: &custom_engine::preview_disk::Pixels, x: usize, y: usize) -> [u8; 4] {
    let i = (y * p.width as usize + x) * 4;
    p.rgba[i..i + 4].try_into().unwrap()
}
#[test]
fn axes_offsets_flips_and_stable_canvas() {
    let a = action("[Begin Action 0]\n0,0,0,0,2\n0,0,2,0,3,H\nLoopstart\n0,1,0,0,2\n0,0,0,0,2");
    let result = portrait::prepare(
        0,
        a,
        |id| {
            Ok(if id == Id(0, 0) {
                Bitmap::rgba(2, 1, (1, 1), vec![255, 0, 0, 255, 0, 255, 0, 255]).unwrap()
            } else {
                pixels(2, 2, (1, 2), [0, 0, 255, 255])
            })
        },
        || false,
    )
    .unwrap()
    .unwrap();
    assert_eq!(result.size(), (4, 2));
    assert_eq!(result.visual_count(), 3);
    let p = &result.frame(result.visual_at(0).unwrap()).unwrap().pixels;
    assert_eq!(get(p, 0, 1), [255, 0, 0, 255]);
    assert_eq!(get(p, 1, 1), [0, 255, 0, 255]);
    assert_eq!(get(p, 2, 1), [0, 0, 0, 0]);
    let q = &result.frame(result.visual_at(2).unwrap()).unwrap().pixels;
    assert_eq!(get(q, 2, 1), [0, 255, 0, 255]);
    assert_eq!(get(q, 3, 1), [255, 0, 0, 255]);
    let b = &result.frame(result.visual_at(5).unwrap()).unwrap().pixels;
    assert_eq!(get(b, 0, 0), [0, 0, 255, 255]);
    assert_eq!(result.visual_at(9), result.visual_at(5));
}
#[test]
fn preserves_blanks_held_frame_and_blend() {
    let a = action("[Begin Action 0]\n0,0,0,0,2,,A\n-1,0,0,0,2\n0,1,0,0,-1,,AS128D128\n0,2,0,0,1");
    let p = portrait::prepare(
        0,
        a,
        |id| Ok(pixels(1, 1, (0, 0), [100, id.1 as u8, 30, 255])),
        || false,
    )
    .unwrap()
    .unwrap();
    assert_eq!(p.visual_at(2), None);
    assert_eq!(p.visual_at(3), None);
    assert_eq!(p.visual_at(4), p.visual_at(100_000));
    assert_eq!(
        p.frame(p.visual_at(0).unwrap()).unwrap().blend,
        Blend::Add(255)
    );
    assert_eq!(
        p.frame(p.visual_at(4).unwrap()).unwrap().blend,
        Blend::Alpha(128)
    );
    assert_eq!(p.visual_count(), 2);
}
#[test]
fn unchanged_action_displays_stance_and_missing_sprite_fails() {
    let still = action("[Begin Action 0]\n0,0,0,0,2\n0,0,0,0,3");
    let stance = portrait::prepare(
        0,
        still,
        |_| Ok(pixels(2, 2, (1, 2), [42, 0, 0, 255])),
        || false,
    )
    .unwrap()
    .unwrap();
    assert!(!stance.moving());
    assert_eq!(stance.visual_at(0), stance.visual_at(99));
    for duration in [2, -1] {
        let one = action(&format!("[Begin Action 0]\n1,2,0,0,{duration}"));
        let p = portrait::prepare(
            0,
            one,
            |_| Ok(pixels(1, 1, (0, 0), [1, 2, 3, 255])),
            || false,
        )
        .unwrap()
        .unwrap();
        assert!(!p.moving());
        assert_eq!(p.visual_count(), 1);
        assert_eq!(p.visual_at(0), p.visual_at(100));
    }
    let zero = action("[Begin Action 0]\n1,2,0,0,0");
    assert!(
        portrait::prepare(
            0,
            zero,
            |_| panic!("zero-time frame should not decode"),
            || false
        )
        .unwrap()
        .is_none()
    );
    let moving = action("[Begin Action 0]\n0,0,0,0,2\n0,1,0,0,2");
    assert!(
        portrait::prepare(
            0,
            moving,
            |id| if id.1 == 0 {
                Ok(pixels(1, 1, (0, 0), [255, 255, 255, 255]))
            } else {
                Err("missing".into())
            },
            || false
        )
        .is_err()
    );
    let moving = action("[Begin Action 0]\n0,0,0,0,2\n0,1,0,0,2");
    assert!(portrait::prepare(0, moving, |_| panic!("cancelled decode"), || true).is_err());
}
#[test]
fn long_cycle_is_downscaled_without_dropping_frames() {
    let mut text = "[Begin Action 0]\n".to_owned();
    for i in 0..64 {
        text.push_str(&format!("0,0,{i},0,1\n"));
    }
    let mut calls = 0;
    let p = portrait::prepare(
        0,
        action(&text),
        |_| {
            calls += 1;
            Ok(pixels(300, 300, (150, 300), [1, 2, 3, 255]))
        },
        || false,
    )
    .unwrap()
    .unwrap();
    assert_eq!(calls, 1);
    assert_eq!(p.visual_count(), 64);
    assert!(p.bytes() <= PORTRAIT_BYTES);
    assert!(p.size().0 <= 240 && p.size().1 <= 200);
    for i in 0..64 {
        assert_eq!(p.visual_at(i), Some(i as usize));
    }
    assert_eq!(p.visual_at(64), Some(0));
}
#[test]
fn protects_indexed_transparency_and_bounds() {
    let a = action("[Begin Action 0]\n0,0,0,0,2\n0,0,0,0,2,H");
    let p = portrait::prepare(
        0,
        a,
        |_| {
            let mut pal = vec![[0; 4]; 256];
            pal[0] = [255, 0, 255, 255];
            pal[1] = [20, 30, 40, 255];
            Bitmap::indexed(2, 1, (1, 0), vec![0, 1], pal)
        },
        || false,
    )
    .unwrap()
    .unwrap();
    let first = &p.frame(p.visual_at(0).unwrap()).unwrap().pixels;
    assert_eq!(get(first, 0, 0)[3], 0);
    assert_eq!(get(first, 1, 0), [20, 30, 40, 255]);
    let flip = &p.frame(p.visual_at(2).unwrap()).unwrap().pixels;
    assert_eq!(get(flip, 1, 0)[3], 0);
    assert_eq!(get(flip, 0, 0), [20, 30, 40, 255]);
}

#[test]
fn too_many_visuals_falls_back_before_any_sprite_decode() {
    let mut text = "[Begin Action 0]\n".to_owned();
    for i in 0..129 {
        text.push_str(&format!("0,0,{i},0,1\n"));
    }
    assert!(
        portrait::prepare(
            0,
            action(&text),
            |_| panic!("should reject before decoding"),
            || false
        )
        .is_err()
    );
}

// A late zero-time duplicate must not turn a legitimate idle into a still.
#[test]
fn duplicate_zero_duration_action_does_not_disable_portrait() {
    let a = action("[Begin Action 0]\n1,2,0,0,5\n1,3,0,0,8\n[Begin Action 0]\n8,4,0,0,0");
    let p = portrait::prepare(
        0,
        a,
        |id| {
            assert_eq!(id.0, 1, "must never decode the duplicate action");
            Ok(pixels(2, 2, (1, 2), [id.1 as u8, 0, 0, 255]))
        },
        || false,
    )
    .unwrap()
    .unwrap();
    assert_eq!(p.visual_count(), 2);
    assert_ne!(p.visual_at(0), p.visual_at(5));
    assert_eq!(p.visual_at(0), p.visual_at(13));
}

#[test]
fn shared_indexed_frames_recolor_without_touching_independent_color_frames() {
    let a = action("[Begin Action 0]\n0,0,0,0,1\n0,1,0,0,1\n-1,0,0,0,1");
    let mut base = vec![[0; 4]; 256];
    base[1] = [10, 20, 30, 255];
    let mut alt = base.clone();
    alt[0] = [200, 200, 200, 255];
    alt[1] = [80, 90, 100, 128];
    let p = portrait::prepare_shared(
        0,
        a,
        |id| {
            Ok(if id == Id(0, 0) {
                (
                    Bitmap::indexed(2, 1, (0, 0), vec![0, 1], base.clone()).unwrap(),
                    true,
                )
            } else {
                (pixels(2, 1, (0, 0), [1, 2, 3, 255]), false)
            })
        },
        || false,
    )
    .unwrap()
    .unwrap();
    let mut scratch = Vec::new();
    assert_eq!(p.bytes(), 2 + 8);
    let main = p.frame(0).unwrap();
    assert_eq!(
        main.rgba(Some(&base), &mut scratch).unwrap(),
        &[0, 0, 0, 0, 10, 20, 30, 255]
    );
    assert_eq!(
        main.rgba(Some(&alt), &mut scratch).unwrap(),
        &[200, 200, 200, 0, 80, 90, 100, 128]
    );
    assert_eq!(
        p.frame(1).unwrap().rgba(Some(&alt), &mut scratch).unwrap(),
        &[1, 2, 3, 255, 1, 2, 3, 255]
    );
    assert_eq!(p.visual_at(2), None);
    assert_eq!(
        p.warm_pose()
            .unwrap()
            .rgba(Some(&alt), &mut scratch)
            .unwrap(),
        &[200, 200, 200, 0, 80, 90, 100, 128]
    );
}
