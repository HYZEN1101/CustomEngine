use custom_engine::script::{
    CharacterScripts, Direction, Encoding, FILE_BYTES, InputKey, Role, parse_sequence,
    resolve_manifest,
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};
static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "ce-script-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(p.join("chars/test/sub")).unwrap();
        fs::create_dir_all(p.join("data")).unwrap();
        Self(p)
    }
    fn write(&self, path: &str, text: impl AsRef<[u8]>) {
        fs::write(self.0.join(path), text).unwrap();
    }
    fn load(&self) -> CharacterScripts {
        CharacterScripts::load(&self.0, &self.0.join("chars/test/test.def"), &|| false).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
#[test]
fn physical_files_roles_duplicate_ids_and_controller_order() {
    let f = Fixture::new();
    f.write("chars/test/test.def", "[Files]\nCNS = a.txt\nST = A.TXT\nST0=a.txt\nst2=sub/../Second.bmp\nst1=first.zip\nstcommon=COMMON.CNS\ncmd=c.gif\n");
    f.write("chars/test/a.txt", "[Data]\nLife = 1234\n[StateDef 0]\ntype=S\n[State -1, label rather than owner]\ntype=VarSet\ntrigger1=1\nv=1\nvalue=3\n[State 999, next]\ntype=ChangeState\ntrigger1=1\nvalue=200\n");
    f.write(
        "chars/test/first.zip",
        "[Statedef -2]\n[State -2,a]\ntype=Null\n",
    );
    f.write(
        "chars/test/Second.bmp",
        "[Statedef 0]\n[State 0,duplicate]\ntype=VelSet\n",
    );
    f.write(
        "data/common.cns",
        "[Statedef 0]\n[State 0,common]\ntype=Null\n",
    );
    f.write("chars/test/c.gif", "[Command]\nname=\"Test\"\ncommand=~D, DF, F, b\n[Statedef -1]\n[State -1,command]\ntype=ChangeState\n");
    let p = f.load();
    assert_eq!(p.stats.files, 5);
    assert_eq!(
        p.files[0].roles,
        [Role::Constants, Role::States, Role::NumberedStates(0)]
    );
    assert_eq!(p.stats.states, 5);
    assert_eq!(p.stats.distinct_states, 3);
    assert_eq!(p.stats.duplicate_states, 2);
    assert_eq!(p.stats.controllers, 6);
    assert_eq!(p.stats.commands, 1);
    assert_eq!(p.stats.diagnostics, 0);
    let state = &p.states[p.state_index[&0][0]];
    let (file, first) = p.section(state.controllers[0]).unwrap();
    assert_eq!(file.header(first), "State -1, label rather than owner");
    assert_eq!(file.get(first, "TYPE"), Some("VarSet"));
    let (file, second) = p.section(state.controllers[1]).unwrap();
    assert_eq!(file.get(second, "type"), Some("ChangeState"));
    assert!(p.state_index.contains_key(&-2));
    assert!(p.state_index.contains_key(&-1));
}
#[test]
fn raw_expressions_quotes_trigger_groups_and_source_lines() {
    let f = Fixture::new();
    f.write("chars/test/test.def", "[Files]\nst=s.cns");
    f.write("chars/test/s.cns", "\u{feff}[StateDef 12]\r\n[State 0, Test] ; header\r\nType=ChangeState\r\ntriggerALL = command = \"A;B\" ; outside\r\ntriggerall = life > 0\r\ntrigger2 = var(1) := 2\r\nTRIGGER1 = (time = 0) && (p2bodydist X < 50)\r\ntrigger1 = animelem = 2, >= 0\r\nvalue = ifelse(var(1) = 1, 100, 200) ; comment\r\n");
    let p = f.load();
    let (file, s) = p.section(p.states[0].controllers[0]).unwrap();
    assert_eq!(s.line, 2);
    let groups = file.trigger_groups(s);
    assert_eq!(groups.all.len(), 2);
    assert_eq!(file.value(groups.all[0]), "command = \"A;B\"");
    assert_eq!(groups.all[0].line, 4);
    assert_eq!(groups.groups.keys().copied().collect::<Vec<_>>(), [1, 2]);
    assert_eq!(groups.groups[&1].len(), 2);
    assert_eq!(file.value(groups.groups[&1][1]), "animelem = 2, >= 0");
    assert_eq!(file.get(s, "value"), Some("ifelse(var(1) = 1, 100, 200)"));
}
#[test]
fn command_alternatives_case_chords_zero_timing_and_defaults() {
    let f = Fixture::new();
    f.write("chars/test/test.def", "[Files]\ncmd=cmd.txt");
    f.write("chars/test/cmd.txt", "[Remap]\nb = x\n[Defaults]\ncommand.time=0\ncommand.buffer.time=1\n[Command]\nname=\"ABC\"\ncommand=~30$B, >F, /b+x\ntime=0\nbuffer.time=2\n[Command]\nname=\"ABC\"\ncommand=D, DF, F, b\n[Command]\nname=\"abc\"\ncommand=B\n");
    let p = f.load();
    assert_eq!(p.stats.commands, 3);
    assert_eq!(p.distinct_command_names(), 2);
    assert_eq!(p.stats.command_errors, 0);
    let (file, section) = p.section(p.commands[0]).unwrap();
    let spec = file.command_spec(section).unwrap();
    assert_eq!(spec.name, "ABC");
    assert_eq!(spec.time, Some(0));
    assert_eq!(spec.buffer_time, Some(2));
    assert_eq!(spec.default_time, Some(0));
    assert_eq!(spec.default_buffer_time, Some(1));
    assert_eq!(spec.sequence[0][0].release, Some(30));
    assert!(spec.sequence[0][0].multi_direction);
    assert!(spec.sequence[1][0].strict);
    assert_eq!(spec.sequence[0][0].key, InputKey::Direction(Direction::B));
    assert!(spec.sequence[2][0].hold);
    assert_eq!(spec.sequence[2][0].key, InputKey::Button('b'));
    assert_eq!(spec.sequence[2][1].key, InputKey::Button('x'));
    assert!(parse_sequence("F,,a").is_err());
    assert!(parse_sequence("~999999999999F").is_err());
}
#[test]
fn malformed_sections_and_orphans_preserved_without_fabricated_ownership() {
    let f = Fixture::new();
    f.write(
        "chars/test/test.def",
        "[Files]\nst=bad.cns\nst1=not-there.txt\ncmd=bad.cmd\n",
    );
    f.write("chars/test/bad.cns", "[State 100,orphan]\ntype=Null\n[Statedef nope]\n[State 0,still orphan]\nfoo\n[Statedef -3]\n[State -1, valid]\ntype=Null\n[Broken\n[State 1, not owned]\ntype=Null\n");
    f.write(
        "chars/test/bad.cmd",
        "[Command]\nname=weird\ncommand=?\n[Command]\ncommand=b\n",
    );
    let p = f.load();
    assert_eq!(p.stats.missing, 1);
    assert_eq!(p.stats.states, 1);
    assert_eq!(p.stats.orphan_controllers, 3);
    assert_eq!(p.states[0].controllers.len(), 1);
    assert_eq!(p.stats.commands, 2);
    assert_eq!(p.stats.command_errors, 2);
    assert!(p.stats.diagnostics >= 7);
    let file = p
        .files
        .iter()
        .find(|f| f.path.ends_with("bad.cns"))
        .unwrap();
    let section = file.sections.iter().find(|s| s.line == 4).unwrap();
    let raw = &file.rows(section)[0];
    assert_eq!(file.key(raw), None);
    assert_eq!(file.value(raw), "foo");
    assert_eq!(raw.line, 5);
}
#[test]
fn semicolons_in_headers_and_missing_bracket_do_not_drop_state_controllers() {
    let f = Fixture::new();
    f.write("chars/test/test.def", "[Files]\nst=legacy.txt");
    f.write("chars/test/legacy.txt", "[Statedef 0]\n[State 0, label;]\ntype=Null\n[State 0, missing bracket\ntype=Null\n[State 0, next]\ntype=Null\n");
    let p = f.load();
    assert_eq!(p.stats.controllers, 3);
    assert_eq!(p.stats.orphan_controllers, 0);
    assert_eq!(p.stats.recovered_headers, 1);
    assert_eq!(p.states[0].controllers.len(), 3);
    let (file, s) = p.section(p.states[0].controllers[0]).unwrap();
    assert_eq!(file.header(s), "State 0, label;");
    let (_, s) = p.section(p.states[0].controllers[1]).unwrap();
    assert!(s.recovered);
}
#[test]
fn byte_encoding_and_utf16_preserve_legacy_text_without_replacement() {
    let f = Fixture::new();
    f.write(
        "chars/test/test.def",
        "[Files]\nst=legacy.cns\ncmd=wide.txt",
    );
    f.write(
        "chars/test/legacy.cns",
        b"[Statedef 0]\n[State 0,\x81\x82]\ntype=Null\ntrigger1=1\n",
    );
    let utf16: Vec<u8> = [0xff, 0xfe]
        .into_iter()
        .chain(
            "[Command]\rname=\"Wide\"\rcommand=b\r"
                .encode_utf16()
                .flat_map(u16::to_le_bytes),
        )
        .collect();
    f.write("chars/test/wide.txt", utf16);
    let p = f.load();
    let (file, s) = p.section(p.states[0].controllers[0]).unwrap();
    assert_eq!(file.encoding, Encoding::LegacyBytes);
    assert!(file.header(s).contains("\u{81}\u{82}"));
    assert!(!file.source().contains('\u{fffd}'));
    let (file, s) = p.section(p.commands[0]).unwrap();
    assert_eq!(file.encoding, Encoding::Utf16Le);
    assert_eq!(s.line, 1);
    assert_eq!(file.command_spec(s).unwrap().name, "Wide");
}
#[test]
fn path_boundary_and_large_binary_files_fail_softly() {
    let f = Fixture::new();
    f.write(
        "chars/test/test.def",
        "[Files]\nst=../../data/shared.cns\nst0=../../../outside\nst1=big.cns\nst2=binary.zip\n",
    );
    f.write("data/shared.cns", "[Statedef 0]");
    let big = fs::File::create(f.0.join("chars/test/big.cns")).unwrap();
    big.set_len((FILE_BYTES + 1) as u64).unwrap();
    f.write("chars/test/binary.zip", b"PK\x03\x04\x00");
    let p = f.load();
    assert_eq!(p.stats.files, 1);
    assert_eq!(p.stats.missing, 1);
    assert_eq!(p.stats.skipped, 2);
    assert_eq!(p.stats.states, 1);
    assert!(resolve_manifest(&f.0, "../outside").is_err());
    assert!(resolve_manifest(&f.0, "/outside").is_err());
    assert!(resolve_manifest(&f.0, "C:/outside").is_err());
}
#[test]
fn record_budget_skips_large_script_but_other_files_survive() {
    let f = Fixture::new();
    f.write(
        "chars/test/test.def",
        "[Files]\nst=too-many.cns\nst1=okay.cns",
    );
    f.write(
        "chars/test/too-many.cns",
        format!(
            "[Statedef 2]\n{}",
            "x=0\n".repeat(custom_engine::script::RECORD_LIMIT)
        ),
    );
    f.write("chars/test/okay.cns", "[Statedef 0]");
    let p = f.load();
    assert_eq!(p.stats.skipped, 1);
    assert_eq!(p.stats.states, 1);
    assert!(p.state_index.contains_key(&0));
    assert!(p.stats.records < custom_engine::script::RECORD_LIMIT);
}
#[cfg(unix)]
#[test]
fn symbolic_link_reference_is_rejected() {
    let f = Fixture::new();
    f.write("chars/test/test.def", "[Files]\nst=alias.cns");
    f.write("data/safe.cns", "[Statedef 0]");
    std::os::unix::fs::symlink(f.0.join("data/safe.cns"), f.0.join("chars/test/alias.cns"))
        .unwrap();
    let p = f.load();
    assert_eq!(p.stats.missing, 1);
    assert_eq!(p.stats.files, 0);
}
#[test]
fn cancellation_is_checked_and_diagnostics_bounded() {
    let f = Fixture::new();
    f.write("chars/test/test.def", "[Files]\nst=s.cns");
    f.write(
        "chars/test/s.cns",
        format!("[Statedef 0]\n{}", "dangling text\n".repeat(1000)),
    );
    let p = f.load();
    assert_eq!(p.diagnostics.total, 1000);
    assert_eq!(p.diagnostics.items.len(), 64);
    let calls = AtomicUsize::new(0);
    let result = CharacterScripts::load(&f.0, &f.0.join("chars/test/test.def"), &|| {
        calls.fetch_add(1, Ordering::Relaxed) > 5
    });
    assert!(result.is_err());
}
#[test]
fn no_implicit_execution_and_cli_read_only_audit() {
    let f = Fixture::new();
    f.write("data/mugen.cfg", "[Options]\nmotif=data/system.def");
    f.write("data/system.def", "[Files]\nselect=select.def");
    f.write(
        "data/select.def",
        "[Characters]\ntest/test.def\ntest/test.def\nstale\nempty\n",
    );
    f.write("chars/test/test.def", "[Files]\nst=script.cns");
    f.write(
        "chars/test/script.cns",
        "[Statedef 0]\n[State 0, loop]\ntype=ChangeState\ntrigger1=1/0\nvalue=0\n",
    );
    let run = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_custom-engine"))
            .arg("--content-root")
            .arg(&f.0)
            .args(args)
            .output()
            .unwrap()
    };
    let output = run(&["--character-scripts", "chars/test/test.def"]);
    assert!(output.status.success(), "{:?}", output);
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("1 state blocks"));
    assert!(text.contains("changestate: 1"));
    assert!(text.contains("no expressions, commands or controllers executed"));
    let output = run(&["--script-audit"]);
    assert!(output.status.success(), "{:?}", output);
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("1 unique parsed"));
    assert!(text.contains("1 stale/unresolved slots"));
    assert!(text.contains("1 repeated installed slots"));
    assert!(
        !run(&["--character-scripts", "../elsewhere.def"])
            .status
            .success()
    );
    assert!(!run(&["--script-audit", "--software"]).status.success());
    assert_eq!(
        fs::read_to_string(f.0.join("chars/test/script.cns")).unwrap(),
        "[Statedef 0]\n[State 0, loop]\ntype=ChangeState\ntrigger1=1/0\nvalue=0\n"
    );
}
#[test]
#[ignore = "requires local authorized character files"]
fn local_characters() {
    let root = PathBuf::from(std::env::var_os("CE_SCRIPT_ROOT").unwrap());
    let mut manifests = Vec::new();
    fn gather(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).unwrap().filter_map(Result::ok) {
            let p = entry.path();
            if p.is_dir() {
                gather(&p, out);
            } else if p
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("def"))
            {
                out.push(p);
            }
        }
    }
    gather(&root, &mut manifests);
    assert!(!manifests.is_empty());
    for path in manifests {
        let start = std::time::Instant::now();
        let p = CharacterScripts::load(&root, &path, &|| false).unwrap();
        if p.stats.files == 0 {
            continue;
        }
        eprintln!(
            "{}: {}; {:.1} ms",
            path.file_name().unwrap().to_string_lossy(),
            p.stats,
            start.elapsed().as_secs_f64() * 1000.
        );
        for d in p.diagnostics.items.iter().take(5) {
            eprintln!("  {d}");
        }
        assert!(p.stats.controllers > 0);
        assert!(p.stats.commands > 0);
        assert!(p.state_index.contains_key(&0));
        assert_eq!(p.stats.orphan_controllers, 0);
        assert_eq!(p.stats.command_errors, 0);
    }
}
