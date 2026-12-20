use custom_engine::{
    command::{CommandBank, CommandState, InputFrame, MAX_PATTERNS, MAX_STEPS, parse_trace},
    script::CharacterScripts,
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
fn bank(defs: &[(&str, &str, u32, u32)]) -> Arc<CommandBank> {
    let mut b = CommandBank::default();
    for &(name, raw, time, buffer) in defs {
        b.add(name, raw, time, buffer).unwrap();
    }
    Arc::new(b)
}
fn state(defs: &[(&str, &str, u32, u32)]) -> CommandState {
    CommandState::new(bank(defs))
}
fn run(state: &mut CommandState, trace: &str) {
    for (f, n) in parse_trace(trace).unwrap() {
        for _ in 0..n {
            state.advance(f, 1);
        }
    }
}
#[test]
fn press_hold_release_and_buffer_boundaries() {
    let mut c = state(&[
        ("press", "a", 15, 3),
        ("held", "/a", 15, 1),
        ("released", "~a", 15, 2),
    ]);
    run(&mut c, "a");
    assert!(c.active("press") && c.active("held"));
    assert!(!c.active("released"));
    assert_eq!(c.new_names().count(), 2);
    run(&mut c, "a");
    assert!(c.active("press") && c.active("held"));
    assert_eq!(c.new_names().count(), 0);
    run(&mut c, "N");
    assert!(c.active("press") && !c.active("held") && c.active("released"));
    run(&mut c, "N");
    assert!(!c.active("press") && c.active("released"));
    run(&mut c, "N");
    assert!(!c.active("released"));
}
#[test]
fn quarter_circle_and_release_prefix_same_tick() {
    let mut c = state(&[
        ("qcf", "D,DF,F,a", 15, 1),
        ("release-qcf", "~D,DF,F,a", 15, 1),
        ("short", "~D,F,a", 15, 1),
    ]);
    run(&mut c, "D*2,DF*2,F+a");
    assert!(c.active("qcf") && c.active("release-qcf") && c.active("short"));
    c.reset();
    run(&mut c, "D*2,F+a");
    assert!(!c.active("qcf") && !c.active("release-qcf") && c.active("short"));
    c.reset();
    run(&mut c, "D,DF*20,F+a");
    assert!(!c.active("qcf") && !c.active("release-qcf"));
}
#[test]
fn repeated_tap_requires_new_edge_and_window() {
    let mut c = state(&[("dash", "F,F", 5, 1), ("double", "a,a", 5, 1)]);
    run(&mut c, "F+a*4");
    assert!(!c.active("dash") && !c.active("double"));
    run(&mut c, "N,F+a");
    assert!(c.active("dash") && c.active("double"));
    c.reset();
    run(&mut c, "F,N*6,F");
    assert!(!c.active("dash"));
}
#[test]
fn charge_and_direction_family() {
    let mut c = state(&[("charge", "~5$B,F,a", 2, 1), ("exact", "~5B,F,a", 2, 1)]);
    run(&mut c, "B*3,DB*2,F+a");
    assert!(c.active("charge") && !c.active("exact"));
    c.reset();
    run(&mut c, "B*4,F+a");
    assert!(!c.active("charge") && !c.active("exact"));
    c.reset();
    run(&mut c, "B*5,F+a");
    assert!(c.active("charge") && c.active("exact"));
}
#[test]
fn holds_and_chords_no_phantom_taps() {
    let mut c = state(&[
        ("hold", "/F,a", 2, 1),
        ("chord", "a+b", 15, 1),
        ("family", "/$D", 15, 1),
        ("exact", "/D", 15, 1),
        ("button-family", "/$a", 15, 1),
    ]);
    run(&mut c, "F*30,F+a");
    assert!(c.active("hold") && c.active("button-family"));
    run(&mut c, "F+a+b");
    assert!(c.active("chord")); // second button arrives while first is held
    run(&mut c, "F+a+b");
    assert!(!c.active("chord"));
    c.reset();
    run(&mut c, "F,N,a");
    assert!(!c.active("hold"));
    run(&mut c, "DF");
    assert!(c.active("family") && !c.active("exact"));
}
#[test]
fn strict_rejects_unmatched_intervening_changes() {
    let mut c = state(&[("strict", "D,>DF,F,a", 15, 1), ("loose", "D,DF,F,a", 15, 1)]);
    run(&mut c, "D*3,DF,F+a");
    assert!(c.active("strict") && c.active("loose"));
    c.reset();
    run(&mut c, "D,D+b,DF,F+a");
    assert!(!c.active("strict") && c.active("loose"));
    c.reset();
    run(&mut c, "D,N,DF,F+a");
    assert!(!c.active("strict") && c.active("loose"));
}
#[test]
fn names_are_case_sensitive_and_alternatives_share_expiry() {
    let mut c = state(&[
        ("Move", "a", 15, 2),
        ("Move", "b", 15, 5),
        ("move", "c", 15, 1),
    ]);
    run(&mut c, "a+b");
    assert!(c.active("Move") && !c.active("move"));
    assert_eq!(c.new_names().collect::<Vec<_>>(), ["Move"]);
    run(&mut c, "N*4");
    assert!(c.active("Move"));
    run(&mut c, "N");
    assert!(!c.active("Move"));
    run(&mut c, "c");
    assert!(c.active("move") && !c.active("Move"));
}
#[test]
fn facing_and_player_buffers_are_independent() {
    let bank = bank(&[
        ("forward", "F", 15, 1),
        ("back", "B", 15, 1),
        ("release", "~F", 15, 1),
        ("motion", "D,DF,F,a", 15, 2),
    ]);
    let mut p1 = CommandState::new(bank.clone());
    let mut p2 = CommandState::new(bank);
    let frame = InputFrame {
        x: 1,
        ..Default::default()
    };
    p1.advance(frame, 1);
    p2.advance(frame, -1);
    assert!(p1.active("forward") && p2.active("back"));
    assert!(!p2.active("forward") && !p1.active("back"));
    p1.advance(frame, -1);
    assert!(
        !p1.active("release") && !p1.active("back"),
        "side switch alone is no edge"
    );
    p1.advance(InputFrame::default(), -1);
    p1.advance(
        InputFrame {
            x: -1,
            ..Default::default()
        },
        -1,
    );
    assert!(p1.active("forward"));
}
#[test]
fn focus_rebase_reset_and_zero_time() {
    let mut c = state(&[
        ("tap", "a", 0, 0),
        ("combo", "D,F,a", 0, 0),
        ("same", "F,a", 0, 0),
        ("release", "~a", 15, 1),
    ]);
    run(&mut c, "a");
    assert!(c.active("tap"));
    c.rebase();
    run(&mut c, "a");
    assert!(!c.active("tap") && !c.active("release"));
    run(&mut c, "N");
    assert!(c.active("release"));
    c.reset();
    run(&mut c, "D,F+a");
    assert!(!c.active("combo") && c.active("same") && c.active("tap"));
    run(&mut c, "F+a");
    assert!(!c.active("same") && !c.active("tap"));
    c.reset();
    assert_eq!(c.tick(), 0);
    assert_eq!(c.active_names().count(), 0);
}
#[test]
fn deterministic_replay_and_persistent_recent() {
    let defs = bank(&[
        ("qcf", "D,DF,F,a", 15, 2),
        ("hold", "/a", 15, 1),
        ("tap", "a", 15, 1),
        ("dash", "F,F", 15, 1),
    ]);
    let mut a = CommandState::new(defs.clone());
    let mut b = CommandState::new(defs);
    let trace = parse_trace("D*2,DF,F+a,N,F,F+a,N*20").unwrap();
    for (f, n) in trace {
        for _ in 0..n {
            a.advance(f, 1);
            b.advance(f, 1);
            assert_eq!(
                a.active_names().collect::<Vec<_>>(),
                b.active_names().collect::<Vec<_>>()
            );
            assert_eq!(
                a.new_names().collect::<Vec<_>>(),
                b.new_names().collect::<Vec<_>>()
            );
        }
    }
    assert_eq!(a.active_names().count(), 0);
    assert!(a.recent_age().unwrap() >= 20);
    assert!(a.recent_names().next().is_some());
}
#[test]
fn bounded_malformed_and_large_definitions() {
    let mut b = CommandBank::default();
    for raw in ["", "F,,a", "~999999999999B", "/~/a", "a+~a", "wrong"] {
        assert!(b.add("bad", raw, 15, 1).is_err(), "{raw}");
    }
    let seq = (0..256).map(|_| "a").collect::<Vec<_>>().join(",");
    for i in 0..MAX_STEPS / 256 {
        b.add(&format!("name{i}"), &seq, 15, 1).unwrap();
    }
    assert!(b.add("overflow", "a", 15, 1).is_err());
    let mut c = CommandState::new(Arc::new(b));
    run(&mut c, "a,N,a");
    assert_eq!(c.active_names().count(), 0);
    let mut b = CommandBank::default();
    for _ in 0..MAX_PATTERNS {
        b.add("same", "a", 15, 1).unwrap();
    }
    assert!(b.add("overflow", "b", 15, 1).is_err());
    let mut c = CommandState::new(Arc::new(b));
    run(&mut c, "a");
    assert_eq!(c.new_names().count(), 1);
    for bad in ["", "Q", "D+F", "a*0", "N*3601", "N*3600,a", "N*-1", "a,,b"] {
        assert!(parse_trace(bad).is_err(), "{bad}");
    }
}
static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "ce-cmd-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(p.join("chars/test")).unwrap();
        fs::create_dir_all(p.join("data")).unwrap();
        Self(p)
    }
    fn write(&self, path: &str, text: &str) {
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
fn source_import_remap_defaults_and_errors() {
    let f = Fixture::new();
    f.write("chars/test/test.def", "[Files]\ncmd=test.cmd");
    f.write("chars/test/test.cmd","[Remap]\na=x\n[Defaults]\ncommand.time=2\ncommand.buffer.time=3\n[Command]\nname=\"test\"\ncommand=D,F,a\n[Command]\nname=\"wrong\"\ncommand=invalid\n[Command]\nname=\"direct\"\ncommand=a\nbuffer.time=0\n");
    let p = f.load();
    let b = CommandBank::compile(&p, &|| false).unwrap();
    assert_eq!(b.stats.authored, 3);
    assert_eq!(b.stats.ready, 2);
    assert_eq!(b.stats.issues, 1);
    assert!(b.diagnostics[0].contains("Unrecognized input atom"));
    assert!(CommandBank::compile(&p, &|| true).is_err());
    let mut c = CommandState::new(Arc::new(b));
    run(&mut c, "a");
    assert!(!c.active("direct"));
    c.reset();
    run(&mut c, "D,F+x");
    assert!(c.active("test") && c.active("direct"));
    run(&mut c, "N*2");
    assert!(c.active("test") && !c.active("direct"));
    run(&mut c, "N");
    assert!(!c.active("test"));
}
#[test]
fn cli_audit_and_trace_are_read_only() {
    let f = Fixture::new();
    f.write("data/mugen.cfg", "[Options]\nmotif=data/system.def");
    f.write("data/system.def", "[Files]\nselect=select.def");
    f.write(
        "data/select.def",
        "[Characters]\ntest/test.def\ntest/test.def\nstale\nempty",
    );
    f.write("chars/test/test.def", "[Files]\ncmd=test.cmd");
    let raw = "[Command]\nname=\"special\"\ncommand=~D,F,a\nbuffer.time=3\n";
    f.write("chars/test/test.cmd", raw);
    let run = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_custom-engine"))
            .arg("--content-root")
            .arg(&f.0)
            .args(args)
            .output()
            .unwrap()
    };
    let output = run(&["--command-audit"]);
    assert!(output.status.success(), "{output:?}");
    let report = String::from_utf8_lossy(&output.stdout);
    assert!(report.contains("1/1 command definitions ready"));
    assert!(
        report.contains("1 stale/unresolved slots")
            && report.contains("1 repeated installed slots")
    );
    let output = run(&["--command-trace", "chars/test/test.def", "D*2,F+a"]);
    assert!(output.status.success(), "{output:?}");
    let report = String::from_utf8_lossy(&output.stdout);
    assert!(report.contains("Tick 3 input F+a: special"), "{report}");
    assert!(report.contains("1 command activations"));
    assert!(
        !run(&["--command-trace", "chars/test/test.def", "!"])
            .status
            .success()
    );
    assert!(!run(&["--command-audit", "--software"]).status.success());
    assert!(
        String::from_utf8_lossy(&run(&["--character-commands", "chars/test/test.def"]).stdout)
            .contains("special")
    );
    assert_eq!(
        fs::read_to_string(f.0.join("chars/test/test.cmd")).unwrap(),
        raw
    );
}
#[test]
#[ignore = "requires local authorized character files"]
fn local_character_command_compile() {
    let root = PathBuf::from(std::env::var_os("CE_SCRIPT_ROOT").unwrap());
    fn gather(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in fs::read_dir(dir).unwrap().filter_map(Result::ok) {
            let p = e.path();
            if p.is_dir() {
                gather(&p, out);
            } else if p.extension().is_some_and(|s| s.eq_ignore_ascii_case("def")) {
                out.push(p);
            }
        }
    }
    let mut paths = Vec::new();
    gather(&root, &mut paths);
    paths.sort();
    let (mut total, mut ready) = (0, 0);
    for path in paths {
        let p = CharacterScripts::load(&root, &path, &|| false).unwrap();
        if p.stats.commands == 0 {
            continue;
        }
        let start = std::time::Instant::now();
        let b = CommandBank::compile(&p, &|| false).unwrap();
        eprintln!(
            "{}: {}; {:.2} ms",
            path.file_name().unwrap().to_string_lossy(),
            b.stats,
            start.elapsed().as_secs_f64() * 1000.
        );
        for d in &b.diagnostics {
            eprintln!("  {d}");
        }
        assert_eq!(b.stats.authored, p.stats.commands);
        total += b.stats.authored;
        ready += b.stats.ready;
        let mut c = CommandState::new(Arc::new(b));
        let start = std::time::Instant::now();
        for _ in 0..100 {
            run(&mut c, "N,D,DF,F+a,N,B,B+b,N,F,F+x");
        }
        eprintln!(
            "  1000 synthetic input ticks: {:.2} ms",
            start.elapsed().as_secs_f64() * 1000.
        );
    }
    eprintln!("Total: {ready}/{total} ready");
    assert!(total > 0 && ready * 100 >= total * 95);
}

