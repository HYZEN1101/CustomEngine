use custom_engine::{
    catalog::Catalog,
    menu::{Menu, Outcome, Screen},
    scene::{Scene, SpriteId},
    snd::SoundBank,
};
use std::{
    fs,
    path::PathBuf,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "custom-engine-title-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(root.join("data")).unwrap();
        fs::create_dir_all(root.join("chars/Hero")).unwrap();
        fs::create_dir_all(root.join("stages")).unwrap();
        fs::write(
            root.join("data/mugen.cfg"),
            "[Options]\nmotif=data/system.def",
        )
        .unwrap();
        fs::write(root.join("data/system.def"),"[Info]\nScreenpack Name=Original Title Fixture\nlocalcoord=320,240\n[Files]\nspr=art.sff\nsnd=menu.snd\nselect=select.def\n[Title Info]\ncursor.move.snd=100,0\ncursor.done.snd=100,0\ncancel.snd=100,0\n[TitleBG 0]\ntype=anim\nactionno=1\n[Begin Action 1]\n1,0,0,0,1\nLoopstart\n1,0,4,1,2,H\n[Select Info]\nrows=1\ncolumns=4").unwrap();
        fs::write(
            root.join("data/select.def"),
            "[Characters]\nStale\nHero\nempty\n[ExtraStages]\nstages/arena.def",
        )
        .unwrap();
        fs::write(root.join("chars/Hero/Hero.def"), "[Info]\nname=Hero").unwrap();
        fs::write(root.join("stages/arena.def"), "[Info]\nname=Arena").unwrap();
        fs::write(root.join("data/art.sff"), original_sff()).unwrap();
        fs::write(root.join("data/menu.snd"), original_snd()).unwrap();
        Self(root)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn put32(bytes: &mut [u8], index: usize, value: u32) {
    bytes[index..index + 4].copy_from_slice(&value.to_le_bytes());
}

fn original_sff() -> Vec<u8> {
    let mut b = vec![0; 122];
    b[..12].copy_from_slice(b"ElecbyteSpr\0");
    b[13] = 1;
    b[15] = 2;
    for (i, v) in [
        (36, 68),
        (40, 1),
        (44, 96),
        (48, 1),
        (52, 112),
        (56, 10),
        (60, 122),
    ] {
        put32(&mut b, i, v);
    }
    b[68] = 1;
    b[72] = 2;
    b[74] = 1;
    b[83] = 8;
    put32(&mut b, 84, 8);
    put32(&mut b, 88, 2);
    b[100] = 2;
    put32(&mut b, 108, 8);
    b[112..122].copy_from_slice(&[0, 0, 0, 0, 80, 210, 190, 255, 0, 1]);
    b
}

fn original_snd() -> Vec<u8> {
    let mut wav = Vec::new();
    wav.extend(b"RIFF");
    wav.extend(40u32.to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(48_000u32.to_le_bytes());
    wav.extend(48_000u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(8u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(4u32.to_le_bytes());
    wav.extend([128, 130, 126, 128]);
    let mut b = vec![0; 40];
    b[..12].copy_from_slice(b"ElecbyteSnd\0");
    b[15] = 1;
    put32(&mut b, 16, 1);
    put32(&mut b, 20, 24);
    put32(&mut b, 24, (40 + wav.len()) as u32);
    put32(&mut b, 28, wav.len() as u32);
    put32(&mut b, 32, 100);
    b.extend(wav);
    b
}

#[test]
fn title_fixture_loads_scene_sound_and_stale_slots() {
    let fixture = Fixture::new();
    let catalog = Catalog::load(&fixture.0).unwrap();
    let def = custom_engine::catalog::Def::load(&catalog.motif).unwrap();
    let scene = Scene::title(&def);
    assert_eq!(scene.layers.len(), 1);
    assert_eq!(scene.actions[&1].frame_at(0).sprite, Some(SpriteId(1, 0)));
    assert!(scene.actions[&1].frame_at(1).flip_x);
    let bank = SoundBank::load(&fixture.0.join("data/menu.snd")).unwrap();
    assert_eq!(bank.count(), 1);
    assert_eq!(bank.cue(SpriteId(100, 0)).unwrap().len(), 16);
    let mut menu = Menu::default();
    assert_eq!(menu.confirm(&catalog), Outcome::Confirm);
    assert_eq!(menu.screen, Screen::FighterOne);
    assert_eq!(menu.confirm(&catalog), Outcome::None);
    menu.select(&catalog, 1);
    assert_eq!(menu.confirm(&catalog), Outcome::Confirm);
    menu.select(&catalog, 1);
    menu.confirm(&catalog);
    menu.confirm(&catalog);
    assert_eq!(menu.screen, Screen::Review);
}

#[cfg(feature = "desktop")]
#[test]
fn title_uploads_sprite_and_opens_menu_audio_in_dummy_mode() {
    let fixture = Fixture::new();
    let output = Command::new(env!("CARGO_BIN_EXE_custom-engine"))
        .env("SDL_VIDEO_DRIVER", "dummy")
        .env("SDL_AUDIO_DRIVER", "dummy")
        .env("LOCALAPPDATA", fixture.0.join("app-state"))
        .env("XDG_STATE_HOME", fixture.0.join("app-state"))
        .arg("--content-root")
        .arg(&fixture.0)
        .args(["--title", "--software", "--smoke-frames", "4"])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.contains("Title sprite 0 uploaded: 2x1"), "{stderr}");
    assert!(
        stderr.contains("Menu sound ready: 1 decoded cues"),
        "{stderr}"
    );
    assert!(
        stderr.contains("Title scene presented 4 frames"),
        "{stderr}"
    );
}

#[cfg(feature = "desktop")]
#[test]
fn title_warmup_populates_and_reuses_cache_without_content_changes() {
    let fixture = Fixture::new();
    let hero = fixture.0.join("chars/Hero/Hero.def");
    let art = fixture.0.join("chars/Hero/hero.sff");
    let mut portrait = original_sff();
    portrait[68..70].copy_from_slice(&9000u16.to_le_bytes());
    fs::write(&hero, "[Info]\nname=Hero\n[Files]\nsprite=hero.sff").unwrap();
    fs::write(&art, &portrait).unwrap();
    let arena = fixture.0.join("stages/arena.def");
    let original_stage = "[Info]\nname=Arena\n[BGDef]\nspr=arena.sff\n[BG test]\nspriteno=1,0\ntile=1,1\nvelocity=1,0";
    fs::write(&arena, original_stage).unwrap();
    fs::write(arena.with_extension("sff"), original_sff()).unwrap();
    let run = || {
        let output = Command::new(env!("CARGO_BIN_EXE_custom-engine"))
            .env("SDL_VIDEO_DRIVER", "dummy")
            .env("SDL_AUDIO_DRIVER", "dummy")
            .env("LOCALAPPDATA", fixture.0.join("app-state"))
            .env("XDG_STATE_HOME", fixture.0.join("app-state"))
            .env_remove("CUSTOM_ENGINE_PREVIEW_CACHE")
            .env_remove("CUSTOM_ENGINE_PREVIEW_WARMUP")
            .env("CUSTOM_ENGINE_PREVIEW_WORKERS", "2")
            .arg("--content-root")
            .arg(&fixture.0)
            .args(["--title", "--software", "--smoke-frames", "30"])
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(output.status.success(), "{stderr}");
        stderr
    };
    let cold = run();
    assert!(
        cold.contains("complete=2, failed=0, cancelled=0, disk_hits=0"),
        "{cold}"
    );
    let warm = run();
    assert!(
        warm.contains("complete=2, failed=0, cancelled=0, disk_hits=2"),
        "{warm}"
    );
    assert!(warm.contains("cached stills=1"), "{warm}");
    assert_eq!(fs::read_to_string(&arena).unwrap(), original_stage);
    assert_eq!(
        fs::read(arena.with_extension("sff")).unwrap(),
        original_sff()
    );
    assert_eq!(fs::read(&art).unwrap(), portrait);
    assert_eq!(
        fs::read_to_string(&hero).unwrap(),
        "[Info]\nname=Hero\n[Files]\nsprite=hero.sff"
    );
}
