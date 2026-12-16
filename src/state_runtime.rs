//! Bounded, opt-in two-root-character runtime. No combat or helper simulation.
use crate::{
    command::CommandState,
    expression::{Context, EvalError, Evaluator, Program, Value, compile},
    expression_import::{CompiledTriggers, Variables},
    scene::Animation,
    script::{CharacterScripts, SectionRef},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

const MAX_VISITS: usize = 2048;
const MAX_WORK: usize = 65_536;
const MAX_PARAMS: usize = 8 * 1024 * 1024;
const MAX_ACTION_FRAMES: usize = 100_000;
type Result<T> = std::result::Result<T, EvalError>;
type Param = u32;
fn err(s: impl Into<String>) -> EvalError {
    EvalError::new(s)
}
#[derive(Debug, Default)]
struct Params {
    programs: Vec<Program>,
    ids: BTreeMap<String, Option<Param>>,
    bytes: usize,
}
impl Params {
    fn add(&mut self, raw: &str) -> Result<Param> {
        let raw = raw.trim();
        if let Some(id) = self.ids.get(raw) {
            return id.ok_or_else(|| err("Invalid or over-budget parameter"));
        }
        let id = compile(raw).ok().and_then(|p| {
            let cost = p
                .estimated_bytes()
                .saturating_add(raw.len())
                .saturating_add(128);
            if self.bytes.saturating_add(cost) > MAX_PARAMS {
                return None;
            }
            self.bytes += cost;
            let id = self.programs.len() as u32;
            self.programs.push(p);
            Some(id)
        });
        if id.is_some() {
            self.ids.insert(raw.into(), id);
        }
        id.ok_or_else(|| {
            err(format!(
                "Invalid or over-budget parameter: {}",
                raw.chars().take(80).collect::<String>()
            ))
        })
    }
    fn eval(
        &self,
        id: Param,
        evaluator: &mut Evaluator,
        context: &mut impl Context,
        entity: u32,
    ) -> Result<Value> {
        evaluator.eval_next(&self.programs[id as usize], context, entity)
    }
}
#[derive(Debug)]
struct Entry {
    anim: Option<Param>,
    ctrl: Option<Param>,
    velocity: [Option<Param>; 2],
    types: [Option<char>; 3],
}
#[derive(Debug)]
enum Op {
    State(Param, Option<Param>, Option<Param>),
    Anim(Param, Option<Param>),
    Ctrl(Param),
    Var(&'static str, Param, Param, bool),
    Vector(bool, bool, [Option<Param>; 2]),
    Types([Option<char>; 3]),
    Null,
    Unsupported,
}
#[derive(Debug)]
struct Controller {
    at: SectionRef,
    line: u32,
    op: Op,
    persistent: u32,
}
#[derive(Debug)]
struct State {
    entry: std::result::Result<Entry, String>,
    controllers: Vec<usize>,
}
// Split only at a top-level comma: function calls, ranges and quoted strings
// can contain commas. The caller rejects ambiguous or extra components.
fn pair(raw: &str) -> Option<(&str, &str)> {
    let (mut depth, mut quote, mut escape) = (0i32, false, false);
    for (i, c) in raw.char_indices() {
        if quote {
            if escape {
                escape = false;
            } else if c == '\\' {
                escape = true;
            } else if c == '"' {
                quote = false;
            }
        } else {
            match c {
                '"' => quote = true,
                '(' | '[' => depth += 1,
                ')' | ']' => depth -= 1,
                ',' if depth == 0 => return Some((&raw[..i], &raw[i + 1..])),
                _ => {}
            }
        }
    }
    None
}
fn kind(raw: Option<&str>, accepted: &str) -> Result<Option<char>> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let raw = raw.trim().to_ascii_lowercase();
    if raw == "u" {
        return Ok(None);
    }
    let mut cs = raw.chars();
    let c = cs
        .next()
        .filter(|c| accepted.contains(*c))
        .ok_or_else(|| err("Unsupported state type"))?;
    if cs.next().is_some() {
        return Err(err("Invalid state type"));
    }
    Ok(Some(c))
}
#[derive(Debug)]
struct Action {
    timeline: Animation,
    starts: Vec<u64>,
}
#[derive(Debug)]
pub struct RuntimeProgram {
    pub triggers: Arc<CompiledTriggers>,
    params: Params,
    states: BTreeMap<i32, State>,
    controllers: Vec<Controller>,
    actions: BTreeMap<i32, Action>,
    pub supported: usize,
    pub unsupported: usize,
    pub invalid: usize,
    pub excluded_duplicates: usize,
    pub action_frames: usize,
    priority: Vec<i32>,
    sources: Vec<std::path::PathBuf>,
}
impl RuntimeProgram {
    pub fn build(
        scripts: &CharacterScripts,
        triggers: Arc<CompiledTriggers>,
        actions: BTreeMap<i32, Animation>,
        cancel: &impl Fn() -> bool,
    ) -> std::result::Result<Self, String> {
        let mut p = Self {
            triggers,
            params: Params::default(),
            states: BTreeMap::new(),
            controllers: vec![],
            actions: BTreeMap::new(),
            supported: 0,
            unsupported: 0,
            invalid: 0,
            excluded_duplicates: 0,
            action_frames: 0,
            priority: vec![],
            sources: scripts.files.iter().map(|f| f.path.clone()).collect(),
        };
        for (id, timeline) in actions {
            if cancel() {
                return Err("Cancelled".into());
            }
            if p.action_frames + timeline.frames.len() > MAX_ACTION_FRAMES {
                continue;
            }
            p.action_frames += timeline.frames.len();
            let mut t = 0u64;
            let starts = timeline
                .frames
                .iter()
                .map(|f| {
                    let start = t;
                    t += f.duration.max(0) as u64;
                    start
                })
                .collect();
            p.actions.insert(id, Action { timeline, starts });
        }
        for block in &scripts.states {
            if cancel() {
                return Err("Cancelled".into());
            }
            let n = block.number;
            if n >= 0 && p.states.contains_key(&n) {
                p.excluded_duplicates += 1;
                continue;
            }
            if n < -3 {
                continue;
            }
            let Some((file, section)) = scripts.section(block.definition) else {
                continue;
            };
            let get = |k| file.get(section, k);
            if let Some(a) = get("anim").and_then(|s| s.trim().parse::<i32>().ok()) {
                p.priority.push(a);
            }
            let entry = (|| -> Result<Entry> {
                let types = [
                    kind(get("type"), "sacl")?,
                    kind(get("movetype"), "iah")?,
                    kind(get("physics"), "scan")?,
                ];
                let velocity = if let Some(raw) = get("velset") {
                    let (x, y) = pair(raw).ok_or_else(|| err("Invalid statedef velset"))?;
                    [Some(p.params.add(x)?), Some(p.params.add(y)?)]
                } else {
                    [None, None]
                };
                Ok(Entry {
                    types,
                    velocity,
                    anim: get("anim").map(|x| p.params.add(x)).transpose()?,
                    ctrl: get("ctrl").map(|x| p.params.add(x)).transpose()?,
                })
            })()
            .map_err(|e| e.to_string());
            let mut ids = vec![];
            for &at in &block.controllers {
                if cancel() {
                    return Err("Cancelled".into());
                }
                let Some((f, s)) = scripts.section(at) else {
                    continue;
                };
                let get = |k| f.get(s, k);
                let ty = get("type").unwrap_or("").trim().to_ascii_lowercase();
                let persistent = get("persistent")
                    .map(|s| s.trim().parse::<u32>())
                    .transpose();
                let op = (|| -> Result<Op> {
                    let mut optional = |key| get(key).map(|x| p.params.add(x)).transpose();
                    Ok(match ty.as_str() {
                        "changestate" => Op::State(
                            optional("value")?.ok_or_else(|| err("Missing state value"))?,
                            optional("ctrl")?,
                            optional("anim")?,
                        ),
                        "changeanim" => Op::Anim(
                            optional("value")?.ok_or_else(|| err("Missing animation value"))?,
                            optional("elem")?,
                        ),
                        "ctrlset" => {
                            Op::Ctrl(optional("value")?.ok_or_else(|| err("Missing ctrl value"))?)
                        }
                        "varset" | "varadd" => {
                            let add = ty == "varadd";
                            let (bank, index) = if let Some(x) = optional("v")? {
                                ("var", x)
                            } else if let Some(x) = optional("fv")? {
                                ("fvar", x)
                            } else {
                                let mut found = None;
                                for row in f.rows(s) {
                                    if let Some(key) = f.key(row) {
                                        for bank in ["var", "fvar", "sysvar", "sysfvar"] {
                                            if let Some(index) = key
                                                .strip_prefix(bank)
                                                .and_then(|k| k.trim().strip_prefix('('))
                                                .and_then(|k| k.strip_suffix(')'))
                                            {
                                                found = Some((bank, index, f.value(row)));
                                                break;
                                            }
                                        }
                                    }
                                }
                                let (bank, index, value) =
                                    found.ok_or_else(|| err("Missing variable parameter"))?;
                                return Ok(Op::Var(
                                    bank,
                                    p.params.add(index)?,
                                    p.params.add(value)?,
                                    add,
                                ));
                            };
                            Op::Var(
                                bank,
                                index,
                                optional("value")?.ok_or_else(|| err("Missing variable value"))?,
                                add,
                            )
                        }
                        "velset" | "veladd" | "posset" | "posadd" => Op::Vector(
                            ty.starts_with("pos"),
                            ty.ends_with("add"),
                            [optional("x")?, optional("y")?],
                        ),
                        "statetypeset" => Op::Types([
                            kind(get("statetype"), "sacl")?,
                            kind(get("movetype"), "iah")?,
                            kind(get("physics"), "scan")?,
                        ]),
                        "null" => Op::Null,
                        _ => Op::Unsupported,
                    })
                })();
                let (op, persistent) = match (op, persistent) {
                    (Ok(Op::Unsupported), _) => {
                        p.unsupported += 1;
                        (Op::Unsupported, 1)
                    }
                    (Ok(op), Ok(value)) => {
                        p.supported += 1;
                        (op, value.unwrap_or(1))
                    }
                    _ => {
                        p.invalid += 1;
                        (Op::Unsupported, 1)
                    }
                };
                ids.push(p.controllers.len());
                p.controllers.push(Controller {
                    at,
                    line: s.line,
                    op,
                    persistent,
                });
            }
            p.states
                .entry(n)
                .or_insert_with(|| State {
                    entry,
                    controllers: vec![],
                })
                .controllers
                .extend(ids);
        }
        Ok(p)
    }
    pub fn action(&self, id: i32) -> Option<&Animation> {
        self.actions.get(&id).map(|a| &a.timeline)
    }
    pub fn action_ids(&self) -> impl Iterator<Item = i32> + '_ {
        let mut seen = BTreeSet::new();
        [
            0, 5, 6, 10, 11, 12, 20, 21, 40, 41, 42, 43, 44, 45, 46, 47, 48, 50, 51, 52, 100, 105,
            120, 130, 200, 210, 220, 230, 240, 250, 400, 410, 420, 430,
        ]
        .into_iter()
        .chain(self.priority.iter().copied())
        .chain(self.actions.keys().copied())
        .filter(move |id| seen.insert(*id))
    }
}
#[derive(Debug)]
pub struct Actor {
    pub state: i32,
    pub previous: i32,
    pub time: u64,
    pub anim: i32,
    pub anim_elapsed: u64,
    pub ctrl: bool,
    pub state_type: char,
    pub move_type: char,
    pub physics: char,
    pub position: [f64; 2],
    pub velocity: [f64; 2],
    pub facing: i8,
    pub vars: Variables,
    pub life: i32,
    pub power: i32,
    pub life_max: i32,
    pub power_max: i32,
    state_epoch: u64,
    anim_epoch: u64,
}
fn int(n: u64) -> Value {
    Value::Int(n.min(i32::MAX as u64) as i32)
}
fn bounded(v: f64) -> f64 {
    v.clamp(-100_000., 100_000.)
}
fn constant(p: &RuntimeProgram, key: &str, default: i32) -> i32 {
    p.triggers
        .constants
        .get(key)
        .and_then(|v| v.integer().ok())
        .unwrap_or(default)
}
impl Actor {
    fn new(p: &RuntimeProgram, position: [f64; 2], facing: i8, anim: i32) -> Self {
        let life_max = constant(p, "data.life", 1000).max(1);
        Self {
            state: 0,
            previous: 0,
            time: 0,
            anim,
            anim_elapsed: 0,
            ctrl: true,
            state_type: 's',
            move_type: 'i',
            physics: 's',
            position,
            velocity: [0.; 2],
            facing,
            vars: Variables::default(),
            life: life_max,
            power: 0,
            life_max,
            power_max: constant(p, "data.power", 3000).max(0),
            state_epoch: 1,
            anim_epoch: 1,
        }
    }
    fn types(&mut self, types: [Option<char>; 3]) {
        if let Some(t) = types[0] {
            self.state_type = t;
        }
        if let Some(t) = types[1] {
            self.move_type = t;
        }
        if let Some(t) = types[2] {
            self.physics = t;
        }
    }
    fn animation(&mut self, id: i32, elapsed: u64) {
        self.anim = id;
        self.anim_elapsed = elapsed;
        self.anim_epoch = self.anim_epoch.wrapping_add(1);
    }
}
struct LiveContext<'a> {
    actors: &'a mut [Actor; 2],
    programs: &'a [Arc<RuntimeProgram>; 2],
    commands: [Option<&'a CommandState>; 2],
    scales: [f64; 2],
    tick: u64,
}
impl Context for LiveContext<'_> {
    fn query(&mut self, entity: u32, name: &str, args: &[Value]) -> Result<Value> {
        let i = entity as usize;
        let a = self
            .actors
            .get(i)
            .ok_or_else(|| err("Entity unavailable"))?;
        let b = &self.actors[1 - i];
        let p = &self.programs[i];
        let action = p.actions.get(&a.anim);
        if args.len() == 1 {
            let arg = &args[0];
            return match name {
                "var" | "fvar" | "sysvar" | "sysfvar" => a.vars.read(name, arg.integer()?),
                "const" => {
                    if let Value::Text(k) = arg {
                        p.triggers
                            .constants
                            .get(k)
                            .ok_or_else(|| err(format!("Missing constant: {k}")))
                    } else {
                        Err(err("Expected constant name"))
                    }
                }
                "command" => {
                    if let Value::Text(k) = arg {
                        self.commands[i]
                            .map(|c| Value::Int(c.active(k) as i32))
                            .ok_or_else(|| err("Command buffer unavailable"))
                    } else {
                        Err(err("Expected command name"))
                    }
                }
                "animexist" | "selfanimexist" => {
                    Ok(Value::Int(p.actions.contains_key(&arg.integer()?) as i32))
                }
                "animelemtime" => {
                    let idx = arg
                        .integer()?
                        .checked_sub(1)
                        .and_then(|n| usize::try_from(n).ok())
                        .ok_or_else(|| err("Invalid animation element"))?;
                    let action = action.ok_or_else(|| err("Animation unavailable"))?;
                    let start = *action
                        .starts
                        .get(idx)
                        .ok_or_else(|| err("Element unavailable"))?;
                    let t = action.timeline.timeline_tick(a.anim_elapsed);
                    Ok(Value::Int(
                        (t as i128 - start as i128).clamp(i32::MIN as i128, i32::MAX as i128)
                            as i32,
                    ))
                }
                "playeridexist" => Ok(Value::Int(matches!(arg.integer()?, 1 | 2) as i32)),
                "numhelper" | "numprojid" | "numexplod" | "numtarget" => Ok(Value::Int(0)),
                _ => Err(err(format!("Unavailable live query: {name}"))),
            };
        }
        if !args.is_empty() {
            return Err(err(format!("Unavailable live query: {name}")));
        }
        let dx =
            (b.position[0] * self.scales[1 - i] / self.scales[i] - a.position[0]) * a.facing as f64;
        let dy = b.position[1] * self.scales[1 - i] / self.scales[i] - a.position[1];
        Ok(match name {
            "time" => int(a.time),
            "gametime" => int(self.tick),
            "stateno" => Value::Int(a.state),
            "prevstateno" => Value::Int(a.previous),
            "anim" => Value::Int(a.anim),
            "animtime" => Value::Int(
                action
                    .ok_or_else(|| err("Animation unavailable"))?
                    .timeline
                    .anim_time(a.anim_elapsed),
            ),
            "ctrl" => Value::Int(a.ctrl as i32),
            "alive" => Value::Int((a.life > 0) as i32),
            "statetype" => Value::text(a.state_type.to_string()),
            "movetype" => Value::text(a.move_type.to_string()),
            "life" => Value::Int(a.life),
            "lifemax" => Value::Int(a.life_max),
            "power" => Value::Int(a.power),
            "powermax" => Value::Int(a.power_max),
            "facing" => Value::Int(a.facing as i32),
            "id" => Value::Int(i as i32 + 1),
            "pos x" => Value::Float(a.position[0]),
            "pos y" => Value::Float(a.position[1]),
            "vel x" => Value::Float(a.velocity[0]),
            "vel y" => Value::Float(a.velocity[1]),
            "p2dist x" => Value::Float(dx),
            "p2dist y" => Value::Float(dy),
            "p2stateno" => Value::Int(b.state),
            "p2statetype" => Value::text(b.state_type.to_string()),
            "p2movetype" => Value::text(b.move_type.to_string()),
            "p2life" => Value::Int(b.life),
            "roundstate" => Value::Int(2),
            "roundno" | "numenemy" => Value::Int(1),
            "ailevel" | "ishelper" | "numhelper" | "numproj" | "numtarget" | "numexplod"
            | "movehit" | "movecontact" | "moveguarded" | "movereversed" | "hitpausetime"
            | "inguarddist" => Value::Int(0),
            _ => return Err(err(format!("Unavailable live query: {name}"))),
        })
    }
    fn redirect(&mut self, entity: u32, selector: &str, index: Option<i32>) -> Result<u32> {
        match (selector, index) {
            ("enemy" | "enemynear" | "p2", None | Some(0)) if entity < 2 => Ok(1 - entity),
            ("root", None) if entity < 2 => Ok(entity),
            ("playerid", Some(i @ 1..=2)) => Ok(i as u32 - 1),
            _ => Err(err(format!("Unavailable live redirection: {selector}"))),
        }
    }
    fn set_var(&mut self, entity: u32, name: &str, index: i32, value: Value) -> Result<Value> {
        self.actors
            .get_mut(entity as usize)
            .ok_or_else(|| err("Entity unavailable"))?
            .vars
            .write(name, index, value)
    }
}
fn animation_offset(p: &RuntimeProgram, id: i32, elem: i32) -> Result<u64> {
    let action = p
        .actions
        .get(&id)
        .ok_or_else(|| err(format!("Unknown AIR action {id}")))?;
    let idx = elem
        .checked_sub(1)
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| err("Invalid animation element"))?;
    action
        .starts
        .get(idx)
        .copied()
        .ok_or_else(|| err("Unknown animation element"))
}
fn enter(
    p: &RuntimeProgram,
    e: &mut Evaluator,
    c: &mut LiveContext<'_>,
    i: usize,
    id: i32,
    ctrl: Option<bool>,
    anim: Option<i32>,
) -> Result<()> {
    let entry = p
        .states
        .get(&id)
        .filter(|_| id >= 0)
        .ok_or_else(|| err(format!("Unknown state {id}")))?
        .entry
        .as_ref()
        .map_err(|e| err(e.clone()))?;
    let mut value = |id: Option<Param>| id.map(|id| p.params.eval(id, e, c, i as u32)).transpose();
    let anim = match anim {
        Some(n) => Some(n),
        None => value(entry.anim)?.map(|v| v.integer()).transpose()?,
    };
    let ctrl = match ctrl {
        Some(n) => Some(n),
        None => value(entry.ctrl)?.map(|v| v.truth()).transpose()?,
    };
    let velocity = [
        value(entry.velocity[0])?.map(|v| v.number()).transpose()?,
        value(entry.velocity[1])?.map(|v| v.number()).transpose()?,
    ];
    if let Some(id) = anim {
        animation_offset(p, id, 1)?;
    }
    let a = &mut c.actors[i];
    a.previous = a.state;
    a.state = id;
    a.time = 0;
    a.state_epoch = a.state_epoch.wrapping_add(1);
    a.types(entry.types);
    if let Some(v) = ctrl {
        a.ctrl = v;
    }
    if let Some(v) = anim {
        a.animation(v, 0);
    }
    for (n, v) in velocity.into_iter().enumerate() {
        if let Some(v) = v {
            a.velocity[n] = bounded(v);
        }
    }
    Ok(())
}
fn execute(
    p: &RuntimeProgram,
    op: &Op,
    e: &mut Evaluator,
    c: &mut LiveContext<'_>,
    i: usize,
) -> Result<bool> {
    let mut val = |id| p.params.eval(id, e, c, i as u32);
    match op {
        Op::State(id, ctrl, anim) => {
            let id = val(*id)?.integer()?;
            let ctrl = ctrl
                .map(&mut val)
                .transpose()?
                .map(|v| v.truth())
                .transpose()?;
            let anim = anim
                .map(&mut val)
                .transpose()?
                .map(|v| v.integer())
                .transpose()?;
            enter(p, e, c, i, id, ctrl, anim)?;
            return Ok(true);
        }
        Op::Anim(id, elem) => {
            let id = val(*id)?.integer()?;
            let elem = elem
                .map(&mut val)
                .transpose()?
                .map(|v| v.integer())
                .transpose()?
                .unwrap_or(1);
            let elapsed = animation_offset(p, id, elem)?;
            c.actors[i].animation(id, elapsed);
        }
        Op::Ctrl(id) => {
            let v = val(*id)?.truth()?;
            c.actors[i].ctrl = v;
        }
        Op::Var(bank, index, value, add) => {
            let index = val(*index)?.integer()?;
            let mut v = val(*value)?;
            if *add {
                let old = c.actors[i].vars.read(bank, index)?;
                v = if matches!(*bank, "var" | "sysvar") {
                    Value::Int(old.integer()?.wrapping_add(v.integer()?))
                } else {
                    Value::Float(old.number()? + v.number()?)
                };
            }
            c.actors[i].vars.write(bank, index, v)?;
        }
        Op::Vector(pos, add, ids) => {
            let values = [
                ids[0]
                    .map(&mut val)
                    .transpose()?
                    .map(|v| v.number())
                    .transpose()?,
                ids[1]
                    .map(&mut val)
                    .transpose()?
                    .map(|v| v.number())
                    .transpose()?,
            ];
            let a = &mut c.actors[i];
            let facing = a.facing as f64;
            let dest = if *pos {
                &mut a.position
            } else {
                &mut a.velocity
            };
            for (n, v) in values.into_iter().enumerate() {
                if let Some(mut v) = v {
                    if *pos && *add && n == 0 {
                        v *= facing;
                    }
                    dest[n] = bounded(if *add { dest[n] + v } else { v });
                }
            }
        }
        Op::Types(types) => c.actors[i].types(*types),
        Op::Null | Op::Unsupported => {}
    }
    Ok(false)
}
#[derive(Debug, Default)]
pub struct Stats {
    pub visited: u64,
    pub fired: u64,
    pub errors: u64,
    pub skipped: u64,
    pub budget_ticks: u64,
    pub transitions: u64,
}
#[derive(Clone, Copy, Default)]
struct Persistence {
    epoch: u64,
    last: Option<u64>,
}
pub struct LiveMatch {
    pub actors: [Actor; 2],
    pub programs: [Arc<RuntimeProgram>; 2],
    pub tick: u64,
    pub stats: [Stats; 2],
    pub diagnostics: Vec<String>,
    logged: BTreeSet<(usize, usize)>,
    scales: [f64; 2],
    eval: [Evaluator; 2],
    persistence: [Vec<Persistence>; 2],
}
impl LiveMatch {
    pub fn new(
        programs: [Arc<RuntimeProgram>; 2],
        positions: [(f32, f32); 2],
        facings: [i8; 2],
        scales: [f64; 2],
        idle: [i32; 2],
    ) -> Self {
        let actors = std::array::from_fn(|i| {
            Actor::new(
                &programs[i],
                [
                    positions[i].0 as f64 / scales[i],
                    positions[i].1 as f64 / scales[i],
                ],
                facings[i],
                idle[i],
            )
        });
        let persistence =
            std::array::from_fn(|i| vec![Persistence::default(); programs[i].controllers.len()]);
        let mut m = Self {
            actors,
            programs,
            tick: 0,
            stats: std::array::from_fn(|_| Stats::default()),
            diagnostics: vec![],
            logged: BTreeSet::new(),
            scales,
            eval: [Evaluator::new(0xCE01), Evaluator::new(0xCE02)],
            persistence,
        };
        for i in 0..2 {
            let mut ctx = LiveContext {
                actors: &mut m.actors,
                programs: &m.programs,
                commands: [None, None],
                scales,
                tick: 0,
            };
            m.eval[i].begin_controller();
            if let Err(e) = enter(&m.programs[i], &mut m.eval[i], &mut ctx, i, 0, None, None) {
                m.diagnostics
                    .push(format!("P{} initial StateDef 0: {e}", i + 1));
            }
        }
        m
    }
    pub fn stage_position(&self, i: usize) -> (f32, f32) {
        let p = self.actors[i].position;
        (
            (p[0] * self.scales[i]) as f32,
            (p[1] * self.scales[i]) as f32,
        )
    }
    pub fn sync_x(&mut self, i: usize, x: f32) {
        self.actors[i].position[0] = x as f64 / self.scales[i];
    }
    pub fn advance(&mut self, commands: [Option<&CommandState>; 2]) {
        for i in 0..2 {
            let p = Arc::clone(&self.programs[i]);
            let mut ctx = LiveContext {
                actors: &mut self.actors,
                programs: &self.programs,
                commands,
                scales: self.scales,
                tick: self.tick,
            };
            let e = &mut self.eval[i];
            e.begin_tick(MAX_WORK);
            let anim_epoch = ctx.actors[i].anim_epoch;
            let mut visits = 0;
            let mut exhausted = false;
            let mut negative_changed = false;
            let mut positive_epoch = ctx.actors[i].state_epoch;
            for pass in 0..4 {
                if exhausted {
                    break;
                }
                if pass < 3 && negative_changed {
                    continue;
                }
                let n = if pass < 3 {
                    pass - 3
                } else {
                    positive_epoch = ctx.actors[i].state_epoch;
                    ctx.actors[i].state
                };
                let Some(state) = p.states.get(&n) else {
                    continue;
                };
                for &id in &state.controllers {
                    if visits >= MAX_VISITS || e.tick_exhausted() {
                        exhausted = true;
                        break;
                    }
                    visits += 1;
                    let stats = &mut self.stats[i];
                    stats.visited = stats.visited.saturating_add(1);
                    let plan = &p.controllers[id];
                    if matches!(plan.op, Op::Unsupported) {
                        stats.skipped = stats.skipped.saturating_add(1);
                        continue;
                    }
                    let epoch = if n < 0 { 1 } else { ctx.actors[i].state_epoch };
                    let pers = &mut self.persistence[i][id];
                    if pers.epoch != epoch {
                        *pers = Persistence { epoch, last: None };
                    }
                    if let Some(last) = pers.last {
                        if plan.persistent == 0
                            || self.tick.saturating_sub(last) < u64::from(plan.persistent)
                        {
                            continue;
                        }
                    }
                    let result = (|| -> Result<Option<bool>> {
                        let compiled = p
                            .triggers
                            .controller(plan.at)
                            .ok_or_else(|| err("Missing compiled controller"))?;
                        if !p.triggers.evaluate(compiled, e, &mut ctx, i as u32)? {
                            return Ok(None);
                        }
                        e.begin_controller();
                        execute(&p, &plan.op, e, &mut ctx, i).map(Some)
                    })();
                    match result {
                        Ok(Some(changed)) => {
                            pers.last = Some(self.tick);
                            stats.fired = stats.fired.saturating_add(1);
                            if changed {
                                stats.transitions = stats.transitions.saturating_add(1);
                                negative_changed = true;
                                break;
                            }
                        }
                        Ok(None) => {}
                        Err(error) => {
                            stats.errors = stats.errors.saturating_add(1);
                            if self.diagnostics.len() < 32 && self.logged.insert((i, id)) {
                                self.diagnostics.push(format!(
                                    "P{} state {n}, {}:{}: {error}",
                                    i + 1,
                                    p.sources[plan.at.file].display(),
                                    plan.line
                                ));
                            }
                        }
                    }
                }
            }
            if exhausted || e.tick_exhausted() {
                self.stats[i].budget_ticks = self.stats[i].budget_ticks.saturating_add(1);
            }
            e.end_tick();
            let a = &mut ctx.actors[i];
            if a.state_epoch == positive_epoch {
                a.time = a.time.saturating_add(1);
            }
            if a.anim_epoch == anim_epoch {
                a.anim_elapsed = a.anim_elapsed.saturating_add(1);
            }
            // Axis motion only; no player push, collision or landing state yet.
            a.position[0] = bounded(a.position[0] + a.velocity[0] * a.facing as f64);
            a.position[1] = bounded(a.position[1] + a.velocity[1]);
        }
        self.tick = self.tick.saturating_add(1);
    }
}