#[test]
fn compiled_command_trigger_reads_live_buffer() {
    use custom_engine::expression::{Context, EntityId, EvalError, Evaluator, Value, compile};
    struct Commands<'a>(&'a CommandState);
    impl Context for Commands<'_> {
        fn query(
            &mut self,
            _entity: EntityId,
            name: &str,
            args: &[Value],
        ) -> Result<Value, EvalError> {
            if let ("command", [Value::Text(input)]) = (name, args) {
                Ok(Value::Int(i32::from(self.0.active(input))))
            } else {
                Err(EvalError::new("Only command query supplied by fixture"))
            }
        }
    }
    let mut c = state(&[("qcf", "~D,F,a", 15, 2)]);
    let program = compile("command = \"qcf\" && command != \"QCF\"").unwrap();
    let mut e = Evaluator::new(1);
    let read = |e: &mut Evaluator, c: &CommandState| e.eval(&program, &mut Commands(c), 0).unwrap();
    assert_eq!(read(&mut e, &c), Value::Int(0));
    run(&mut c, "D,F+a");
    assert_eq!(read(&mut e, &c), Value::Int(1));
    run(&mut c, "N");
    assert_eq!(read(&mut e, &c), Value::Int(1));
    run(&mut c, "N");
    assert_eq!(read(&mut e, &c), Value::Int(0));
}

