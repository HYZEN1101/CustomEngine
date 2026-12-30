use custom_engine::{
    expression::{Context, EntityId, EvalError, Evaluator, Value, compile},
    expression_import::{CompiledTriggers, DemoContext, Variables},
    script::CharacterScripts,
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};
fn demo(s: &str) -> Value {
    Evaluator::new(42)
        .eval(
            &compile(s).unwrap_or_else(|e| panic!("{s}: {e}")),
            &mut DemoContext::default(),
            0,
        )
        .unwrap_or_else(|e| panic!("{s}: {e}"))
}
#[test]
fn arithmetic_precedence_types_overflow_and_comparisons() {
    for (source, n) in [
        ("2 + 3 * 4", 14),
        ("(2+3)*4", 20),
        ("2**3**2", 512),
        ("-7/2", -3),
        ("7%4", 3),
        ("2147483647+1", i32::MIN),
        ("0xff & 15", 15),
        ("(1|2)^1", 2),
        ("~0", -1),
        ("1 < 2 && 3 >= 3", 1),
        ("1 ^^ 0", 1),
        ("!0 || 0", 1),
        ("5 = 5.0", 1),
        ("5 != 5.0", 0),
        ("floor(-1.5)", -2),
        ("ceil(1.5)", 2),
        ("abs(-5)", 5),
        ("time % ifelse(time < 15, 4, 3) = 0", 1),
    ] {
        assert_eq!(demo(source), Value::Int(n), "{source}");
    }
    assert_eq!(demo("1 / 2.0"), Value::Float(0.5));
    assert_eq!(demo(".5 + 1e-1"), Value::Float(0.6));
    assert_eq!(demo("log(2,8)"), Value::Float(3.));
    assert_eq!(demo("sqrt(9)"), Value::Float(3.));
}
#[test]
fn legacy_math_constants_do_not_require_an_entity_query() {
    assert_eq!(demo("PI"), Value::Float(f64::from(std::f32::consts::PI)));
    assert_eq!(demo("e"), Value::Float(f64::from(std::f32::consts::E)));
    let angle = demo("-1 * (PI / 4.0 - atan(-2.0/abs(-2.0))) / PI * 180")
        .number()
        .unwrap();
    assert!((angle + 90.).abs() < 0.00001);
}
#[test]
fn intervals_include_exclude_and_parentheses() {
    for (source, n) in [
        ("2 = [2,4]", 1),
        ("2 = (2,4]", 0),
        ("4 = [2,4)", 0),
        ("3 = (2,4)", 1),
        ("3 != [2,4]", 0),
        ("4 != [2,4)", 1),
        ("3 = (1+2)", 1),
        ("4 = (1+2)+1", 1),
        ("time = [10,15] && ctrl", 1),
        ("enemynear,life = [700,800]", 1),
    ] {
        assert_eq!(demo(source), Value::Int(n), "{source}");
    }
}
#[test]
fn redirection_case_and_query_arguments() {
    for (source, n) in [
        ("EnemyNear, Life = 750", 1),
        ("enemy,life < .8*enemy,lifemax", 1),
        ("enemynear(0),id = 1 && id = 0", 1),
        ("playerid(1),pos x > pos x", 1),
        ("Root, life = const(data.life)", 1),
        ("StateType = S && MoveType != H", 1),
        ("command = \"demo\"", 1),
        ("command != \"Demo\"", 1),
        ("animelem = 1", 1),
        ("animelem = 1, >= 0", 1),
        ("animelem = 1,0", 1),
        ("(animelem = 1,0)", 1),
        ("timemod = 4,0", 1),
        ("animelem = 1, != 0", 0),
        ("animelem = 5", 0),
        ("animelem = 5, >= 0", 0),
        ("animelem = 5, != 0", 0),
        ("ctrl && EnemyNear, command = \"demo\"", 1),
        ("abs(vel x) = 0", 1),
    ] {
        assert_eq!(demo(source), Value::Int(n), "{source}");
    }
}
#[test]
fn assignment_short_circuit_and_conditional_eagerness() {
    let mut e = Evaluator::new(123);
    let mut ctx = DemoContext::default();
    let mut run = |s: &str| e.eval(&compile(s).unwrap(), &mut ctx, 0).unwrap();
    assert_eq!(run("var(0) := 0 || 1"), Value::Int(1));
    assert_eq!(run("var(0)"), Value::Int(0));
    assert_eq!(run("1 || (var(0) := 99)"), Value::Int(1));
    assert_eq!(run("var(0)"), Value::Int(0));
    assert_eq!(run("0 && (var(0) := 99)"), Value::Int(0));
    assert_eq!(run("cond(1, var(1) := 3, var(1) := 8)"), Value::Int(3));
    assert_eq!(run("var(1)"), Value::Int(3));
    assert_eq!(run("ifelse(1, var(1) := 3, var(1) := 8)"), Value::Int(3));
    assert_eq!(run("var(1)"), Value::Int(8));
    assert_eq!(run("enemynear,var(0) := 7"), Value::Int(7));
    assert_eq!(run("enemynear,var(0)"), Value::Int(7));
    assert_eq!(run("var(0)"), Value::Int(0));
    assert_eq!(run("fvar(2) := 1.75"), Value::Float(1.75));
    assert_eq!(run("fvar(2)"), Value::Float(1.75));
    assert_eq!(run("sysvar(4) := 1.75"), Value::Int(1));
}
#[test]
fn deterministic_rng_and_repeated_program_execution() {
    let p = compile("random").unwrap();
    let mut a = Evaluator::new(7);
    let mut b = Evaluator::new(7);
    let mut c = Evaluator::new(8);
    let mut env = DemoContext::default();
    let mut different = false;
    for _ in 0..1000 {
        let a = a.eval(&p, &mut env, 0).unwrap();
        let b = b.eval(&p, &mut env, 0).unwrap();
        let c = c.eval(&p, &mut env, 0).unwrap();
        assert_eq!(a, b);
        assert!((0..=999).contains(&a.integer().unwrap()));
        different |= a != c;
    }
    assert!(different);
}
#[test]
fn unavailable_queries_and_invalid_numeric_operations_fail_explicitly() {
    let mut e = Evaluator::new(0);
    let mut ctx = DemoContext::default();
    for source in [
        "1/0",
        "0.0/0",
        "var(60)",
        "fvar(-1)",
        "helper(2),life",
        "unknown",
        "sqrt(-1)",
        "1 + \"x\"",
        "ifelse(1,2,1/0)",
    ] {
        assert!(
            e.eval(&compile(source).expect(source), &mut ctx, 0)
                .is_err(),
            "{source}"
        );
    }
    for source in [
        "1+",
        "(2",
        "1 = [2]",
        "[1,2]",
        "time := 1",
        "var(0) := ",
        "\"oops",
        "1 2",
        "1 &^ 2",
        "2e",
        "?",
    ] {
        assert!(compile(source).is_err(), "{source}");
    }
    assert_eq!(demo("0 && unknown"), Value::Int(0));
    assert_eq!(demo("cond(1,42,1/0)"), Value::Int(42));
    assert!(compile(&format!("{}1{}", "(".repeat(120), ")".repeat(120))).is_err());
    assert!(compile(&"1+".repeat(3000)).is_err());
    let mut vars = Variables::default();
    assert!(vars.write("var", 60, Value::Int(1)).is_err());
    assert!(vars.write("fvar", 1, Value::Float(f64::NAN)).is_err());
}
#[derive(Default)]
struct Special {
    calls: Vec<(EntityId, String, Vec<Value>)>,
}
impl Context for Special {
    fn query(&mut self, e: EntityId, name: &str, args: &[Value]) -> Result<Value, EvalError> {
        self.calls.push((e, name.to_owned(), args.to_vec()));
        Ok(match name {
            "animelemvalid" => Value::Int(1),
            "animelemtime" => Value::Int(4),
            "hitdefattr" | "projhit" => Value::Int(1),
            "projhittime" => Value::Int(3),
            "gethitvar" => Value::Int(5),
            _ => return Err(EvalError::new("Unexpected special query")),
        })
    }
    fn redirect(
        &mut self,
        e: EntityId,
        selector: &str,
        index: Option<i32>,
    ) -> Result<EntityId, EvalError> {
        match (e, selector, index) {
            (0, "helper", Some(8)) => Ok(2),
            (2, "root", None) => Ok(0),
            _ => Err(EvalError::new("No target")),
        }
    }
}
#[test]
fn legacy_forms_delegate_authored_arguments_and_context() {
    let mut ctx = Special::default();
    let mut eval = Evaluator::new(1);
    let p=compile("helper(8), animelem = 2, >= 3 && root, hitdefattr = SCA,AA,AP && projhit123 = 1, <= 5 && gethitvar(fall.damage) = 5").unwrap();
    // root here is in the original caller context, not helper's context.
    assert!(eval.eval(&p, &mut ctx, 0).is_err());
    ctx.calls.clear();
    let p=compile("helper(8),root, hitdefattr = SCA,AA,AP && helper(8),animelem = 2, >= 3 && projhit123 = 1, <= 5 && gethitvar(fall.damage) = 5").unwrap();
    assert_eq!(eval.eval(&p, &mut ctx, 0).unwrap(), Value::Int(1));
    assert_eq!(
        ctx.calls[0],
        (
            0,
            "hitdefattr".into(),
            vec![Value::text("sca"), Value::text("aa"), Value::text("ap")]
        )
    );
    assert_eq!(
        ctx.calls[1],
        (2, "animelemvalid".into(), vec![Value::Int(2)])
    );
    assert_eq!(
        ctx.calls[2],
        (2, "animelemtime".into(), vec![Value::Int(2)])
    );
    assert_eq!(
        ctx.calls[3],
        (0, "projhittime".into(), vec![Value::Int(123)])
    );
    assert_eq!(
        ctx.calls[4],
        (0, "projhittime".into(), vec![Value::Int(123)])
    );
    assert_eq!(
        ctx.calls[5],
        (0, "gethitvar".into(), vec![Value::text("fall.damage")])
    );
}
static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "ce-expr-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(p.join("chars/test")).unwrap();
        fs::create_dir_all(p.join("data")).unwrap();
        Self(p)
    }
    fn write(&self, p: &str, s: &str) {
        fs::write(self.0.join(p), s).unwrap();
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
fn compile_groups_deduplicate_and_fail_closed() {
    let f = Fixture::new();
    f.write(
        "chars/test/test.def",
        "[Files]\ncns=script.cns\nst=script.cns",
    );
    f.write("chars/test/script.cns","[Data]\nlife=1234\n[Velocity]\nwalk.fwd=2.5,0\n[Statedef 0]\n[State 0, first]\ntype=Null\ntriggerall=1\ntriggerall=ctrl\ntrigger1=0\ntrigger1=unavailable\ntrigger2=1\ntrigger2=time=12\n[State 0, second]\ntype=Null\ntrigger1=1\ntrigger1=1\n[State 0, broken]\ntype=Null\ntrigger1=1\ntrigger2=broken ?\n[State 0, empty]\ntype=Null\ntriggerall=1\n[State 0, invalid key]\ntype=Null\ntrigger0=1\ntrigger1=1\n");
    let p = f.load();
    let c = CompiledTriggers::compile(&p, &|| false).unwrap();
    assert_eq!(c.stats.controllers, 5);
    assert_eq!(c.stats.ready, 2);
    assert_eq!(c.stats.no_groups, 1);
    assert_eq!(c.stats.rows, 12);
    assert_eq!(c.stats.compiled, 11);
    assert_eq!(c.stats.syntax_errors, 1);
    assert_eq!(c.stats.invalid_keys, 1);
    let needs = c.context_requirements();
    assert!(needs.contains_key(&(false, "time".into())));
    assert!(needs.contains_key(&(false, "unavailable".into())));
    assert!(c.stats.reused > 0);
    assert_eq!(c.constants.get("DATA.LIFE"), Some(Value::Int(1234)));
    assert_eq!(
        c.constants.get("velocity.walk.fwd.x"),
        Some(Value::Float(2.5))
    );
    assert_eq!(c.constants.get("velocity.walk.fwd.y"), Some(Value::Int(0)));
    let a = c.controller(p.states[0].controllers[0]).unwrap();
    assert_eq!(a.groups[0].number, 1);
    assert_eq!(a.groups[0].expressions.len(), 2);
    let mut e = Evaluator::new(1);
    let mut ctx = DemoContext::default();
    assert!(c.evaluate(a, &mut e, &mut ctx, 0).unwrap());
    assert!(c.evaluate(&c.controllers[1], &mut e, &mut ctx, 0).unwrap());
    assert!(c.evaluate(&c.controllers[2], &mut e, &mut ctx, 0).is_err());
    assert!(!c.evaluate(&c.controllers[3], &mut e, &mut ctx, 0).unwrap());
    assert!(c.evaluate(&c.controllers[4], &mut e, &mut ctx, 0).is_err());
    assert!(CompiledTriggers::compile(&p, &|| true).is_err());
}
#[test]
fn cli_demo_and_read_only_expression_audit() {
    let f = Fixture::new();
    f.write("data/mugen.cfg", "[Options]\nmotif=data/system.def");
    f.write("data/system.def", "[Files]\nselect=select.def");
    f.write(
        "data/select.def",
        "[Characters]\ntest/test.def\ntest/test.def\nstale\nempty\n",
    );
    f.write("chars/test/test.def", "[Files]\nst=script.cns");
    f.write("chars/test/script.cns","[Statedef 0]\n[State 0, a]\ntype=Null\ntrigger1=time=12\ntrigger2=1/0\n[State 0, bad]\ntype=Null\ntrigger1=?");
    let run = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_custom-engine"))
            .arg("--content-root")
            .arg(&f.0)
            .args(args)
            .output()
            .unwrap()
    };
    let output = run(&["--expression-audit"]);
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("2/3 trigger rows compiled"));
    assert!(text.contains("1 unique parsed, 1 with expression issues"));
    assert!(text.contains("1 stale/unresolved slots"));
    assert!(text.contains("1 repeated installed slots"));
    assert!(text.contains("Syntax/IR compile only"));
    let output = run(&["--character-expressions", "chars/test/test.def"]);
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("Expression warning:"));
    let output = run(&["--eval-expr", "time = 12 && enemynear,life = 750"]);
    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("Result: 1"));
    assert!(!run(&["--eval-expr", "1/0"]).status.success());
    assert!(!run(&["--expression-audit", "--software"]).status.success());
    assert_eq!(
        fs::read_to_string(f.0.join("chars/test/script.cns")).unwrap(),
        "[Statedef 0]\n[State 0, a]\ntype=Null\ntrigger1=time=12\ntrigger2=1/0\n[State 0, bad]\ntype=Null\ntrigger1=?"
    );
}
#[test]
fn group_evaluation_has_shared_instruction_budget() {
    let f = Fixture::new();
    f.write("chars/test/test.def", "[Files]\nst=script.cns");
    f.write(
        "chars/test/script.cns",
        &format!(
            "[Statedef 0]\n[State 0, Many]\ntype=Null\n{}",
            "trigger1 = 1+1\n".repeat(12000)
        ),
    );
    let p = f.load();
    let c = CompiledTriggers::compile(&p, &|| false).unwrap();
    assert_eq!(c.stats.distinct_programs, 1);
    assert!(
        c.evaluate(
            &c.controllers[0],
            &mut Evaluator::new(1),
            &mut DemoContext::default(),
            0
        )
        .is_err()
    );
}
#[test]
#[ignore = "requires local authorized character files"]
fn local_character_trigger_compile() {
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
    assert!(!paths.is_empty());
    let (mut total, mut good) = (0, 0);
    for path in paths {
        let p = CharacterScripts::load(&root, &path, &|| false).unwrap();
        if p.stats.controllers == 0 {
            continue;
        }
        let start = std::time::Instant::now();
        let c = CompiledTriggers::compile(&p, &|| false).unwrap();
        eprintln!(
            "{}: {}; {:.1} ms",
            path.file_name().unwrap().to_string_lossy(),
            c.stats,
            start.elapsed().as_secs_f64() * 1000.
        );
        for d in c.diagnostics.iter().take(12) {
            eprintln!("  {d}");
        }
        assert_eq!(c.stats.controllers, p.stats.controllers);
        assert_eq!(c.stats.budget_skips, 0);
        total += c.stats.rows;
        good += c.stats.compiled;
    }
    eprintln!("Total: {good}/{total} compiled");
    assert!(total > 0 && good * 100 >= total * 98);
}

