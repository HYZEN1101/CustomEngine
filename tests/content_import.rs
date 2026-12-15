use custom_engine::{
    catalog::{Catalog, resolve},
    sff::Archive,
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
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "custom-engine-content-{}-{now}",
            std::process::id()
        ));
        fs::create_dir_all(root.join("data")).unwrap();
        fs::create_dir_all(root.join("chars/Test Fighter")).unwrap();
        fs::create_dir_all(root.join("stages")).unwrap();
        fs::write(
            root.join("data/mugen.cfg"),
            "[Options]\nmotif = data/theme.def",
        )
        .unwrap();
        fs::write(root.join("data/theme.def"), "[Info]\nScreenpack Name = Original Fixture\n[Files]\nselect = Selection.DEF\nspr = sprites.sff\n[Select Info]\nrows=2\ncolumns=2").unwrap();
        fs::write(root.join("data/Selection.DEF"), "[Characters]\nTest Fighter,,order=2\nempty\nMissing/other.def\n[ExtraStages]\nstages/arena.def\nstages/missing.def").unwrap();
        fs::write(
            root.join("chars/Test Fighter/Test Fighter.def"),
            "[Info]\nName=Test Fighter",
        )
        .unwrap();
        fs::write(root.join("stages/arena.def"), "[Info]\nName=Original arena").unwrap();
        fs::write(root.join("data/sprites.sff"), png_sff()).unwrap();
        Self(root)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn png_sff() -> Vec<u8> {
    // Original 2x1 indexed PNG: transparent + orange pixel.
    const PNG: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 2, 0, 0, 0, 1, 8, 3,
        0, 0, 0, 195, 252, 143, 184, 0, 0, 0, 6, 80, 76, 84, 69, 0, 0, 0, 200, 100, 50, 243, 157,
        129, 20, 0, 0, 0, 11, 73, 68, 65, 84, 120, 156, 99, 96, 96, 4, 0, 0, 4, 0, 2, 191, 122, 63,
        74, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];
    let mut bytes = vec![0; 124 + PNG.len()];
    bytes[..12].copy_from_slice(b"ElecbyteSpr\0");
    bytes[13] = 1;
    bytes[15] = 2;
    let put = |buf: &mut [u8], i: usize, v: u32| buf[i..i + 4].copy_from_slice(&v.to_le_bytes());
    for (i, v) in [
        (36, 68),
        (40, 1),
        (44, 96),
        (48, 1),
        (52, 112),
        (56, (12 + PNG.len()) as u32),
        (60, (124 + PNG.len()) as u32),
    ] {
        put(&mut bytes, i, v);
    }
    bytes[72] = 2;
    bytes[74] = 1;
    bytes[82] = 10;
    bytes[83] = 8;
    put(&mut bytes, 84, 8);
    put(&mut bytes, 88, (4 + PNG.len()) as u32);
    bytes[100] = 2;
    put(&mut bytes, 108, 8);
    bytes[112..120].copy_from_slice(&[0, 0, 0, 0, 200, 100, 50, 255]);
    put(&mut bytes, 120, 2);
    bytes[124..].copy_from_slice(PNG);
    bytes
}

#[test]
fn inventory_keeps_empty_missing_and_ordered_entries() {
    let f = Fixture::new();
    let summary = Catalog::load(&f.0).unwrap();
    assert_eq!(summary.slots.len(), 3);
    assert_eq!(summary.slots[0].order, Some(2));
    assert!(summary.slots[0].resolved.is_some());
    assert!(summary.slots[1].empty);
    assert!(summary.slots[2].resolved.is_none());
    assert_eq!(summary.grid_cells, Some(4));
    assert_eq!(summary.stages.len(), 2);
    assert!(summary.stages[0].resolved.is_some());
    assert!(summary.stages[1].resolved.is_none());
    let archive = Archive::load(summary.sprite_archive.as_deref().unwrap()).unwrap();
    assert_eq!(archive.minor, 1);
    assert!(archive.can_preview(0));
    assert!(archive.preview(0).is_ok());
}

#[test]
fn resolver_rejects_traversal_and_resolves_case() {
    let f = Fixture::new();
    assert!(resolve(&f.0, &f.0, "DATA/selection.def").is_ok());
    assert!(resolve(&f.0, &f.0, "../other.def").is_err());
    assert!(resolve(&f.0, &f.0, "C:/other.def").is_err());
    assert!(resolve(&f.0, &f.0, "/other.def").is_err());
    assert!(resolve(&f.0, &f.0, "data/missing.def").is_err());
}

#[test]
fn inventory_command_is_read_only_and_reports_counts() {
    let f = Fixture::new();
    let before = fs::read(f.0.join("data/sprites.sff")).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_custom-engine"))
        .arg("--content-root")
        .arg(&f.0)
        .arg("--inventory")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        stdout
            .contains("Roster: 2 named, 1 empty, 1 unlisted grid slots, 1 available, 1 unresolved")
    );
    assert!(stdout.contains("Stages: 2 listed, 1 available, 1 unresolved"));
    assert!(stdout.contains("SFF 2.01: 1 sprite records, 1 preview candidates"));
    assert_eq!(before, fs::read(f.0.join("data/sprites.sff")).unwrap());
}

#[cfg(feature = "desktop")]
#[test]
fn original_png_renders_in_dummy_video_driver() {
    let f = Fixture::new();
    let output = Command::new(env!("CARGO_BIN_EXE_custom-engine"))
        .env("SDL_VIDEO_DRIVER", "dummy")
        .env("SDL_AUDIO_DRIVER", "dummy")
        .env("LOCALAPPDATA", f.0.join("app-state"))
        .env("XDG_STATE_HOME", f.0.join("app-state"))
        .arg("--content-root")
        .arg(&f.0)
        .args(["--software", "--smoke-frames", "2"])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.contains("Preview 0 ready: 2x1"), "{stderr}");
    assert!(
        stderr.contains("Content studio presented 2 frames"),
        "{stderr}"
    );
}