#[test]
fn legacy_remap_isolated_dash_recovery_and_invalid_key_isolation() {
    let f = Fixture::new();
    f.write("chars/test/test.def", "[Files]\ncmd=test.cmd\nst=other.cns");
    let raw = "[Remap]\ns = s                         -\na = x \t-\nb = z-\nc = z - garbage\ny = invalid\n[Command]\nname=\"start\"\ncommand=s\n[Command]\nname=\"remapped\"\ncommand=a\n[Command]\nname=\"bad-b\"\ncommand=b\n[Command]\nname=\"bad-c\"\ncommand=c\n[Command]\nname=\"bad-y\"\ncommand=y\n[Command]\nname=\"direction\"\ncommand=F\n[Command]\nname=\"unaffected\"\ncommand=z\n";
    f.write("chars/test/test.cmd", raw);
    // The invalid b mapping in the CMD file must not affect other files.
    f.write(
        "chars/test/other.cns",
        "[Command]\nname=\"other-b\"\ncommand=b",
    );
    let p = f.load();
    let b = CommandBank::compile(&p, &|| false).unwrap();
    assert_eq!(b.stats.authored, 8);
    assert_eq!(b.stats.ready, 5);
    assert_eq!(b.stats.issues, 3);
    assert_eq!(b.stats.recovered_remaps, 2);
    assert_eq!(b.stats.invalid_remaps, 3);
    assert!(b.remap_diagnostics[0].contains("Recovered remap s = s"));
    assert!(b.remap_diagnostics[2].contains("Invalid remap b = \"z-\""));
    assert!(b.diagnostics[0].contains("Invalid CMD button remap for 'b'"));
    let mut c = CommandState::new(Arc::new(b));
    run(&mut c, "F+s+x+z+b+c+y");
    for name in ["start", "remapped", "direction", "unaffected", "other-b"] {
        assert!(c.active(name), "{name}");
    }
    for name in ["bad-b", "bad-c", "bad-y"] {
        assert!(!c.active(name), "{name}");
    }
    assert_eq!(
        fs::read_to_string(f.0.join("chars/test/test.cmd")).unwrap(),
        raw
    );
}