#[test]
fn optional_recovery_defaults_use_localcoord_and_keep_authored_values() {
    let f = Fixture::new();
    f.write(
        "chars/test/test.def",
        "[Info]\nlocalcoord=640,480\n[Files]\ncns=script.cns\nst=script.cns",
    );
    f.write(
        "chars/test/script.cns",
        "[Movement]\nstand.friction.threshold=3\ndown.bounce.offset=7,8\n[Statedef 0]\n",
    );
    let c = CompiledTriggers::compile(&f.load(), &|| false).unwrap();
    for (key, expected) in [
        ("movement.stand.friction.threshold", 3.),
        ("movement.air.gethit.groundlevel", 20.),
        ("movement.down.bounce.offset.x", 7.),
        ("movement.down.bounce.offset.y", 8.),
        ("movement.down.bounce.groundlevel", 24.),
        ("movement.down.friction.threshold", 0.1),
        ("velocity.air.gethit.groundrecover.y", -7.),
        ("velocity.air.gethit.airrecover.add.y", -9.),
        ("velocity.air.gethit.airrecover.mul.x", 0.5),
    ] {
        assert!(
            (c.constants.get(key).unwrap().number().unwrap() - expected).abs() < 1e-9,
            "{key}"
        );
    }
    assert!(c.constants.get("movement.unknown.property").is_none());
}
