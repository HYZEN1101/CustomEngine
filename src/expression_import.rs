//! Compile controller trigger rows once per selected character. Deduplicate
//! exact text, preserve trigger order, and retain source diagnostics for
//! failed expressions. No controller parameters or gameplay are executed.
use crate::{
    expression::{self, Context, EntityId, EvalError, Evaluator, Program, Value},
    script::{CharacterScripts, Role, SectionKind, SectionRef},
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fmt,
    path::PathBuf,
};

const MAX_NODES: usize = 320_000;
const MAX_IR_BYTES: usize = 24 * 1024 * 1024;
const MAX_UNIQUE: usize = 40_000;
const MAX_DIAGNOSTICS: usize = 64;
const MAX_CONSTANTS: usize = 4096;

#[derive(Clone, Debug)]
pub struct Diagnostic {
    pub path: PathBuf,
    pub line: u32,
    pub message: String,
    pub excerpt: String,
}
impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}:{}: {} | {}",
            self.path.display(),
            self.line,
            self.message,
            self.excerpt
        )
    }
}
#[derive(Clone, Debug, Default)]
pub struct CompileStats {
    pub rows: usize,
    pub compiled: usize,
    pub syntax_errors: usize,
    pub budget_skips: usize,
    pub invalid_keys: usize,
    pub distinct_programs: usize,
    pub reused: usize,
    pub nodes: usize,
    pub ir_bytes: usize,
    pub controllers: usize,
    pub ready: usize,
    pub no_groups: usize,
    pub constants: usize,
    pub constants_skipped: usize,
}
impl fmt::Display for CompileStats {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}/{} trigger rows compiled, {} syntax errors, {} budget skips, {} invalid keys, {} unique programs, {} reused rows, {} nodes, {:.2} MiB IR est., {}/{} controllers with compiled groups ({} without numbered groups), {} numeric constants ({} over budget)",
            self.compiled,
            self.rows,
            self.syntax_errors,
            self.budget_skips,
            self.invalid_keys,
            self.distinct_programs,
            self.reused,
            self.nodes,
            self.ir_bytes as f64 / 1048576.,
            self.ready,
            self.controllers,
            self.no_groups,
            self.constants,
            self.constants_skipped
        )
    }
}
#[derive(Debug)]
pub struct TriggerGroup {
    pub number: u32,
    pub expressions: Vec<Option<u32>>,
}
#[derive(Debug)]
pub struct ControllerTriggers {
    pub at: SectionRef,
    pub all: Vec<Option<u32>>,
    pub groups: Vec<TriggerGroup>,
    pub incomplete: bool,
}
impl ControllerTriggers {
    pub fn ready(&self) -> bool {
        !self.incomplete && !self.groups.is_empty()
    }
}
#[derive(Debug, Default)]
pub struct CompiledTriggers {
    programs: Vec<Program>,
    pub controllers: Vec<ControllerTriggers>,
    pub constants: ConstantBank,
    pub diagnostics: Vec<Diagnostic>,
    pub stats: CompileStats,
}
#[derive(Clone, Debug)]
enum Cached {
    Good(u32),
    Invalid(String),
    Budget,
}
impl CompiledTriggers {
    pub fn compile(package: &CharacterScripts, cancel: &impl Fn() -> bool) -> Result<Self, String> {
        Self::compile_subset(package, None, cancel)
    }