#[test]
fn remap_last_assignment_wins_and_recovery_does_not_rewrite_source() {
    let f = Fixture::new();
    f.write("chars/test/test.def", "[Files]\ncmd=test.cmd");
    f.write("chars/test/test.cmd", "[Remap]\na=garbage\na = x -\nb = y -\nb=garbage\n[Command]\nname=\"a\"\ncommand=a\n[Command]\nname=\"b\"\ncommand=b");
    let b = CommandBank::compile(&f.load(), &|| false).unwrap();
    assert_eq!(b.stats.ready, 1);
    assert_eq!(b.stats.issues, 1);
    assert_eq!(b.stats.recovered_remaps, 2);
    assert_eq!(b.stats.invalid_remaps, 2);
    let mut c = CommandState::new(Arc::new(b));
    run(&mut c, "x+y");
    assert!(c.active("a"));
    assert!(!c.active("b"));
}

#[test]
fn held_predicates_expire_on_release_even_with_large_default_buffer() {
    let mut c = CommandState::new(bank(&[
        ("held_up", "/$U", 1, 5),
        ("held_back", "/$B", 1, 5),
        ("held_buttons", "/a+/b", 1, 5),
        ("tap", "a", 1, 5),
        ("motion", "/F,b", 5, 5),
    ]));
    run(&mut c, "UB+a+b");
    assert!(c.active("held_up") && c.active("held_back"));
    assert!(c.active("held_buttons") && c.active("tap"));
    run(&mut c, "N");
    assert!(!c.active("held_up") && !c.active("held_back") && !c.active("held_buttons"));
    assert!(c.active("tap"));
    run(&mut c, "F+b,N");
    assert!(c.active("motion"));
}

