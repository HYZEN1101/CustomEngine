use custom_engine::content::{ContentReport, EntryStatus};
use std::{
    fs,
    path::PathBuf,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

struct TempDir(PathBuf);
impl TempDir {
    fn new() -> Self {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "custom-engine-test-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn content_probe_identifies_missing_wrong_and_present_without_writing() {
    let directory = TempDir::new();
    let root = &directory.0;
    fs::create_dir(root.join("data")).unwrap();
    fs::write(root.join("data/mugen.cfg"), "; test").unwrap();
    fs::write(root.join("font"), "wrong type").unwrap();
    fs::create_dir(root.join("chars")).unwrap();
    let before = fs::read(root.join("data/mugen.cfg")).unwrap();
    let report = ContentReport::probe(root.clone());
    assert!(report.layout_detected());
    assert_eq!(report.present_count(), 3);
    assert!(
        report
            .entries
            .iter()
            .any(|e| e.relative_path == "font" && e.status == EntryStatus::WrongType)
    );
    assert!(
        report
            .entries
            .iter()
            .any(|e| e.relative_path == "sound" && e.status == EntryStatus::Missing)
    );
    assert_eq!(before, fs::read(root.join("data/mugen.cfg")).unwrap());
    assert_eq!(fs::read_dir(root).unwrap().count(), 3);
}

#[test]
fn binary_detects_explicit_content_root_and_reports_without_window() {
    let directory = TempDir::new();
    fs::create_dir(directory.0.join("data")).unwrap();
    fs::write(directory.0.join("data/mugen.cfg"), "; fixture").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_custom-engine"))
        .arg("--content-root")
        .arg(&directory.0)
        .arg("--inspect")
        .output()
        .unwrap();
    assert!(output.status.success());
    let output = String::from_utf8(output.stdout).unwrap();
    assert!(output.contains("Legacy layout: detected"));
    assert!(output.contains("Found 2/9 expected paths."));
}

#[test]
fn binary_headless_trace_is_repeatable() {
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_custom-engine"))
            .args(["--headless-ticks", "600"])
            .output()
            .unwrap()
    };
    let a = run();
    let b = run();
    assert!(a.status.success());
    assert!(b.status.success());
    assert_eq!(a.stdout, b.stdout);
    assert_eq!(
        String::from_utf8(a.stdout).unwrap().trim(),
        "ticks=600 x=604 y=279 fingerprint=cb71815b6aaa20e1"
    );
}