    pub(crate) fn compile_subset(
        package: &CharacterScripts,
        selected: Option<&BTreeSet<(usize, usize)>>,
        cancel: &impl Fn() -> bool,
    ) -> Result<Self, String> {
        let mut out = Self {
            constants: ConstantBank::from_scripts(package),
            ..Self::default()
        };
        out.stats.constants = out.constants.len();
        out.stats.constants_skipped = out.constants.skipped;
        let mut cache: HashMap<&str, Cached> = HashMap::new();
        for (file, src) in package.files.iter().enumerate() {
            for (section, sec) in src.sections.iter().enumerate() {
                if section % 64 == 0 && cancel() {
                    return Err("Cancelled".into());
                }
                if sec.kind != SectionKind::Controller
                    || selected.is_some_and(|set| !set.contains(&(file, section)))
                {
                    continue;
                }
                let mut all = Vec::new();
                let mut groups = BTreeMap::<u32, Vec<Option<u32>>>::new();
                let mut incomplete = false;
                for row in src.rows(sec) {
                    let Some(key) = src.key(row) else {
                        continue;
                    };
                    if !key
                        .get(..7)
                        .is_some_and(|k| k.eq_ignore_ascii_case("trigger"))
                    {
                        continue;
                    }
                    let text = src.value(row);
                    let location = || Diagnostic {
                        path: src.path.clone(),
                        line: row.line,
                        message: String::new(),
                        excerpt: text.chars().take(180).collect(),
                    };
                    let suffix = &key[7..];
                    let number = if suffix.eq_ignore_ascii_case("all") {
                        None
                    } else if let Ok(n) = suffix.parse::<u32>()
                        && n > 0
                    {
                        Some(n)
                    } else {
                        incomplete = true;
                        out.stats.invalid_keys += 1;
                        if out.diagnostics.len() < MAX_DIAGNOSTICS {
                            let mut d = location();
                            d.message = format!("Invalid trigger key: {key}");
                            out.diagnostics.push(d);
                        }
                        continue;
                    };
                    out.stats.rows += 1;
                    if out.stats.rows % 128 == 0 && cancel() {
                        return Err("Cancelled".into());
                    }
                    let (result, reused) = if let Some(c) = cache.get(text) {
                        (c.clone(), true)
                    } else if cache.len() >= MAX_UNIQUE {
                        (Cached::Budget, false)
                    } else {
                        let c =
                            if out.stats.nodes >= MAX_NODES || out.stats.ir_bytes >= MAX_IR_BYTES {
                                Cached::Budget
                            } else {
                                match expression::compile(text) {
                                    Ok(program) => {
                                        if out.stats.nodes + program.node_count() > MAX_NODES
                                            || out.stats.ir_bytes + program.estimated_bytes()
                                                > MAX_IR_BYTES
                                        {
                                            Cached::Budget
                                        } else {
                                            out.stats.nodes += program.node_count();
                                            out.stats.ir_bytes += program.estimated_bytes();
                                            let id = out.programs.len() as u32;
                                            out.programs.push(program);
                                            Cached::Good(id)
                                        }
                                    }
                                    Err(e) => Cached::Invalid(e.to_string()),
                                }
                            };
                        cache.insert(text, c.clone());
                        (c, false)
                    };
                    let compiled = match result {
                        Cached::Good(id) => {
                            out.stats.compiled += 1;
                            out.stats.reused += usize::from(reused);
                            Some(id)
                        }
                        Cached::Invalid(message) => {
                            incomplete = true;
                            out.stats.syntax_errors += 1;
                            if out.diagnostics.len() < MAX_DIAGNOSTICS {
                                let mut d = location();
                                d.message = message;
                                out.diagnostics.push(d);
                            }
                            None
                        }
                        Cached::Budget => {
                            incomplete = true;
                            out.stats.budget_skips += 1;
                            if out.diagnostics.len() < MAX_DIAGNOSTICS {
                                let mut d = location();
                                d.message = "Expression compilation budget exceeded".into();
                                out.diagnostics.push(d);
                            }
                            None
                        }
                    };
                    if let Some(n) = number {
                        groups.entry(n).or_default().push(compiled);
                    } else {
                        all.push(compiled);
                    }
                }
                let c = ControllerTriggers {
                    at: SectionRef { file, section },
                    all,
                    groups: groups
                        .into_iter()
                        .map(|(number, expressions)| TriggerGroup {
                            number,
                            expressions,
                        })
                        .collect(),
                    incomplete,
                };
                out.stats.controllers += 1;
                out.stats.ready += usize::from(c.ready());
                out.stats.no_groups += usize::from(c.groups.is_empty());
                out.controllers.push(c);
            }
        }
        out.stats.distinct_programs = out.programs.len();
        if cancel() {
            return Err("Cancelled".into());
        }
        Ok(out)
    }
    pub fn program(&self, id: u32) -> Option<&Program> {
        self.programs.get(id as usize)
    }
    /// Occurrence counts within unique compiled programs (not raw trigger
    /// occurrences). Used to prioritize future runtime-query adapters.
    pub fn context_requirements(&self) -> BTreeMap<(bool, String), usize> {
        let mut result = BTreeMap::new();
        for p in &self.programs {
            for (name, selector) in p.context_requirements() {
                *result.entry((selector, name.to_owned())).or_insert(0) += 1;
            }
        }
        result
    }
    pub fn controller(&self, at: SectionRef) -> Option<&ControllerTriggers> {
        self.controllers
            .binary_search_by_key(&(at.file, at.section), |c| (c.at.file, c.at.section))
            .ok()
            .map(|i| &self.controllers[i])
    }
    /// triggerall rows AND, every numbered group AND, numbered groups OR
    /// in numeric order. A missing/failed expression blocks the controller,
    /// rather than accidentally enabling actions. No controller is executed.
    pub fn evaluate(
        &self,
        c: &ControllerTriggers,
        eval: &mut Evaluator,
        ctx: &mut impl Context,
        entity: EntityId,
    ) -> Result<bool, EvalError> {
        if c.incomplete {
            return Err(EvalError::new(
                "Controller contains uncompiled trigger rows",
            ));
        }
        if c.groups.is_empty() {
            return Ok(false);
        }
        eval.begin_controller();
        let mut check = |ids: &[Option<u32>]| -> Result<bool, EvalError> {
            for id in ids {
                let p = id
                    .and_then(|i| self.program(i))
                    .ok_or_else(|| EvalError::new("Unavailable compiled trigger"))?;
                if !eval.eval_next(p, ctx, entity)?.truth()? {
                    return Ok(false);
                }
            }
            Ok(true)
        };
        if !check(&c.all)? {
            return Ok(false);
        }
        for group in &c.groups {
            if check(&group.expressions)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// Numeric metadata only. The original source remains authoritative; this
/// bank keeps authored numbers, documented movement aliases, and the legacy
/// defaults for optional movement/recovery constants. Only defaults are
/// scaled to character local coordinates; authored values remain untouched.
#[derive(Debug, Default)]
pub struct ConstantBank {
    values: BTreeMap<String, Value>,
    skipped: usize,
}
impl ConstantBank {
    pub fn len(&self) -> usize {
        self.values.len()
    }
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
    pub fn get(&self, name: &str) -> Option<Value> {
        self.values.get(&name.to_ascii_lowercase()).cloned()
    }
    fn insert(&mut self, name: String, value: Value) {
        if name.len() > 256
            || (self.values.len() >= MAX_CONSTANTS && !self.values.contains_key(&name))
        {
            self.skipped += 1;
        } else {
            self.values.insert(name, value);
        }
    }
    pub fn from_scripts(package: &CharacterScripts) -> Self {
        let mut bank = Self::default();
        for src in &package.files {
            if !src.roles.contains(&Role::Constants) {
                continue;
            }
            for s in &src.sections {
                if s.kind != SectionKind::Constants {
                    continue;
                }
                let header = src.header(s).to_ascii_lowercase();
                if !matches!(header.as_str(), "data" | "size" | "velocity" | "movement") {
                    continue;
                }
                for row in src.rows(s) {
                    let Some(key) = src.key(row) else {
                        continue;
                    };
                    let name = format!("{header}.{}", key.to_ascii_lowercase());
                    let raw = src.value(row);
                    let parse = |s: &str| -> Option<Value> {
                        let s = s.trim();
                        s.parse::<i32>().ok().map(Value::Int).or_else(|| {
                            s.parse::<f64>()
                                .ok()
                                .filter(|v| v.is_finite())
                                .map(Value::Float)
                        })
                    };
                    let parts = raw.split(',').collect::<Vec<_>>();
                    if parts.len() == 1 {
                        if let Some(v) = parse(raw) {
                            bank.insert(name, v);
                        }
                    } else if parts.len() <= 3 {
                        for (axis, part) in ["x", "y", "z"].into_iter().zip(parts) {
                            if let Some(v) = parse(part) {
                                bank.insert(format!("{name}.{axis}"), v);
                            }
                        }
                    }
                }
            }
        }
        // CNS velocity entries may be scalars even when Const uses an axis
        // suffix. Jump Y is the neutral jump's vertical component. Do not
        // grant arbitrary aliases to unrelated or unknown constants.
        for key in [
            "walk.fwd",
            "walk.back",
            "run.fwd",
            "run.back",
            "jump.neu",
            "jump.fwd",
            "jump.back",
            "runjump.fwd",
            "runjump.back",
            "airjump.neu",
            "airjump.fwd",
            "airjump.back",
        ] {
            let base = format!("velocity.{key}");
            let x = format!("{base}.x");
            if bank.get(&x).is_none() {
                if let Some(v) = bank.get(&base) {
                    bank.insert(x, v);
                }
            }
        }
        for family in ["jump", "airjump"] {
            let alias = format!("velocity.{family}.y");
            if bank.get(&alias).is_none() {
                if let Some(v) = bank.get(&format!("velocity.{family}.neu.y")) {
                    bank.insert(alias, v);
                }
            }
        }
        // The legacy loader inherits omitted running/air jump values from
        // the ordinary jump, rather than inventing a different trajectory.
        for (dst, src) in [
            ("runjump.fwd.x", "jump.fwd.x"),
            ("runjump.back.x", "jump.back.x"),
            ("runjump.fwd.y", "jump.y"),
            ("runjump.back.y", "jump.y"),
            ("airjump.neu.x", "jump.neu.x"),
            ("airjump.neu.y", "jump.y"),
            ("airjump.fwd.x", "jump.fwd.x"),
            ("airjump.back.x", "jump.back.x"),
            ("airjump.y", "jump.y"),
            ("runjump.y", "runjump.fwd.y"),
        ] {
            let key = format!("velocity.{dst}");
            if bank.get(&key).is_none() {
                if let Some(v) = bank.get(&format!("velocity.{src}")) {
                    bank.insert(key, v);
                }
            }
        }
        // The optional common-state constants exist even in older CNS files
        // that omit them. Resolve their defaults in the character's local
        // units, not the stage width or sprite size. Unknown names still fail.
        let unit = f64::from(package.local_width) / 320.;
        for (key, value) in [
            ("size.attack.dist", 160.),
            ("movement.stand.friction.threshold", 2.),
            ("movement.crouch.friction.threshold", 0.),
            ("movement.air.gethit.groundlevel", 10.),
            ("movement.air.gethit.groundrecover.ground.threshold", -20.),
            ("movement.air.gethit.groundrecover.groundlevel", 10.),
            ("movement.air.gethit.airrecover.threshold", -1.),
            ("movement.air.gethit.airrecover.yaccel", 0.35),
            ("movement.air.gethit.trip.groundlevel", 15.),
            ("movement.down.bounce.offset.x", 0.),
            ("movement.down.bounce.offset.y", 20.),
            ("movement.down.bounce.yaccel", 0.4),
            ("movement.down.bounce.groundlevel", 12.),
            ("movement.down.friction.threshold", 0.05),
            ("velocity.air.gethit.groundrecover.x", -0.15),
            ("velocity.air.gethit.groundrecover.y", -3.5),
            ("velocity.air.gethit.airrecover.add.x", 0.),
            ("velocity.air.gethit.airrecover.add.y", -4.5),
            ("velocity.air.gethit.airrecover.back", -1.),
            ("velocity.air.gethit.airrecover.fwd", 0.),
            ("velocity.air.gethit.airrecover.up", -2.),
            ("velocity.air.gethit.airrecover.down", 1.5),
        ] {
            if bank.get(key).is_none() {
                bank.insert(key.into(), Value::Float(value * unit));
            }
        }
        // Multipliers are dimensionless.
        for (key, value) in [
            ("velocity.air.gethit.airrecover.mul.x", 0.5),
            ("velocity.air.gethit.airrecover.mul.y", 0.2),
        ] {
            if bank.get(key).is_none() {
                bank.insert(key.into(), Value::Float(value));
            }
        }
        bank
    }
}

/// Independent variable memory per logical entity. No shared mutable
/// character script data. Bounds are explicit and invalid reads fail.
#[derive(Clone, Debug)]
pub struct Variables {
    ints: [i32; 60],
    floats: [f64; 40],
    sys: [i32; 5],
    sys_floats: [f64; 5],
}
impl Default for Variables {
    fn default() -> Self {
        Self {
            ints: [0; 60],
            floats: [0.; 40],
            sys: [0; 5],
            sys_floats: [0.; 5],
        }
    }
}
impl Variables {
    pub fn read(&self, bank: &str, index: i32) -> Result<Value, EvalError> {
        let i =
            usize::try_from(index).map_err(|_| EvalError::new("Variable index out of bounds"))?;
        match bank {
            "var" => self.ints.get(i).copied().map(Value::Int),
            "fvar" => self.floats.get(i).copied().map(Value::Float),
            "sysvar" => self.sys.get(i).copied().map(Value::Int),
            "sysfvar" => self.sys_floats.get(i).copied().map(Value::Float),
            _ => None,
        }
        .ok_or_else(|| EvalError::new("Variable index or bank out of bounds"))
    }
    pub fn write(&mut self, bank: &str, index: i32, value: Value) -> Result<Value, EvalError> {
        let i =
            usize::try_from(index).map_err(|_| EvalError::new("Variable index out of bounds"))?;
        match bank {
            "var" | "sysvar" => {
                let v = value.integer()?;
                let slot = if bank == "var" {
                    self.ints.get_mut(i)
                } else {
                    self.sys.get_mut(i)
                };
                *slot.ok_or_else(|| EvalError::new("Variable index out of bounds"))? = v;
                Ok(Value::Int(v))
            }
            "fvar" | "sysfvar" => {
                let v = value.number()?;
                let slot = if bank == "fvar" {
                    self.floats.get_mut(i)
                } else {
                    self.sys_floats.get_mut(i)
                };
                *slot.ok_or_else(|| EvalError::new("Variable index out of bounds"))? = v;
                Ok(Value::Float(v))
            }
            _ => Err(EvalError::new("Unknown variable bank")),
        }
    }
}

/// Explicit two-entity console demonstration. These values are synthetic,
/// never taken from a selected fighter's real battle state.
#[derive(Debug, Default)]
pub struct DemoContext {
    vars: [Variables; 2],
}
impl Context for DemoContext {
    fn query(&mut self, entity: EntityId, name: &str, args: &[Value]) -> Result<Value, EvalError> {
        let vars = self
            .vars
            .get(entity as usize)
            .ok_or_else(|| EvalError::new("Demo entity missing"))?;
        if matches!(name, "var" | "fvar" | "sysvar" | "sysfvar") && args.len() == 1 {
            return vars.read(name, args[0].integer()?);
        }
        if name == "const" && args == [Value::text("data.life")] {
            return Ok(Value::Int(1000));
        }
        if name == "command" && args.len() == 1 {
            return Ok(Value::Int(i32::from(args[0] == Value::text("demo"))));
        }
        if name == "animelemvalid" && args.len() == 1 {
            return Ok(Value::Int(i32::from(args[0].integer()? == 1)));
        }
        if name == "animelemtime" && args.len() == 1 && args[0].integer()? == 1 {
            return Ok(Value::Int(0));
        }
        if !args.is_empty() {
            return Err(EvalError::new(format!(
                "Demo has no query: {name}({} args)",
                args.len()
            )));
        }
        Ok(match name {
            "time" => Value::Int(12),
            "gametime" => Value::Int(120),
            "stateno" => Value::Int(0),
            "anim" => Value::Int(0),
            "life" => Value::Int(if entity == 0 { 1000 } else { 750 }),
            "lifemax" => Value::Int(1000),
            "ctrl" | "alive" => Value::Int(1),
            "power" => Value::Int(0),
            "statetype" => Value::text("s"),
            "movetype" => Value::text("i"),
            "id" => Value::Int(entity as i32),
            "facing" => Value::Int(if entity == 0 { 1 } else { -1 }),
            "pos x" => Value::Float(if entity == 0 { -40. } else { 40. }),
            "pos y" | "vel x" | "vel y" => Value::Float(0.),
            _ => return Err(EvalError::new(format!("Unavailable demo query: {name}"))),
        })
    }
    fn redirect(
        &mut self,
        entity: EntityId,
        selector: &str,
        index: Option<i32>,
    ) -> Result<EntityId, EvalError> {
        match (selector, index) {
            ("enemy" | "enemynear" | "p2", None | Some(0)) if entity < 2 => Ok(1 - entity),
            ("root", None) if entity < 2 => Ok(entity),
            ("playerid", Some(i @ 0..=1)) => Ok(i as u32),
            _ => Err(EvalError::new(format!(
                "Unavailable demo redirection: {selector}"
            ))),
        }
    }
    fn set_var(
        &mut self,
        entity: EntityId,
        name: &str,
        index: i32,
        value: Value,
    ) -> Result<Value, EvalError> {
        self.vars
            .get_mut(entity as usize)
            .ok_or_else(|| EvalError::new("Demo entity missing"))?
            .write(name, index, value)
    }
}