#[test]
fn completed_attack_buffer_survives_hitpause_but_held_predicates_follow_release() {
    let mut c = state(&[
        ("tap", "a", 15, 1),
        ("held", "/$B", 1, 1),
        ("motion", "D,DF,F,b", 12, 2),
    ]);
    let back_a = InputFrame {
        x: -1,
        buttons: custom_engine::command::button_bit('a'),
        ..Default::default()
    };
    c.advance_with_hitpause(back_a, 1, true);
    assert!(c.active("tap") && c.active("held"));
    for _ in 0..8 {
        c.advance_with_hitpause(InputFrame::default(), 1, true);
        assert!(c.active("tap"));
        assert!(!c.active("held"));
    }
    c.advance(InputFrame::default(), 1);
    assert!(
        c.active("tap"),
        "one-frame input remains visible on first actionable tick"
    );
    c.advance(InputFrame::default(), 1);
    assert!(!c.active("tap"));
    c.reset();
    for (frame, _) in parse_trace("D,DF,F+b").unwrap() {
        c.advance_with_hitpause(frame, 1, true);
    }
    assert!(c.active("motion"));
    c.advance_with_hitpause(InputFrame::default(), 1, true);
    c.advance(InputFrame::default(), 1);
    assert!(c.active("motion"));
}
