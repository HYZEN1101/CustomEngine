//! Bounded, opt-in two-root-character runtime. No combat or helper simulation.
use crate::{
    battle::limit_outward_motion,
    collision::WorldBox,
    command::CommandState,
    expression::{Context, EvalError, Evaluator, Program, Value, compile},
    expression_import::{CompiledTriggers, Variables},
    round_runtime::{RoundClock, RoundPhase, RoundTiming},
    scene::Animation,
    script::{CharacterScripts, SectionRef},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

const MAX_VISITS: usize = 2048;
const MAX_TRANSITIONS: usize = 64;
const MAX_WORK: usize = 65_536;
const MAX_PARAMS: usize = 8 * 1024 * 1024;
const MAX_ACTION_FRAMES: usize = 100_000;
type Result<T> = std::result::Result<T, EvalError>;
type Param = u32;
// Split the two optional camera flags without splitting function arguments.
fn camera_pair(raw: &str) -> Result<[Option<&str>; 2]> {
    let mut depth = 0usize;
    let mut quoted = false;
    let mut split = None;
    for (i, ch) in raw.char_indices() {
        match ch {
            '"' => quoted = !quoted,
            '(' | '[' if !quoted => depth += 1,
            ')' | ']' if !quoted => depth = depth.saturating_sub(1),
            ',' if !quoted && depth == 0 => {
                if split.replace(i).is_some() {
                    return Err(err("Too many movecamera values"));
                }
            }
            _ => {}
        }
    }
    fn optional(v: &str) -> Option<&str> {
        if v.trim().is_empty() { None } else { Some(v) }
    }
    Ok(if let Some(i) = split {
        [optional(&raw[..i]), optional(&raw[i + 1..])]
    } else {
        [optional(raw), None]
    })
}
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
    facep2: Option<Param>,
    poweradd: Option<Param>,
    types: [Option<char>; 3],
}
#[derive(Debug)]
enum Op {
    State(Param, Option<Param>, Option<Param>),
    Anim(Param, Option<Param>),
    Ctrl(Param),
    Var(&'static str, Param, Param, bool),
    VarRange(&'static str, Option<Param>, Option<Param>, Param),
    Vector(bool, bool, [Option<Param>; 2]),
    Types([Option<char>; 3]),
    VelMul([Option<Param>; 2]),
    Gravity,
    Turn,
    PlayerPush(Param),
    ScreenBound(Option<Param>, [Option<Param>; 2]),
    Assert(u16),
    Null,
    Unsupported,
}
// Per-tick flags are retained through the next native action pass, then
// cleared before script execution. Only flags relevant to this runtime exist.
const NO_WALK: u16 = 1;
const NO_TURN: u16 = 2;
const NO_JUMP: u16 = 4;
const NO_CROUCH: u16 = 8;
const NO_STAND: u16 = 16;
const NO_BRAKE: u16 = 32;
const NO_AIRJUMP: u16 = 64;
const NO_KEYS: u16 = 128;
const INTRO: u16 = 256;
fn movement_flag(s: &str) -> u16 {
    match s.trim().to_ascii_lowercase().as_str() {
        "nowalk" => NO_WALK,
        "noautoturn" => NO_TURN,
        "nojump" => NO_JUMP,
        "nocrouch" => NO_CROUCH,
        "nostand" => NO_STAND,
        "nobrake" => NO_BRAKE,
        "noairjump" => NO_AIRJUMP,
        "nohardcodedkeys" => NO_KEYS,
        "intro" => INTRO,
        _ => 0,
    }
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
#[derive(Debug, Clone, Copy)]
struct PhysicsProfile {
    gravity: f64,
    airjumps: u32,
    airjump_height: f64,
    friction: [f64; 2],
    threshold: [f64; 2],
    // Local axis widths (back, front), ground then air.
    widths: [[f64; 2]; 2],
    sprite_scale: (f64, f64),
}
impl PhysicsProfile {
    fn load(t: &CompiledTriggers) -> Self {
        let get = |k: &str, default: f64, lo: f64, hi: f64| {
            t.constants
                .get(k)
                .and_then(|v| v.number().ok())
                .filter(|v| v.is_finite())
                .unwrap_or(default)
                .clamp(lo, hi)
        };
        Self {
            gravity: get("movement.yaccel", 0.44, -1000., 1000.),
            airjumps: get("movement.airjump.num", 0., 0., 255.) as u32,
            airjump_height: get("movement.airjump.height", 35., 0., 10000.),
            friction: [
                get("movement.stand.friction", 0.85, -16., 16.),
                get("movement.crouch.friction", 0.82, -16., 16.),
            ],
            threshold: [
                get("movement.stand.friction.threshold", 1., 0., 1000.),
                get("movement.crouch.friction.threshold", 0., 0., 1000.),
            ],
            widths: [
                [
                    get("size.ground.back", 15., 0., 8192.),
                    get("size.ground.front", 16., 0., 8192.),
                ],
                [
                    get("size.air.back", 12., 0., 8192.),
                    get("size.air.front", 12., 0., 8192.),
                ],
            ],
            sprite_scale: (
                get("size.xscale", 1., -16., 16.).abs().max(0.01),
                get("size.yscale", 1., -16., 16.).abs().max(0.01),
            ),
        }
    }
    fn width(self, actor: &Actor, direction: i8) -> f64 {
        self.widths[usize::from(actor.state_type == 'a' || actor.position[1] < 0.)]
            [usize::from(actor.facing == direction)]
    }
}

#[derive(Debug)]
pub struct RuntimeProgram {
    pub triggers: Arc<CompiledTriggers>,
    character_name: Option<Arc<str>>,
    author_name: Option<Arc<str>>,
    physics: PhysicsProfile,
    params: Params,
    states: BTreeMap<i32, State>,
    controllers: Vec<Controller>,
    actions: BTreeMap<i32, Action>,
    pub supported: usize,
    pub unsupported: usize,
    pub invalid: usize,
    pub excluded_duplicates: usize,
    pub action_frames: usize,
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
            physics: PhysicsProfile::load(&triggers),
            character_name: scripts.character_name.as_deref().map(Arc::from),
            author_name: scripts.author_name.as_deref().map(Arc::from),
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
            let entry = (|| -> Result<Entry> {
                let types = [
                    kind(Some(get("type").unwrap_or("s")), "sacl")?,
                    kind(Some(get("movetype").unwrap_or("i")), "iah")?,
                    kind(Some(get("physics").unwrap_or("n")), "scan")?,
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
                    facep2: get("facep2").map(|x| p.params.add(x)).transpose()?,
                    poweradd: get("poweradd").map(|x| p.params.add(x)).transpose()?,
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
                        "varrangeset" => {
                            let (bank, value) = if let Some(v) = optional("value")? {
                                ("var", v)
                            } else {
                                (
                                    "fvar",
                                    optional("fvalue")?
                                        .ok_or_else(|| err("Missing range value"))?,
                                )
                            };
                            Op::VarRange(bank, optional("first")?, optional("last")?, value)
                        }
                        "velset" | "veladd" | "posset" | "posadd" => Op::Vector(
                            ty.starts_with("pos"),
                            ty.ends_with("add"),
                            [optional("x")?, optional("y")?],
                        ),
                        "velmul" => Op::VelMul([optional("x")?, optional("y")?]),
                        "gravity" => Op::Gravity,
                        "turn" => Op::Turn,
                        "playerpush" => Op::PlayerPush(
                            optional("value")?.ok_or_else(|| err("Missing push value"))?,
                        ),
                        "screenbound" => {
                            let value = optional("value")?;
                            let pair = get("movecamera")
                                .map(camera_pair)
                                .transpose()?
                                .unwrap_or_default();
                            Op::ScreenBound(
                                value,
                                [
                                    pair[0].map(|x| p.params.add(x)).transpose()?,
                                    pair[1].map(|x| p.params.add(x)).transpose()?,
                                ],
                            )
                        }
                        "assertspecial" => {
                            let flags = ["flag", "flag2", "flag3"]
                                .into_iter()
                                .filter_map(get)
                                .fold(0, |acc, raw| acc | movement_flag(raw));
                            if flags == 0 {
                                Op::Unsupported
                            } else {
                                Op::Assert(flags)
                            }
                        }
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
    // Prioritize the actual animation parameters of authored states, not
    // just their conventional state numbers. Runtime still decides branches.
    fn action_references(&self, state_id: i32, out: &mut Vec<i32>, seen: &mut BTreeSet<i32>) {
        let Some(state) = self.states.get(&state_id) else {
            return;
        };
        let mut add = |param: Param| {
            for id in self.params.programs[param as usize].static_integer_choices() {
                if self.actions.contains_key(&id) && seen.insert(id) {
                    out.push(id);
                }
            }
        };
        if let Ok(entry) = &state.entry
            && let Some(param) = entry.anim
        {
            add(param);
        }
        for &id in &state.controllers {
            match self.controllers[id].op {
                Op::Anim(param, _) | Op::State(_, _, Some(param)) => add(param),
                _ => {}
            }
        }
    }
    pub fn action_ids(&self) -> impl Iterator<Item = i32> + '_ {
        const COMMON: &[i32] = &[
            0, 5, 6, 10, 11, 12, 20, 21, 40, 41, 42, 43, 44, 45, 46, 47, 48, 50, 51, 52, 53, 100,
            105, 120, 130, 200, 210, 220, 230, 240, 250, 400, 410, 420, 430, 440, 450, 600, 610,
            620, 630, 640, 650, 190, 191, 192, 193, 194, 195,
        ];
        let mut priority = Vec::new();
        let mut seen = BTreeSet::new();
        for &id in COMMON {
            if self.actions.contains_key(&id) && seen.insert(id) {
                priority.push(id);
            }
            self.action_references(id, &mut priority, &mut seen);
        }
        for &id in self.states.keys().filter(|id| (0..1000).contains(*id)) {
            if !COMMON.contains(&id) {
                self.action_references(id, &mut priority, &mut seen);
            }
        }
        for id in [-3, -2, -1] {
            self.action_references(id, &mut priority, &mut seen);
        }
        for &id in self.states.keys().filter(|id| **id >= 1000) {
            self.action_references(id, &mut priority, &mut seen);
        }
        priority.into_iter().chain(
            self.actions
                .keys()
                .copied()
                .filter(move |id| seen.insert(*id)),
        )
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
    pub palette: u16,
    pub push: bool,
    pub screen_bound: bool,
    pub move_camera: [bool; 2],
    idle_action: i32,
    idle_recovery_pending: bool,
    turned: bool,
    state_epoch: u64,
    display_elapsed: u64,
    pending_entry: bool,
    movement_flags: u16,
    airjumps: u32,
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
            palette: 1,
            push: true,
            screen_bound: true,
            move_camera: [true; 2],
            idle_action: anim,
            idle_recovery_pending: false,
            turned: false,
            state_epoch: 1,
            display_elapsed: 0,
            pending_entry: false,
            movement_flags: 0,
            airjumps: 0,
        }
    }
    fn face(&mut self, facing: i8) {
        // Vel X is facing-relative. Preserve world-space momentum upon a turn.
        if self.facing != facing {
            self.velocity[0] = -self.velocity[0];
            self.facing = facing;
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
    pub fn render_elapsed(&self) -> u64 {
        self.display_elapsed
    }
    fn animation(&mut self, id: i32, elapsed: u64) {
        // Any authored animation selection wins over compatibility recovery.
        self.idle_recovery_pending = false;
        self.anim = id;
        self.anim_elapsed = elapsed;
        self.display_elapsed = elapsed;
    }
}
struct LiveContext<'a> {
    actors: &'a mut [Actor; 2],
    programs: &'a [Arc<RuntimeProgram>; 2],
    commands: [Option<&'a CommandState>; 2],
    scales: [f64; 2],
    tick: u64,
    initializing: bool,
    round_state: i32,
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
                        Ok(Value::Int(
                            self.commands[i].is_some_and(|c| c.active(k)) as i32
                        ))
                    } else {
                        Err(err("Expected command name"))
                    }
                }
                "animexist" | "selfanimexist" => {
                    Ok(Value::Int(p.actions.contains_key(&arg.integer()?) as i32))
                }
                "animelemno" => Ok(Value::Int(
                    action
                        .ok_or_else(|| err("Animation unavailable"))?
                        .timeline
                        .frame_index_offset(a.anim_elapsed, arg.integer()?)
                        as i32
                        + 1,
                )),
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
                    let t = action.timeline.trigger_tick(a.anim_elapsed);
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
        let body_gap = || {
            let direction = if dx >= 0. { a.facing } else { -a.facing };
            let gap = (dx.abs()
                - p.physics.width(a, direction)
                - self.programs[1 - i].physics.width(b, -direction) * self.scales[1 - i]
                    / self.scales[i])
                .max(0.);
            if dx >= 0. { gap } else { -gap }
        };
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
            "p2dist y" | "p2bodydist y" => Value::Float(dy),
            "p2bodydist x" => Value::Float(body_gap()),
            "p2stateno" => Value::Int(b.state),
            "p2statetype" => Value::text(b.state_type.to_string()),
            "p2movetype" => Value::text(b.move_type.to_string()),
            "p2life" => Value::Int(b.life),
            "name" | "p1name" => Value::Name(p.character_name.clone()),
            "p2name" => Value::Name(self.programs[1 - i].character_name.clone()),
            "p3name" | "p4name" => Value::Name(None),
            "authorname" => Value::Name(p.author_name.clone()),
            "teammode" => Value::text("single"),
            "numpartner" => Value::Int(0),
            "roundstate" => Value::Int(if self.initializing {
                0
            } else {
                self.round_state
            }),
            "teamside" => Value::Int(i as i32 + 1),
            "roundsexisted" => Value::Int(0),
            "palno" => Value::Int(i32::from(a.palette)),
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
/// ChangeState makes the destination number/time visible immediately. The
/// destination StateDef is initialized at positive-state execution, after
/// the remaining special states. Controller overrides precede StateDef.
fn request_state(
    p: &RuntimeProgram,
    c: &mut LiveContext<'_>,
    i: usize,
    id: i32,
    ctrl: Option<i32>,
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
    if let Some(anim) = anim.filter(|x| *x != -1) {
        animation_offset(p, anim, 1)?;
    }
    let a = &mut c.actors[i];
    // A legacy root can deliberately omit StateDef anim and use ChangeAnim
    // guards depending on a helper. Only the first pass after entering 0
    // is eligible; never replace explicitly selected or retained animation.
    a.idle_recovery_pending = id == 0 && a.state != 0 && entry.anim.is_none() && anim.is_none();
    if let Some(v) = ctrl.filter(|v| *v != -1) {
        a.ctrl = v != 0;
    }
    if let Some(v) = anim.filter(|v| *v != -1) {
        a.animation(v, 0);
    }
    a.previous = a.state;
    a.state = id;
    a.time = 0;
    a.state_epoch = a.state_epoch.wrapping_add(1);
    a.pending_entry = true;
    Ok(())
}
fn initialize_state(
    p: &RuntimeProgram,
    e: &mut Evaluator,
    c: &mut LiveContext<'_>,
    i: usize,
) -> Result<()> {
    let id = c.actors[i].state;
    if !c.actors[i].pending_entry {
        return Ok(());
    }
    c.actors[i].pending_entry = false;
    let entry = p
        .states
        .get(&id)
        .ok_or_else(|| err(format!("Unknown state {id}")))?
        .entry
        .as_ref()
        .map_err(|e| err(e.clone()))?;
    c.actors[i].types(entry.types);
    if id == 40 {
        c.actors[i].airjumps = 0;
    }
    let val =
        |p: &RuntimeProgram, e: &mut Evaluator, c: &mut LiveContext<'_>, id: Option<Param>| {
            id.map(|id| p.params.eval(id, e, c, i as u32)).transpose()
        };
    e.begin_controller();
    if val(p, e, c, entry.facep2)?
        .map(|v| v.truth())
        .transpose()?
        .unwrap_or(false)
    {
        let delta =
            c.actors[1 - i].position[0] * c.scales[1 - i] - c.actors[i].position[0] * c.scales[i];
        if delta != 0. {
            c.actors[i].face(if delta > 0. { 1 } else { -1 });
        }
    }
    for axis in 0..2 {
        if let Some(v) = val(p, e, c, entry.velocity[axis])? {
            c.actors[i].velocity[axis] = bounded(v.number()?);
        }
    }
    if let Some(v) = val(p, e, c, entry.anim)? {
        let id = v.integer()?;
        if id != -1 {
            animation_offset(p, id, 1)?;
            c.actors[i].animation(id, 0);
        }
    }
    if let Some(v) = val(p, e, c, entry.ctrl)? {
        let v = v.integer()?;
        if v != -1 {
            c.actors[i].ctrl = v != 0;
        }
    }
    if let Some(v) = val(p, e, c, entry.poweradd)? {
        c.actors[i].power = c.actors[i]
            .power
            .saturating_add(v.integer()?)
            .clamp(0, c.actors[i].power_max);
    }
    Ok(())
}

/// Native input selects existing authored common states, never fabricated
/// motion or animation. A script may override that state in a special pass.
fn native_action(
    p: &RuntimeProgram,
    a: &Actor,
    command: Option<&CommandState>,
) -> Option<(i32, bool)> {
    let flags = a.movement_flags;
    if flags & NO_KEYS != 0 {
        return None;
    }
    let input = command.map(|c| c.input()).unwrap_or_default();
    let up = input.y < 0;
    let down = input.y > 0;
    let lateral = input.x != 0;
    if a.ctrl {
        if a.state_type == 's' && up && flags & NO_JUMP == 0 {
            if a.state != 40 {
                return Some((40, false));
            }
        } else if a.state_type == 'a'
            && command.is_some_and(|c| c.up_pressed())
            && flags & NO_AIRJUMP == 0
            && a.position[1] <= -p.physics.airjump_height
            && a.airjumps < p.physics.airjumps
        {
            if a.state != 45 || a.time > 0 {
                return Some((45, false));
            }
        } else if a.state_type == 's' && down && flags & NO_CROUCH == 0 {
            if a.state != 10 {
                return Some((10, a.state != 100));
            }
        } else if a.state_type == 'c' && !down && flags & NO_STAND == 0 {
            if a.state != 12 {
                return Some((12, false));
            }
        } else if a.state_type == 's' && lateral && flags & NO_WALK == 0 && a.state != 20 {
            return Some((20, false));
        }
    }
    if a.state == 20 && !lateral && flags & NO_BRAKE == 0 {
        return Some((0, false));
    }
    None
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
                .map(|v| v.integer())
                .transpose()?;
            let anim = anim
                .map(&mut val)
                .transpose()?
                .map(|v| v.integer())
                .transpose()?;
            request_state(p, c, i, id, ctrl, anim)?;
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
        Op::VarRange(bank, first, last, value) => {
            let first = first
                .map(&mut val)
                .transpose()?
                .map(|v| v.integer())
                .transpose()?
                .unwrap_or(0);
            let limit = if *bank == "var" { 59 } else { 39 };
            let last = last
                .map(&mut val)
                .transpose()?
                .map(|v| v.integer())
                .transpose()?
                .unwrap_or(limit);
            let value = val(*value)?;
            // Clamp the inclusive range, not individual writes: a huge or
            // disjoint authored range is bounded and cannot allocate.
            for index in first.max(0)..=last.min(limit) {
                c.actors[i].vars.write(bank, index, value.clone())?;
            }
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
        Op::VelMul(ids) => {
            let factors = [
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
            for (axis, factor) in factors.into_iter().enumerate() {
                if let Some(factor) = factor {
                    c.actors[i].velocity[axis] = bounded(c.actors[i].velocity[axis] * factor);
                }
            }
        }
        Op::Gravity => {
            c.actors[i].velocity[1] = bounded(c.actors[i].velocity[1] + p.physics.gravity)
        }
        Op::Turn => {
            let facing = -c.actors[i].facing;
            c.actors[i].face(facing);
            c.actors[i].turned = true;
        }
        Op::PlayerPush(id) => {
            let push = val(*id)?.truth()?;
            c.actors[i].push = push;
        }
        Op::ScreenBound(value, pair) => {
            let mut flag = |id: Option<Param>| -> Result<bool> {
                id.map(&mut val)
                    .transpose()?
                    .map(|v| v.truth())
                    .transpose()
                    .map(|v| v.unwrap_or(false))
            };
            let bound = flag(*value)?;
            let camera = [flag(pair[0])?, flag(pair[1])?];
            c.actors[i].screen_bound = bound;
            c.actors[i].move_camera = camera;
        }
        Op::Assert(flags) => c.actors[i].movement_flags |= *flags,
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
    pub landings: u64,
    pub push_ticks: u64,
    pub native_transitions: u64,
    pub state_loop_limits: u64,
    pub idle_recoveries: u64,
}
#[derive(Clone, Copy, Default)]
struct Persistence {
    epoch: u64,
    last: Option<u64>,
}
/// One actor's shared tick budget, including all destination states and
/// the landing pass. Limits stop the loop without restarting the budget.
struct StateScheduler<'a> {
    i: usize,
    tick: u64,
    visits: usize,
    transitions: usize,
    exhausted: bool,
    stats: &'a mut Stats,
    persistence: &'a mut [Persistence],
    diagnostics: &'a mut Vec<String>,
    logged: &'a mut BTreeSet<(usize, usize)>,
}
impl StateScheduler<'_> {
    fn warn(&mut self, key: usize, message: String) {
        self.stats.errors = self.stats.errors.saturating_add(1);
        if self.diagnostics.len() < 32 && self.logged.insert((self.i, key)) {
            self.diagnostics.push(format!("P{} {message}", self.i + 1));
        }
    }
    fn run_pass(
        &mut self,
        p: &RuntimeProgram,
        e: &mut Evaluator,
        c: &mut LiveContext<'_>,
        n: i32,
    ) -> bool {
        if self.exhausted {
            return false;
        }
        let Some(state) = p.states.get(&n) else {
            return false;
        };
        let mut blocked_idle_anim = false;
        for &id in &state.controllers {
            if self.visits >= MAX_VISITS || e.tick_exhausted() {
                self.exhausted = true;
                return false;
            }
            self.visits += 1;
            self.stats.visited = self.stats.visited.saturating_add(1);
            let plan = &p.controllers[id];
            if matches!(plan.op, Op::Unsupported) {
                self.stats.skipped = self.stats.skipped.saturating_add(1);
                continue;
            }
            let epoch = if n < 0 {
                1
            } else {
                c.actors[self.i].state_epoch
            };
            let pers = &mut self.persistence[id];
            if pers.epoch != epoch {
                *pers = Persistence { epoch, last: None };
            }
            if pers.last.is_some_and(|last| {
                plan.persistent == 0 || self.tick.saturating_sub(last) < u64::from(plan.persistent)
            }) {
                continue;
            }
            let result = (|| -> Result<Option<bool>> {
                let compiled = p
                    .triggers
                    .controller(plan.at)
                    .ok_or_else(|| err("Missing compiled controller"))?;
                if !p.triggers.evaluate(compiled, e, c, self.i as u32)? {
                    return Ok(None);
                }
                e.begin_controller();
                execute(p, &plan.op, e, c, self.i).map(Some)
            })();
            match result {
                Ok(Some(changed)) => {
                    pers.last = Some(self.tick);
                    self.stats.fired = self.stats.fired.saturating_add(1);
                    if changed {
                        self.stats.transitions = self.stats.transitions.saturating_add(1);
                        self.transitions += 1;
                        return true;
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    if n == 0
                        && matches!(plan.op, Op::Anim(..))
                        && error.0 == "Unavailable live redirection: helper"
                    {
                        blocked_idle_anim = true;
                    }
                    self.warn(
                        id,
                        format!(
                            "state {n}, {}:{}: {error}",
                            p.sources[plan.at.file].display(),
                            plan.line
                        ),
                    );
                }
            }
        }
        let actor = &mut c.actors[self.i];
        if n == 0
            && std::mem::take(&mut actor.idle_recovery_pending)
            && blocked_idle_anim
            && actor.anim != actor.idle_action
            && p.action(actor.idle_action).is_some()
        {
            // Workbench fallback only: a missing helper is still unavailable
            // and logged. Do not fabricate helper values or alter state logic.
            actor.animation(actor.idle_action, 0);
            self.stats.idle_recoveries = self.stats.idle_recoveries.saturating_add(1);
        }
        false
    }
    fn run_current(&mut self, p: &RuntimeProgram, e: &mut Evaluator, c: &mut LiveContext<'_>) {
        while !self.exhausted && !e.tick_exhausted() {
            if self.transitions >= MAX_TRANSITIONS {
                self.stats.state_loop_limits += 1;
                self.exhausted = true;
                self.warn(
                    usize::MAX - 2,
                    format!("state transition loop limit at {}", c.actors[self.i].state),
                );
                break;
            }
            let n = c.actors[self.i].state;
            if c.initializing && !matches!(n, 5900 | 5901) {
                break;
            }
            if let Err(error) = initialize_state(p, e, c, self.i) {
                self.warn(
                    usize::MAX - 3,
                    format!("StateDef {n} initialization: {error}"),
                );
                break;
            }
            if !self.run_pass(p, e, c, n) {
                break;
            }
        }
    }
}

pub struct LiveMatch {
    pub actors: [Actor; 2],
    pub programs: [Arc<RuntimeProgram>; 2],
    pub tick: u64,
    pub stats: [Stats; 2],
    pub diagnostics: Vec<String>,
    logged: BTreeSet<(usize, usize)>,
    scales: [f64; 2],
    bounds: (f64, f64),
    screen_limits: Option<((f64, f64), f64)>,
    eval: [Evaluator; 2],
    persistence: [Vec<Persistence>; 2],
    round: RoundClock,
    spawn: [[f64; 2]; 2],
    spawn_facing: [i8; 2],
}
impl LiveMatch {
    pub fn new(
        programs: [Arc<RuntimeProgram>; 2],
        positions: [(f32, f32); 2],
        facings: [i8; 2],
        scales: [f64; 2],
        idle: [i32; 2],
    ) -> Self {
        Self::new_with_palettes(programs, positions, facings, scales, idle, [1, 1])
    }

    /// Lab-only first-round bootstrap. Run the authored initialization chain
    /// at time zero, then stop before the intro; do not simulate an intro or
    /// invent its helpers. Both real roots carry their selected palette.
    pub fn new_with_palettes(
        programs: [Arc<RuntimeProgram>; 2],
        positions: [(f32, f32); 2],
        facings: [i8; 2],
        scales: [f64; 2],
        idle: [i32; 2],
        palettes: [u16; 2],
    ) -> Self {
        Self::new_internal(programs, positions, facings, scales, idle, palettes, None)
    }

    /// Start a real, multi-tick first-round diagnostic. The old immediate
    /// lab remains separate and uses the bounded metadata bootstrap.
    pub fn new_round(
        programs: [Arc<RuntimeProgram>; 2],
        positions: [(f32, f32); 2],
        facings: [i8; 2],
        scales: [f64; 2],
        idle: [i32; 2],
        palettes: [u16; 2],
        timing: RoundTiming,
    ) -> Self {
        Self::new_internal(
            programs,
            positions,
            facings,
            scales,
            idle,
            palettes,
            Some(timing),
        )
    }

    fn new_internal(
        programs: [Arc<RuntimeProgram>; 2],
        positions: [(f32, f32); 2],
        facings: [i8; 2],
        scales: [f64; 2],
        idle: [i32; 2],
        palettes: [u16; 2],
        timing: Option<RoundTiming>,
    ) -> Self {
        let scales = scales.map(|s| {
            if s.is_finite() {
                s.clamp(0.001, 128.)
            } else {
                1.
            }
        });
        let actors = std::array::from_fn(|i| {
            let mut actor = Actor::new(
                &programs[i],
                [
                    positions[i].0 as f64 / scales[i],
                    positions[i].1 as f64 / scales[i],
                ],
                facings[i],
                idle[i],
            );
            actor.palette = palettes[i].clamp(1, 12);
            actor
        });
        let persistence =
            std::array::from_fn(|i| vec![Persistence::default(); programs[i].controllers.len()]);
        let spawn = std::array::from_fn(|i| actors[i].position);
        let mut m = Self {
            actors,
            programs,
            tick: 0,
            stats: std::array::from_fn(|_| Stats::default()),
            diagnostics: vec![],
            logged: BTreeSet::new(),
            scales,
            bounds: (-100_000., 100_000.),
            screen_limits: None,
            eval: [Evaluator::new(0xCE01), Evaluator::new(0xCE02)],
            persistence,
            round: RoundClock::new(timing),
            spawn,
            spawn_facing: facings,
        };
        for i in 0..2 {
            let p = Arc::clone(&m.programs[i]);
            let spawn = m.actors[i].position;
            let facing = m.actors[i].facing;
            let mut ctx = LiveContext {
                actors: &mut m.actors,
                programs: &m.programs,
                commands: [None, None],
                scales,
                tick: 0,
                initializing: false,
                round_state: m.round.phase.state(),
            };
            if timing.is_some() {
                let actor = &mut ctx.actors[i];
                actor.ctrl = false;
                if p.actions.contains_key(&0) {
                    actor.animation(0, 0);
                }
                let state = if p.states.contains_key(&5900) {
                    5900
                } else if p.states.contains_key(&190) {
                    190
                } else {
                    0
                };
                if let Err(error) = request_state(&p, &mut ctx, i, state, None, None) {
                    m.diagnostics
                        .push(format!("P{} round start StateDef {state}: {error}", i + 1));
                }
                // Do not run controllers or consume animation time here:
                // both roots see the same first simulation tick.
                continue;
            }
            if p.states.contains_key(&5900) {
                ctx.initializing = true;
                ctx.actors[i].ctrl = false;
                let e = &mut m.eval[i];
                e.begin_tick(MAX_WORK);
                let mut sched = StateScheduler {
                    i,
                    tick: 0,
                    visits: 0,
                    transitions: 0,
                    exhausted: false,
                    stats: &mut m.stats[i],
                    persistence: &mut m.persistence[i],
                    diagnostics: &mut m.diagnostics,
                    logged: &mut m.logged,
                };
                if let Err(error) = request_state(&p, &mut ctx, i, 5900, None, None) {
                    sched.warn(usize::MAX - 4, format!("initial StateDef 5900: {error}"));
                } else {
                    sched.run_current(&p, e, &mut ctx);
                    if matches!(ctx.actors[i].state, 5900 | 5901) || sched.exhausted {
                        sched.warn(usize::MAX - 5, "pre-round configuration did not exit within one bounded pass; intro not simulated".into());
                    }
                }
                e.end_tick();
                // The lab intentionally bypasses intros. Keep script variables
                // and palette, but place the roots back at their stage spawn.
                let actor = &mut ctx.actors[i];
                actor.position = spawn;
                actor.velocity = [0., 0.];
                actor.facing = facing;
                actor.ctrl = true;
                actor.movement_flags = 0;
                actor.push = true;
                actor.screen_bound = true;
                actor.move_camera = [true; 2];
                actor.turned = false;
                actor.airjumps = 0;
                ctx.initializing = false;
            }
            m.eval[i].begin_controller();
            let result = request_state(&m.programs[i], &mut ctx, i, 0, Some(1), None)
                .and_then(|_| initialize_state(&m.programs[i], &mut m.eval[i], &mut ctx, i));
            if let Err(e) = result {
                m.diagnostics
                    .push(format!("P{} initial StateDef 0: {e}", i + 1));
            }
        }
        m
    }
    pub fn round_phase(&self) -> RoundPhase {
        self.round.phase
    }
    pub fn round_phase_ticks(&self) -> u64 {
        self.round.elapsed
    }
    pub fn round_mode(&self) -> bool {
        self.round.scripted
    }
    fn begin_round_tick(&mut self) {
        let asserted = self.actors.iter().any(|a| a.movement_flags & INTRO != 0);
        let events = self.round.begin(asserted);
        if events.place {
            for i in 0..2 {
                let a = &mut self.actors[i];
                a.position = self.spawn[i];
                a.velocity = [0., 0.];
                a.facing = self.spawn_facing[i];
            }
        }
        if events.release {
            for i in 0..2 {
                let p = Arc::clone(&self.programs[i]);
                let mut ctx = LiveContext {
                    actors: &mut self.actors,
                    programs: &self.programs,
                    commands: [None, None],
                    scales: self.scales,
                    tick: self.tick,
                    initializing: false,
                    round_state: self.round.phase.state(),
                };
                ctx.actors[i].ctrl = true;
                if ctx.actors[i].state != 0 {
                    if let Err(error) = request_state(&p, &mut ctx, i, 0, Some(1), None) {
                        if self.diagnostics.len() < 32 {
                            self.diagnostics
                                .push(format!("P{} round control release: {error}", i + 1));
                        }
                    }
                }
            }
        }
        if self.round.phase == RoundPhase::Intro
            && self.round.elapsed == 3600
            && self.diagnostics.len() < 32
        {
            self.diagnostics.push("Intro has held for 3600 ticks; inspect authored AssertSpecial intro and unfinished controllers. Use F9 for the immediate lab.".into());
        }
    }
    pub fn stage_position(&self, i: usize) -> (f32, f32) {
        let p = self.actors[i].position;
        (
            (p[0] * self.scales[i]) as f32,
            (p[1] * self.scales[i]) as f32,
        )
    }
    pub fn set_stage_bounds(&mut self, bounds: (f32, f32)) {
        if bounds.0.is_finite() && bounds.1.is_finite() && bounds.0 <= bounds.1 {
            self.bounds = (f64::from(bounds.0), f64::from(bounds.1));
            self.clamp_axes();
        }
    }
    /// Configure once from stage metadata. No camera pose or manual/debug
    /// rendering flags enter the live simulation.
    pub fn set_screen_limits(&mut self, bounds: (f32, f32), max_gap: f32) {
        if bounds.0.is_finite()
            && bounds.1.is_finite()
            && bounds.0 <= bounds.1
            && max_gap.is_finite()
            && max_gap >= 0.
        {
            self.screen_limits = Some((
                (f64::from(bounds.0), f64::from(bounds.1)),
                f64::from(max_gap),
            ));
            self.clamp_axes();
        }
    }
    fn axis_bounds(&self, i: usize) -> (f64, f64) {
        if self.actors[i].screen_bound
            && let Some((screen, _)) = self.screen_limits
        {
            let lo = self.bounds.0.max(screen.0);
            let hi = self.bounds.1.min(screen.1);
            if lo <= hi {
                return (lo, hi);
            }
        }
        self.bounds
    }
    fn x_world(&self, i: usize) -> f64 {
        self.actors[i].position[0] * self.scales[i]
    }
    fn clamp_axes(&mut self) {
        for i in 0..2 {
            let (lo, hi) = self.axis_bounds(i);
            self.actors[i].position[0] = self.x_world(i).clamp(lo, hi) / self.scales[i];
        }
    }
    fn push_grounded(&mut self, order: [usize; 2]) {
        if self
            .actors
            .iter()
            .any(|a| !a.push || a.state_type == 'a' || a.position[1].abs() > 0.001)
        {
            return;
        }
        let [l, r] = order;
        let width =
            |i: usize, dir| self.programs[i].physics.width(&self.actors[i], dir) * self.scales[i];
        let (ll, lh) = self.axis_bounds(l);
        let (rl, rh) = self.axis_bounds(r);
        let mut required = (width(l, 1) + width(r, -1)).min((rh - ll).max(0.));
        if self.actors.iter().all(|a| a.screen_bound)
            && let Some((_, gap)) = self.screen_limits
        {
            required = required.min(gap);
        }
        let (left, right) = (self.x_world(l), self.x_world(r));
        if right - left < required {
            // Symmetric separation, redistributing displacement against walls.
            let low = ll.max(rl - required);
            let high = lh.min(rh - required);
            if low > high {
                return;
            }
            let x = ((left + right - required) * 0.5).clamp(low, high);
            self.actors[l].position[0] = x / self.scales[l];
            self.actors[r].position[0] = (x + required) / self.scales[r];
            for stats in &mut self.stats {
                stats.push_ticks = stats.push_ticks.saturating_add(1);
            }
        }
    }
    /// World-axis AIR rectangles for the executed action, even if its artwork
    /// was not cached. Empty/unsupported actions do not invent hitboxes.
    pub fn collision_boxes(&self, i: usize, attack: bool) -> impl Iterator<Item = WorldBox> + '_ {
        let actor = &self.actors[i];
        let program = &self.programs[i];
        let action = program.action(actor.anim);
        let frame = action.map(|a| a.frame_at(actor.display_elapsed));
        let boxes = action
            .and_then(|a| a.collision_at(actor.display_elapsed))
            .map(|b| {
                if attack {
                    b.attack.as_ref()
                } else {
                    b.hurt.as_ref()
                }
            })
            .unwrap_or(&[]);
        let scale = (
            self.scales[i] * program.physics.sprite_scale.0,
            self.scales[i] * program.physics.sprite_scale.1,
        );
        let flip = (
            frame.is_some_and(|f| f.flip_x) ^ (actor.facing < 0),
            frame.is_some_and(|f| f.flip_y),
        );
        let axis = self.stage_position(i);
        boxes
            .iter()
            .map(move |b| b.project(axis, (scale.0 as f32, scale.1 as f32), flip))
    }
    pub fn attack_overlap(&self, i: usize) -> bool {
        self.collision_boxes(i, true)
            .any(|a| self.collision_boxes(1 - i, false).any(|b| a.overlaps(b)))
    }
    pub fn advance(&mut self, commands: [Option<&CommandState>; 2]) {
        self.begin_round_tick();
        let previous = [self.x_world(0), self.x_world(1)];
        let was_grounded = self
            .actors
            .iter()
            .all(|a| a.position[1].abs() <= 0.001 && a.state_type != 'a');
        let order = if self.x_world(0) <= self.x_world(1) {
            [0, 1]
        } else {
            [1, 0]
        };
        for a in &mut self.actors {
            a.push = true;
            a.screen_bound = true;
            a.move_camera = [true; 2];
            a.turned = false;
        }
        for i in 0..2 {
            let p = Arc::clone(&self.programs[i]);
            let mut ctx = LiveContext {
                actors: &mut self.actors,
                programs: &self.programs,
                commands,
                scales: self.scales,
                tick: self.tick,
                initializing: false,
                round_state: self.round.phase.state(),
            };
            let e = &mut self.eval[i];
            e.begin_tick(MAX_WORK);
            let mut sched = StateScheduler {
                i,
                tick: self.tick,
                visits: 0,
                transitions: 0,
                exhausted: false,
                stats: &mut self.stats[i],
                persistence: &mut self.persistence[i],
                diagnostics: &mut self.diagnostics,
                logged: &mut self.logged,
            };
            // Native input is processed before the special state passes, as
            // in both reference engines. It changes only the state request.
            if self.round.phase == RoundPhase::Active
                && let Some((id, brake)) = native_action(&p, &ctx.actors[i], commands[i])
            {
                match request_state(&p, &mut ctx, i, id, None, None) {
                    Ok(()) => {
                        if brake {
                            ctx.actors[i].velocity[0] = 0.;
                        }
                        if id == 45 {
                            ctx.actors[i].airjumps += 1;
                        }
                        sched.stats.native_transitions += 1;
                        sched.stats.transitions += 1;
                    }
                    Err(error) => sched.warn(usize::MAX - 1, format!("native state {id}: {error}")),
                }
            }
            ctx.actors[i].movement_flags = 0;
            if ctx.actors[i].state_type != 'a' {
                ctx.actors[i].airjumps = 0;
            }
            for state in [-3, -2, -1] {
                sched.run_pass(&p, e, &mut ctx, state);
            }
            sched.run_current(&p, e, &mut ctx);
            // Integrate once per tick. State 105 owns its scripted landing.
            let a = &mut ctx.actors[i];
            a.position[0] = bounded(a.position[0] + a.velocity[0] * f64::from(a.facing));
            a.position[1] = bounded(a.position[1] + a.velocity[1]);
            match a.physics {
                's' | 'c' => {
                    let j = usize::from(a.physics == 'c');
                    a.velocity[0] = bounded(a.velocity[0] * p.physics.friction[j]);
                    if a.velocity[0].abs() < p.physics.threshold[j] {
                        a.velocity[0] = 0.;
                    }
                }
                'a' => a.velocity[1] = bounded(a.velocity[1] + p.physics.gravity),
                _ => {}
            }
            let landed =
                a.physics == 'a' && a.state != 105 && a.position[1] >= 0. && a.velocity[1] > 0.;
            if landed {
                sched.stats.landings = sched.stats.landings.saturating_add(1);
                match request_state(&p, &mut ctx, i, 52, None, None) {
                    Ok(()) => {
                        sched.stats.transitions += 1;
                        // Execute authored landing immediately, not a second
                        // physics integration. The landing state owns its
                        // PosSet/VelSet, so those triggers see incoming velocity.
                        sched.run_current(&p, e, &mut ctx);
                    }
                    Err(error) => {
                        sched.warn(usize::MAX, format!("landing StateDef 52: {error}"));
                        ctx.actors[i].position[1] = 0.;
                        ctx.actors[i].velocity[1] = 0.;
                        ctx.actors[i].physics = 'n';
                    }
                }
            }
            if sched.exhausted || e.tick_exhausted() {
                sched.stats.budget_ticks = sched.stats.budget_ticks.saturating_add(1);
            }
            let a = &mut ctx.actors[i];
            if !a.pending_entry {
                a.time = a.time.saturating_add(1);
            }
            // Render and collision use the frame evaluated this tick, while
            // next tick's trigger clock advances exactly once.
            a.display_elapsed = a.anim_elapsed;
            a.anim_elapsed = a.anim_elapsed.saturating_add(1);
            e.end_tick();
        }
        self.clamp_axes();
        if self.actors.iter().all(|a| a.screen_bound)
            && let Some((_, gap)) = self.screen_limits
        {
            let mut next = [self.x_world(0), self.x_world(1)];
            limit_outward_motion(previous, &mut next, gap);
            for i in 0..2 {
                self.actors[i].position[0] = next[i] / self.scales[i];
            }
            self.clamp_axes();
        }
        // Airborne crossovers may swap sides before landing. Only prevent
        // tunneling when both actors started the tick on the ground.
        let order = if was_grounded {
            order
        } else if self.x_world(0) <= self.x_world(1) {
            [0, 1]
        } else {
            [1, 0]
        };
        self.push_grounded(order);
        for i in 0..2 {
            let dx = self.x_world(1 - i) - self.x_world(i);
            let a = &mut self.actors[i];
            if !a.turned
                && a.movement_flags & NO_TURN == 0
                && a.ctrl
                && a.move_type == 'i'
                && matches!(a.state_type, 's' | 'c')
                && a.position[1].abs() <= 0.001
                && dx != 0.
            {
                a.face(if dx > 0. { 1 } else { -1 });
            }
        }
        self.tick = self.tick.saturating_add(1);
        self.round.end();
    }
}

/// Read-only preview of a variable-selected idle. Only configuration and
/// state-0 controllers are compiled; all other states retain just their
/// definitions so a real ChangeState destination can be verified. This is
/// intentionally not a full character simulation or intro preview.
pub(crate) fn configured_idle_action(
    root: &std::path::Path,
    manifest: &std::path::Path,
    air: &crate::catalog::Def,
    palette: u16,
    cancel: &impl Fn() -> bool,
) -> Option<i32> {
    let mut scripts = CharacterScripts::load(root, manifest, cancel).ok()?;
    if !scripts.state_index.contains_key(&5900) {
        return None;
    }
    let mut selected = BTreeSet::new();
    for state in &mut scripts.states {
        if matches!(state.number, 0 | 5900 | 5901) {
            selected.extend(state.controllers.iter().map(|r| (r.file, r.section)));
        } else {
            state.controllers.clear();
        }
    }
    let trig = Arc::new(CompiledTriggers::compile_subset(&scripts, Some(&selected), cancel).ok()?);
    let p = Arc::new(
        RuntimeProgram::build(&scripts, trig, crate::scene::animations(air), cancel).ok()?,
    );
    if cancel() {
        return None;
    }
    let mut m = LiveMatch::new_with_palettes(
        [p.clone(), p],
        [(-80., 0.), (80., 0.)],
        [1, -1],
        [1., 1.],
        [0, 0],
        [palette; 2],
    );
    m.advance([None, None]);
    let a = &m.actors[0];
    (a.state == 0 && m.stats[0].errors == 0 && m.programs[0].action(a.anim).is_some())
        .then_some(a.anim)
}
