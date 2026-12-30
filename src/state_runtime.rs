//! Bounded two-root runtime with non-combat visual helper entities.
use crate::{
    audio::{CHANNELS_PER_OWNER, PlaySound, SoundEvent, SoundRef},
    battle::limit_outward_motion,
    collision::WorldBox,
    combat::{Attr, Combat, FallData, Filter, GetHit, GuardData, Hit, HitFlags, SparkRef},
    command::CommandState,
    expression::{Context, EvalError, Evaluator, Program, Value, compile},
    expression_import::{CompiledTriggers, Variables},
    round_runtime::{RoundClock, RoundPhase, RoundTiming},
    scene::{Animation, StageBlend},
    script::{CharacterScripts, SectionRef},
    sprite_file::Id,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

const MAX_VISITS: usize = 2048;
const MAX_TRANSITIONS: usize = 64;
const MAX_WORK: usize = 65_536;
const HELPER_LIMIT: usize = 64;
const HELPER_OWNER_LIMIT: usize = 32;
const HELPER_WORK: usize = 8192;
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
// Legacy Windows strtol clamps an oversized decimal to the signed 32-bit limit.
// Apply narrowly to the known compatibility fields, not arbitrary expressions.
impl Params {
    fn controller_param(&mut self, key: &str, raw: &str) -> Result<Param> {
        if matches!(
            key,
            "pausemovetime" | "supermovetime" | "supermove" | "projpriority"
        ) {
            let raw = raw.trim();
            let digits = raw.strip_prefix('+').unwrap_or(raw);
            if !digits.is_empty()
                && digits.len() <= crate::expression::MAX_SOURCE
                && digits.bytes().all(|b| b.is_ascii_digit())
                && digits.parse::<i32>().is_err()
            {
                return self.add("2147483647");
            }
        }
        self.add(raw)
    }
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
    sprpriority: Option<Param>,
    hit_persist: Option<Param>,
    contact_persist: Option<Param>,
    count_persist: Option<Param>,
    types: [Option<char>; 3],
}
#[derive(Debug)]
struct SoundRefPlan {
    common: bool,
    group: Param,
    number: Param,
}
impl SoundRefPlan {
    fn parse(raw: &str, default_common: bool, params: &mut Params) -> Result<Self> {
        let raw = raw.trim();
        let (common, raw) = match raw.as_bytes().first() {
            Some(b'f' | b'F') => (true, &raw[1..]),
            Some(b's' | b'S') => (false, &raw[1..]),
            _ => (default_common, raw),
        };
        let (group, number) = pair(raw).ok_or_else(|| err("Expected sound group, number"))?;
        Ok(Self {
            common,
            group: params.add(group)?,
            number: params.add(number)?,
        })
    }
    fn evaluate(&self, val: &mut impl FnMut(Param) -> Result<Value>) -> Result<Option<SoundRef>> {
        let group = val(self.group)?.integer()?;
        let number = val(self.number)?.integer()?;
        Ok(match (u32::try_from(group), u32::try_from(number)) {
            (Ok(group), Ok(number)) => Some(SoundRef {
                common: self.common,
                id: (group, number),
            }),
            _ => None,
        })
    }
}
#[derive(Debug)]
struct SoundPlan {
    reference: SoundRefPlan,
    channel: Option<Param>,
    legacy_volume: Option<Param>,
    volume: Option<Param>,
    pan: Option<Param>,
    absolute: bool,
    freq: Option<Param>,
    looped: Option<Param>,
    low_priority: Option<Param>,
}
#[derive(Debug)]
struct HitPlan {
    palette: PalettePlan,
    sounds: [Option<SoundRefPlan>; 2],
    sparks: [Option<(bool, Param)>; 2],
    spark_xy: [Option<Param>; 2],
    min_dist: [Option<Param>; 2],
    max_dist: [Option<Param>; 2],
    snap_time: Option<Param>,
    draw_priority: [Option<Param>; 2],
    attr: Attr,
    id: Option<Param>,
    chain_id: Option<Param>,
    no_chain: [Option<Param>; 2],
    affects_enemy: bool,
    flags: HitFlags,
    damage: Option<Param>,
    guard_flags: HitFlags,
    guard_damage: Option<Param>,
    guard_pause: [Option<Param>; 2],
    guard_velocity: [[Option<Param>; 2]; 2],
    guard_time: Option<Param>,
    guard_slide: Option<Param>,
    guard_ctrl: [Option<Param>; 2],
    guard_power: [Option<Param>; 2],
    guard_kill: Option<Param>,
    guard_dist: Option<Param>,
    pause: [Option<Param>; 2],
    velocity: [[Option<Param>; 2]; 2],
    corner_push: [Option<Param>; 5],
    time: [Option<Param>; 2],
    slide: Option<Param>,
    anim: [i32; 2],
    hit_type: [i32; 2],
    fall: Option<Param>,
    air_fall: Option<Param>,
    fall_velocity: [Option<Param>; 2],
    fall_recover: Option<Param>,
    fall_recovertime: Option<Param>,
    fall_damage: Option<Param>,
    fall_kill: Option<Param>,
    force_no_fall: Option<Param>,
    fall_anim: i32,
    kill: Option<Param>,
    force_stand: Option<Param>,
    numhits: Option<Param>,
    power: [Option<Param>; 2],
    yaccel: Option<Param>,
    custom: [Option<Param>; 2],
    p2_get_p1_state: Option<Param>,
    p1_facing: Option<Param>,
    p1_get_p2_facing: Option<Param>,
    p2_facing: Option<Param>,
}
impl HitPlan {
    fn parse<'a>(
        get: impl Fn(&'static str) -> Option<&'a str>,
        params: &mut Params,
    ) -> Result<Self> {
        let attr = Attr::parse_hitdef(get("attr").ok_or_else(|| err("Missing HitDef attr"))?)
            .ok_or_else(|| err("Invalid HitDef attr"))?;
        let flags = HitFlags::parse(get("hitflag").unwrap_or("MAF"))
            .ok_or_else(|| err("Invalid HitDef hitflag"))?;
        let [damage, guard_damage] = hit_pair(get("damage"), params)?;
        let guard_flags = HitFlags::parse(get("guardflag").unwrap_or(""))
            .ok_or_else(|| err("Invalid HitDef guardflag"))?;
        let guard_pause = hit_pair(get("guard.pausetime"), params)?;
        let guard_velocity = [
            hit_pair(get("guard.velocity"), params)?,
            hit_pair(get("airguard.velocity"), params)?,
        ];
        let pause = hit_pair(get("pausetime"), params)?;
        let no_chain = hit_pair(get("nochainid"), params)?;
        let affects_enemy = match get("affectteam")
            .unwrap_or("E")
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "e" | "b" => true,
            "f" => false,
            _ => return Err(err("Invalid HitDef affectteam")),
        };
        let velocity = [
            hit_pair(get("ground.velocity"), params)?,
            hit_pair(get("air.velocity"), params)?,
        ];
        let [getpower, guard_getpower] = hit_pair(get("getpower"), params)?;
        let [givepower, guard_givepower] = hit_pair(get("givepower"), params)?;
        let power = [getpower, givepower];
        // A bad sound expression must not discard an otherwise usable hit.
        let sounds = ["hitsound", "guardsound"]
            .map(|key| get(key).and_then(|raw| SoundRefPlan::parse(raw, true, params).ok()));
        let sparks = ["sparkno", "guard.sparkno"].map(|key| {
            let raw = get(key).unwrap_or("-2").trim();
            let (common, expr) = match raw.as_bytes().first() {
                Some(b's' | b'S') => (false, &raw[1..]),
                Some(b'f' | b'F') => (true, &raw[1..]),
                _ => (true, raw),
            };
            params.add(expr).ok().map(|id| (common, id))
        });
        let spark_xy = hit_pair(get("sparkxy"), params).unwrap_or_default();
        // Snap overrides both distance limits; optional third field is bind time.
        let (min_dist, max_dist, snap_time) = if let Some(raw) = get("snap") {
            let (x, rest) = pair(raw).unwrap_or((raw, ""));
            let (y, time) = pair(rest).unwrap_or((rest, ""));
            let mut opt = |v: &str| {
                if v.trim().is_empty() {
                    None
                } else {
                    params.add(v).ok()
                }
            };
            let d = [opt(x), opt(y)];
            (d, d, opt(time))
        } else {
            (
                hit_pair(get("mindist"), params).unwrap_or_default(),
                hit_pair(get("maxdist"), params).unwrap_or_default(),
                None,
            )
        };
        let palette = PalettePlan {
            time: get("palfx.time").and_then(|x| params.add(x).ok()),
            color: get("palfx.color").and_then(|x| params.add(x).ok()),
            invert: get("palfx.invertall").and_then(|x| params.add(x).ok()),
            add: tuple_params(get("palfx.add"), params).unwrap_or_default(),
            mul: tuple_params(get("palfx.mul"), params).unwrap_or_default(),
            sinadd: tuple_params(get("palfx.sinadd"), params).unwrap_or_default(),
        };
        let mut optional = |key| get(key).map(|x| params.add(x)).transpose();
        let anim = hit_anim(get("animtype").unwrap_or("light"))?;
        let ty = hit_type(get("ground.type").unwrap_or("high"))?;
        Ok(Self {
            palette,
            sounds,
            sparks,
            spark_xy,
            min_dist,
            max_dist,
            snap_time,
            draw_priority: [
                if get("p1sprpriority").is_some() {
                    optional("p1sprpriority")?
                } else {
                    optional("sprpriority")?
                },
                optional("p2sprpriority")?,
            ],
            attr,
            id: optional("id")?,
            chain_id: optional("chainid")?,
            no_chain,
            affects_enemy,
            flags,
            damage,
            guard_flags,
            guard_damage,
            guard_pause,
            guard_velocity,
            guard_time: optional("guard.hittime")?,
            guard_slide: optional("guard.slidetime")?,
            guard_ctrl: [optional("guard.ctrltime")?, optional("airguard.ctrltime")?],
            guard_power: [guard_getpower, guard_givepower],
            guard_kill: optional("guard.kill")?,
            guard_dist: optional("guard.dist")?,
            pause,
            velocity,
            corner_push: [
                optional("ground.cornerpush.veloff")?,
                optional("air.cornerpush.veloff")?,
                optional("down.cornerpush.veloff")?,
                optional("guard.cornerpush.veloff")?,
                optional("airguard.cornerpush.veloff")?,
            ],
            power,
            time: [optional("ground.hittime")?, optional("air.hittime")?],
            slide: optional("ground.slidetime")?,
            anim: [
                anim,
                get("air.animtype")
                    .map(hit_anim)
                    .transpose()?
                    .unwrap_or(anim),
            ],
            hit_type: [ty, get("air.type").map(hit_type).transpose()?.unwrap_or(ty)],
            fall: optional("fall")?,
            air_fall: optional("air.fall")?,
            fall_velocity: [optional("fall.xvelocity")?, optional("fall.yvelocity")?],
            fall_recover: optional("fall.recover")?,
            fall_recovertime: optional("fall.recovertime")?,
            fall_damage: optional("fall.damage")?,
            fall_kill: optional("fall.kill")?,
            force_no_fall: optional("forcenofall")?,
            fall_anim: get("fall.animtype")
                .map(hit_anim)
                .transpose()?
                .unwrap_or_else(|| {
                    match get("air.animtype")
                        .and_then(|v| hit_anim(v).ok())
                        .unwrap_or(anim)
                    {
                        4 => 4,
                        5 => 5,
                        _ => 3,
                    }
                }),
            kill: optional("kill")?,
            force_stand: optional("forcestand")?,
            numhits: optional("numhits")?,
            yaccel: optional("yaccel")?,
            custom: [optional("p1stateno")?, optional("p2stateno")?],
            p2_get_p1_state: optional("p2getp1state")?,
            p1_facing: optional("p1facing")?,
            p1_get_p2_facing: optional("p1getp2facing")?,
            p2_facing: optional("p2facing")?,
        })
    }
}
// Legacy CNS HitDef reaction keywords use their initial letter, not an
// exact spelling. E.g. "med", "medium" and "M" mean the same reaction.
fn hit_anim(raw: &str) -> Result<i32> {
    match raw.trim().as_bytes().first().map(u8::to_ascii_lowercase) {
        Some(b'l') => Ok(0),
        Some(b'm') => Ok(1),
        Some(b'h') => Ok(2),
        Some(b'b') => Ok(3),
        Some(b'u') => Ok(4),
        Some(b'd') => Ok(5),
        _ => Err(err("Invalid HitDef animtype")),
    }
}
fn hit_type(raw: &str) -> Result<i32> {
    match raw.trim().as_bytes().first().map(u8::to_ascii_lowercase) {
        Some(b'n') => Ok(0),
        Some(b'h') => Ok(1),
        Some(b'l') => Ok(2),
        Some(b't') => Ok(3),
        _ => Err(err("Invalid HitDef hit type")),
    }
}
fn tuple_params<const N: usize>(
    raw: Option<&str>,
    params: &mut Params,
) -> Result<[Option<Param>; N]> {
    let mut out = [None; N];
    let Some(mut rest) = raw else { return Ok(out) };
    for slot in &mut out {
        let (item, next) = pair(rest).map_or((rest, None), |(a, b)| (a, Some(b)));
        if !item.trim().is_empty() {
            *slot = Some(params.add(item)?);
        }
        match next {
            Some(next) => rest = next,
            None => return Ok(out),
        }
    }
    Err(err("Too many vector components"))
}
fn hit_pair(raw: Option<&str>, params: &mut Params) -> Result<[Option<Param>; 2]> {
    let Some(raw) = raw else {
        return Ok([None, None]);
    };
    if raw.contains(',')
        && let Some(at) = crate::expression::parameter_boundary(raw)
    {
        let (x, y) = (&raw[..at], &raw[at + 1..]);
        Ok([
            Some(params.add(x)?),
            if y.trim().is_empty() {
                None
            } else {
                Some(params.add(y)?)
            },
        ])
    } else {
        Ok([Some(params.add(raw)?), None])
    }
}
// Shared by reference unless ownpal snapshots the current table.
// Keep only IDs here: pixels and immutable color tables belong to the archive.
#[derive(Debug, Clone, Default)]
pub struct PaletteMap(Arc<std::sync::Mutex<Vec<(Option<Id>, Id)>>>);
impl PaletteMap {
    fn fork(&self, private: bool) -> Self {
        if !private {
            return self.clone();
        }
        Self(Arc::new(std::sync::Mutex::new(
            self.0.lock().unwrap().clone(),
        )))
    }
    pub fn lookup(&self, source: Option<Id>) -> Option<Id> {
        let id = source?;
        let table = self.0.lock().unwrap();
        table
            .iter()
            .find(|(s, _)| *s == Some(id))
            .or_else(|| table.iter().find(|(s, _)| s.is_none()))
            .map(|(_, d)| *d)
    }
    fn set(&self, source: Option<Id>, dest: Option<Id>) -> Result<()> {
        let mut table = self.0.lock().unwrap();
        if source.is_none() {
            table.clear();
        }
        if dest.is_none() || source == dest {
            table.retain(|(s, _)| *s != source);
        } else if let Some((_, d)) = table.iter_mut().find(|(s, _)| *s == source) {
            *d = dest.unwrap();
        } else if table.len() < 8 {
            table.push((source, dest.unwrap()));
        } else {
            return Err(err("Palette remap limit reached"));
        }
        Ok(())
    }
}
fn palette_id(group: i32, index: i32) -> Result<Option<Id>> {
    if group == -1 {
        return Ok(None);
    }
    let component = |n| u16::try_from(n).map_err(|_| err("Invalid palette coordinate"));
    Ok(Some(Id(component(group)?, component(index)?)))
}

// Independent, owner-scoped visual entities. No hitboxes or state execution.
// A compact pool is deliberately bounded separately from sprite memory.
const EXPLOD_LIMIT: usize = 128;
const EXPLOD_OWNER_LIMIT: usize = 64;
#[derive(Debug, Clone, Copy)]
enum ExplodAnchor {
    Owner,
    Enemy,
    World,
    Left,
    Right,
    Front,
    Back,
}
#[derive(Debug)]
struct ExplodPlan {
    common: bool,
    id: Option<Param>,
    action: Option<Param>,
    random: [Option<Param>; 2],
    anchor: Option<ExplodAnchor>,
    pos: [Option<Param>; 2],
    vel: [Option<Param>; 2],
    accel: [Option<Param>; 2],
    scale: [Option<Param>; 2],
    angle: Option<Param>,
    facing: Option<Param>,
    vfacing: Option<Param>,
    bindtime: Option<Param>,
    removetime: Option<Param>,
    priority: Option<Param>,
    ontop: Option<Param>,
    ignore_pause: Option<Param>,
    pause_move: [Option<Param>; 2],
    supermove: Option<Param>,
    remove_on_hit: Option<Param>,
    ownpal: Option<Param>,
    remappal: [Option<Param>; 2],
    blend: Option<StageBlend>,
    alpha: [Option<Param>; 2],
}
impl ExplodPlan {
    fn parse<'a>(
        get: impl Fn(&'static str) -> Option<&'a str>,
        params: &mut Params,
        modify: bool,
    ) -> Result<Self> {
        let anchor = match get("postype")
            .map(|v| v.trim().to_ascii_lowercase())
            .as_deref()
        {
            None => None,
            Some("p1") => Some(ExplodAnchor::Owner),
            Some("p2") => Some(ExplodAnchor::Enemy),
            Some("none") => Some(ExplodAnchor::World),
            Some("left") => Some(ExplodAnchor::Left),
            Some("right") => Some(ExplodAnchor::Right),
            Some("front") => Some(ExplodAnchor::Front),
            Some("back") => Some(ExplodAnchor::Back),
            _ => return Err(err("Unknown Explod postype")),
        };
        let anchor = match (
            get("space")
                .map(str::trim)
                .map(str::to_ascii_lowercase)
                .as_deref(),
            anchor,
        ) {
            (Some("screen"), None | Some(ExplodAnchor::World)) => Some(ExplodAnchor::Left),
            (Some("screen"), Some(ExplodAnchor::Owner | ExplodAnchor::Enemy)) => {
                return Err(err("Screen player binding unavailable"));
            }
            (
                Some("stage"),
                Some(
                    ExplodAnchor::Left
                    | ExplodAnchor::Right
                    | ExplodAnchor::Front
                    | ExplodAnchor::Back,
                ),
            ) => return Err(err("Stage edge binding unavailable")),
            (_, anchor) => anchor,
        };
        let mut common = false;
        let action = get("anim")
            .map(|raw| {
                // Common fight-effect archives have their own AIR and palette namespace.
                let raw = raw.trim();
                let prefixed = raw.as_bytes().get(1).is_some_and(|b| {
                    b.is_ascii_digit() || b.is_ascii_whitespace() || matches!(b, b'(' | b'-' | b'+')
                });
                if prefixed && raw.starts_with(['F', 'f']) {
                    common = true;
                }
                params.add(if prefixed {
                    raw.strip_prefix(['S', 's', 'F', 'f']).unwrap_or(raw)
                } else {
                    raw
                })
            })
            .transpose()?;
        if !modify && action.is_none() {
            return Err(err("Missing Explod anim"));
        }
        let pos = hit_pair(get("pos"), params)?;
        let random = hit_pair(get("random"), params)?;
        let vel = hit_pair(get("vel").or_else(|| get("velocity")), params)?;
        let accel = hit_pair(get("accel"), params)?;
        let scale = hit_pair(get("scale"), params)?;
        let alpha = hit_pair(get("alpha"), params)?;
        // ModifyExplod does not reinitialize palette ownership.
        let remappal = hit_pair(
            if modify || common {
                None
            } else {
                get("remappal")
            },
            params,
        )?;
        let blend = match get("trans")
            .map(|v| v.trim().to_ascii_lowercase())
            .as_deref()
        {
            None | Some("default") => None,
            Some("none") => Some(StageBlend::Normal),
            Some("add" | "addalpha") => Some(StageBlend::Add(256, 256)),
            Some("add1") => Some(StageBlend::Add(256, 128)),
            Some("sub") => Some(StageBlend::Sub),
            _ => return Err(err("Invalid Explod transparency")),
        };
        let mut opt = |key| {
            get(key)
                .map(|v| params.controller_param(key, v))
                .transpose()
        };
        Ok(Self {
            common,
            id: opt("id")?,
            action,
            random,
            anchor,
            pos,
            vel,
            accel,
            scale,
            angle: opt("angle")?,
            facing: opt("facing")?,
            vfacing: opt("vfacing")?,
            bindtime: opt("bindtime")?,
            removetime: opt("removetime")?,
            priority: opt("sprpriority")?,
            ontop: opt("ontop")?,
            ignore_pause: opt("ignorehitpause")?,
            pause_move: [opt("pausemovetime")?, opt("supermovetime")?],
            supermove: opt("supermove")?,
            remove_on_hit: opt("removeongethit")?,
            ownpal: opt("ownpal")?,
            remappal,
            blend,
            alpha,
        })
    }
}
// Projectile artwork is a root-owned entity, not an Explod or a helper.
// Visual and combat lifetime share the same instance.
#[derive(Debug)]
struct ProjectilePlan {
    hit: Option<HitPlan>,
    hit_action: Option<Param>,
    cancel_action: Option<Param>,
    hits: Option<Param>,
    miss_time: Option<Param>,
    clash_priority: Option<Param>,
    remove_on_hit: Option<Param>,
    action: Param,
    remove_action: Option<Param>,
    id: Option<Param>,
    duration: Option<Param>,
    priority: Option<Param>,
    ownpal: Option<Param>,
    remappal: [Option<Param>; 2],
    offset: [Option<Param>; 2],
    velocity: [Option<Param>; 2],
    acceleration: [Option<Param>; 2],
    multiplier: [Option<Param>; 2],
    scale: [Option<Param>; 2],
    remove_velocity: [Option<Param>; 2],
    pause_move: [Option<Param>; 2],
    anchor: ExplodAnchor,
}
impl ProjectilePlan {
    fn parse<'a>(
        get: impl Fn(&'static str) -> Option<&'a str>,
        params: &mut Params,
    ) -> Result<Self> {
        let anchor = match get("postype")
            .unwrap_or("p1")
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "p1" => ExplodAnchor::Owner,
            "p2" => ExplodAnchor::Enemy,
            "none" => ExplodAnchor::World,
            _ => return Err(err("Unsupported Projectile postype")),
        };
        let remappal = hit_pair(get("remappal"), params)?;
        let offset = hit_pair(get("offset"), params)?;
        let velocity = hit_pair(get("velocity"), params)?;
        let acceleration = hit_pair(get("accel"), params)?;
        let multiplier = hit_pair(get("velmul"), params)?;
        let scale = hit_pair(get("projscale"), params)?;
        let remove_velocity = hit_pair(get("remvelocity"), params)?;
        let hit = get("attr")
            .map(|_| HitPlan::parse(&get, params))
            .transpose()?;
        let mut opt = |key| {
            get(key)
                .map(|v| params.controller_param(key, v))
                .transpose()
        };
        Ok(Self {
            hit,
            hit_action: opt("projhitanim")?,
            cancel_action: if get("projcancelanim").is_some() {
                opt("projcancelanim")?
            } else if get("projremanim").is_some() {
                opt("projremanim")?
            } else {
                opt("projhitanim")?
            },
            hits: opt("projhits")?,
            miss_time: opt("projmisstime")?,
            clash_priority: opt("projpriority")?,
            remove_on_hit: opt("projremove")?,
            action: opt("projanim")?.ok_or_else(|| err("Missing Projectile projanim"))?,
            remove_action: if get("projremanim").is_some() {
                opt("projremanim")?
            } else {
                opt("projhitanim")?
            },
            id: opt("projid")?,
            duration: opt("projremovetime")?,
            priority: opt("projsprpriority")?,
            ownpal: opt("ownpal")?,
            remappal,
            offset,
            velocity,
            acceleration,
            multiplier,
            scale,
            remove_velocity,
            anchor,
            pause_move: [opt("pausemovetime")?, opt("supermovetime")?],
        })
    }
}

#[derive(Debug)]
pub struct ProjectileVisual {
    hit: Option<Hit>,
    hit_action: i32,
    cancel_action: i32,
    hits_left: i32,
    miss_time: u32,
    cooldown: u32,
    hitpause: u32,
    clash_priority: i32,
    remove_on_hit: bool,
    guard_dist: f64,
    dead: bool,
    frozen: bool,
    fresh: bool,
    pub owner: usize,
    pub id: i32,
    pub action: i32,
    pub frame_time: u64,
    pub age: u64,
    pub position: [f64; 2],
    pub facing: i8,
    pub scale: [f64; 2],
    pub priority: i32,
    pub palette: u16,
    pub mappings: PaletteMap,
    pub ownpal: bool,
    velocity: [f64; 2],
    acceleration: [f64; 2],
    multiplier: [f64; 2],
    duration: i32,
    remove_action: i32,
    remove_velocity: [f64; 2],
    removing: bool,
    pause_move: [i32; 2],
}
impl ProjectileVisual {
    fn can_clash(&self) -> bool {
        !self.dead
            && !self.removing
            && !self.frozen
            && self.hitpause == 0
            && self.hit.is_some()
            && self.hits_left > 0
    }
    fn finish(&mut self, action: i32, program: &RuntimeProgram) {
        if action < 0 || program.action(action).is_none() {
            self.dead = true;
            return;
        }
        self.removing = true;
        self.action = action;
        self.age = 0;
        self.frame_time = 0;
        self.velocity = self.remove_velocity;
        self.acceleration = [0.; 2];
        self.multiplier = [1.; 2];
    }
    fn boxes<'a>(
        &self,
        program: &'a RuntimeProgram,
        world_scale: f64,
        attack: bool,
    ) -> impl Iterator<Item = WorldBox> + 'a {
        let action = program.action(self.action);
        let frame = action.map(|a| a.frame_at(self.frame_time));
        let rects = action
            .and_then(|a| a.collision_at(self.frame_time))
            .map(|b| {
                if attack {
                    b.attack.as_ref()
                } else {
                    b.hurt.as_ref()
                }
            })
            .unwrap_or(&[]);
        let axis = (self.position[0] as f32, self.position[1] as f32);
        let scale = (
            (world_scale * self.scale[0].abs()) as f32,
            (world_scale * self.scale[1].abs()) as f32,
        );
        let flip = (
            frame.is_some_and(|f| f.flip_x) ^ (self.facing < 0) ^ (self.scale[0] < 0.),
            frame.is_some_and(|f| f.flip_y) ^ (self.scale[1] < 0.),
        );
        rects.iter().map(move |b| b.project(axis, scale, flip))
    }
}
fn execute_projectile(
    plan: &ProjectilePlan,
    p: &RuntimeProgram,
    e: &mut Evaluator,
    c: &mut LiveContext<'_>,
    emitter: usize,
) -> Result<()> {
    if c.initializing {
        return Ok(());
    }
    let root = c.actors.root(emitter);
    if c.projectiles.len() >= 128 || c.projectiles.iter().filter(|x| x.owner == root).count() >= 64
    {
        return Ok(());
    }
    let mut num = |param: Option<Param>, default: f64| -> Result<f64> {
        param
            .map(|id| {
                p.params
                    .eval(id, e, c, emitter as u32)
                    .and_then(|v| v.number())
            })
            .transpose()
            .map(|v| v.unwrap_or(default))
    };
    let action = num(Some(plan.action), -1.)? as i32;
    let hit_action = num(plan.hit_action, -1.)? as i32;
    let cancel_action = num(plan.cancel_action, -1.)? as i32;
    let hits_left = (num(plan.hits, 1.)? as i32).clamp(0, 1000);
    let miss_time = (num(plan.miss_time, 0.)? as i32).clamp(0, 3600) as u32;
    let clash_priority = (num(plan.clash_priority, 1.)? as i32).max(0);
    let remove_on_hit = num(plan.remove_on_hit, 1.)? != 0.;
    let remove_action = num(plan.remove_action, -1.)? as i32;
    let duration = match num(plan.duration, -1.)? as i32 {
        n if n < -1 => 1,
        n => n,
    };
    let id = (num(plan.id, 0.)? as i32).max(0);
    let priority = num(plan.priority, 3.)? as i32;
    let ownpal = num(plan.ownpal, 0.)? != 0.;
    let remap = [
        num(plan.remappal[0], -1.)? as i32,
        num(plan.remappal[1], 0.)? as i32,
    ];
    let pause_move = [
        num(plan.pause_move[0], 0.)? as i32,
        num(plan.pause_move[1], 0.)? as i32,
    ];
    let mut pair = |params: [Option<Param>; 2], default: f64| -> Result<[f64; 2]> {
        Ok([num(params[0], default)?, num(params[1], default)?])
    };
    let offset = pair(plan.offset, 0.)?;
    let velocity = pair(plan.velocity, 0.)?;
    let acceleration = pair(plan.acceleration, 0.)?;
    let multiplier = pair(plan.multiplier, 1.)?;
    let remove_velocity = pair(plan.remove_velocity, 0.)?;
    let scale = pair(plan.scale, 1.)?.map(|v| v.clamp(-64., 64.));
    if action >= 0 {
        animation_offset(&c.programs[root], action, 1)?;
    }
    let emitter_facing = c.actors[emitter].facing;
    let (origin, facing) = match plan.anchor {
        ExplodAnchor::Enemy => (
            c.actors[1 - root].position.map(|x| x * c.scales[1 - root]),
            emitter_facing,
        ),
        ExplodAnchor::World => ([0., 0.], emitter_facing),
        _ => (
            c.actors[emitter].position.map(|x| x * c.scales[root]),
            emitter_facing,
        ),
    };
    let state_scale = c.scales[c.actors[emitter].state_owner];
    let world = |v: [f64; 2]| {
        [
            bounded(v[0] * state_scale * f64::from(facing)),
            bounded(v[1] * state_scale),
        ]
    };
    let offset = world(offset);
    // Legacy Projectile_Fire uses the root's shared map by default;
    // a private palette snapshots the firing entity instead.
    let mappings = if ownpal {
        c.actors[emitter].mappings.fork(true)
    } else {
        c.actors[root].mappings.clone()
    };
    if ownpal && let Some(dest) = palette_id(remap[0], remap[1])? {
        mappings.set(None, Some(dest))?;
    }
    let (mut hit, guard_dist) = if let Some(plan) = &plan.hit {
        let (mut hit, dist) = evaluate_hit(plan, p, e, c, emitter, true)?;
        hit.attr = hit.attr.with_default_state(c.actors[emitter].state_type);
        (Some(hit), dist)
    } else {
        (None, -1.)
    };
    // Projectile velocity/reaction values belong to the emitter's state coordinates.
    if let Some(h) = &mut hit {
        let ratio = state_scale / c.scales[root];
        for v in h.velocity.iter_mut().chain(h.guard.velocity.iter_mut()) {
            *v = v.map(|v| bounded(v * ratio));
        }
        h.yaccel *= ratio;
        h.fall_data.x = h.fall_data.x.map(|v| v * ratio);
        h.fall_data.y *= ratio;
    }
    let guard_dist = if guard_dist < 0. {
        constant(&c.programs[root], "size.proj.attack.dist", 90) as f64 * c.scales[root]
    } else {
        guard_dist * state_scale
    };
    c.projectiles.push(ProjectileVisual {
        hit,
        hit_action,
        cancel_action,
        hits_left,
        miss_time,
        cooldown: 0,
        hitpause: 0,
        clash_priority,
        remove_on_hit,
        guard_dist,
        dead: false,
        frozen: false,
        fresh: true,
        owner: root,
        id,
        action,
        frame_time: 0,
        age: 0,
        position: [
            bounded(origin[0] + offset[0]),
            bounded(origin[1] + offset[1]),
        ],
        facing,
        scale,
        priority,
        palette: c.actors[root].palette,
        mappings,
        ownpal,
        velocity: world(velocity),
        acceleration: world(acceleration),
        multiplier,
        duration,
        remove_action,
        remove_velocity: world(remove_velocity),
        removing: false,
        pause_move,
    });
    Ok(())
}
fn advance_projectiles(
    projectiles: &mut Vec<ProjectileVisual>,
    programs: &[Arc<RuntimeProgram>; 2],
    active: Option<usize>,
    bounds: (f64, f64),
) {
    projectiles.retain_mut(|x| {
        if x.dead {
            return false;
        }
        x.frozen = false;
        if let Some(k) = active {
            if x.pause_move[k] == 0 {
                x.frozen = true;
                return true;
            }
            if x.pause_move[k] > 0 {
                x.pause_move[k] -= 1;
            }
        }
        if x.hitpause > 0 {
            x.hitpause -= 1;
            x.frozen = true;
            return true;
        }
        x.cooldown = x.cooldown.saturating_sub(1);
        // The launch tick already integrates position before collision, but
        // still presents the initial AIR sample and age zero.
        if x.fresh {
            x.fresh = false;
        } else {
            x.age = x.age.saturating_add(1);
            x.frame_time = x.frame_time.saturating_add(1);
        }
        let finished = programs[x.owner]
            .action(x.action)
            .and_then(|a| a.finite_duration())
            .is_some_and(|n| x.frame_time >= n.max(1));
        let expired = if x.removing {
            finished || x.age >= 600
        } else {
            (x.duration >= 0 && x.age >= x.duration.max(1) as u64)
                || x.position[0] < bounds.0 - 320.
                || x.position[0] > bounds.1 + 320.
                || x.position[1].abs() > 2048.
        };
        if expired {
            if !x.removing
                && x.remove_action >= 0
                && programs[x.owner].action(x.remove_action).is_some()
            {
                x.removing = true;
                x.action = x.remove_action;
                x.frame_time = 0;
                x.age = 0;
                x.velocity = x.remove_velocity;
                x.acceleration = [0.; 2];
                x.multiplier = [1.; 2];
            } else {
                return false;
            }
        }
        for axis in 0..2 {
            x.position[axis] = bounded(x.position[axis] + x.velocity[axis]);
            x.velocity[axis] =
                bounded(x.velocity[axis] * x.multiplier[axis] + x.acceleration[axis]);
        }
        if !x.removing && x.velocity[0] != 0. {
            x.facing = if x.velocity[0] < 0. { -1 } else { 1 };
        }
        true
    });
}

#[derive(Debug)]
pub struct Explod {
    pub common: bool,
    pub ownpal: bool,
    pub remappal: Option<crate::sprite_file::Id>,
    pub mappings: PaletteMap,
    pub owner: usize,
    pub entity: usize,
    pub id: i32,
    pub action: i32,
    pub age: u64,
    pub frame_time: u64,
    pub position: [f64; 2], // stage units relative to world or resolved screen edge
    screen_right: Option<bool>,
    pub scale: [f64; 2],
    pub angle: f64,
    pub facing: i8,
    pub vfacing: i8,
    pub priority: i32,
    pub ontop: bool,
    pub blend: Option<StageBlend>,
    pub palette: u16,
    velocity: [f64; 2],
    acceleration: [f64; 2],
    anchor: ExplodAnchor,
    offset: [f64; 2],
    direction: i8,
    bindtime: i32,
    removetime: i32,
    ignore_pause: bool,
    pause_move: [i32; 2],
    advanced: bool,
    remove_on_hit: bool,
}
impl Explod {
    fn new(owner: usize, entity: usize, palette: u16) -> Self {
        Self {
            common: false,
            ownpal: false,
            remappal: None,
            mappings: PaletteMap::default(),
            owner,
            entity,
            id: 0,
            action: -1,
            age: 0,
            frame_time: 0,
            position: [0.; 2],
            screen_right: None,
            scale: [1.; 2],
            angle: 0.,
            facing: 1,
            vfacing: 1,
            priority: 0,
            ontop: false,
            blend: None,
            palette,
            velocity: [0.; 2],
            acceleration: [0.; 2],
            anchor: ExplodAnchor::Owner,
            offset: [0.; 2],
            direction: 1,
            bindtime: 1,
            removetime: -2,
            ignore_pause: true,
            pause_move: [0; 2],
            advanced: true,
            remove_on_hit: false,
        }
    }
    fn target(&self) -> Option<usize> {
        match self.anchor {
            ExplodAnchor::Owner => Some(self.entity),
            ExplodAnchor::Enemy => Some(1 - self.owner),
            _ => None,
        }
    }
    /// Return the world-space pose and scale that project to a fixed screen
    /// position. Both renderers then use the same normal sprite ordering.
    pub fn draw_transform(
        &self,
        width: f32,
        ground: f32,
        camera: crate::stage_scene::Camera,
    ) -> ((f32, f32), f32) {
        let [x, y] = self.position.map(|v| v as f32);
        let Some(right) = self.screen_right else {
            return ((x, y), 1.);
        };
        let inv = 1. / camera.zoom.clamp(0.25, 4.);
        let edge = if right { width * 0.5 } else { -width * 0.5 };
        (
            (camera.x + (x + edge) * inv, camera.y + (y - ground) * inv),
            inv,
        )
    }
    fn relocate(&mut self, origin: [f64; 2]) {
        self.position = std::array::from_fn(|axis| bounded(origin[axis] + self.offset[axis]));
    }
    fn matching(&self, owner: usize, id: i32) -> bool {
        self.entity == owner && (id == -1 || self.id == id)
    }
}
fn advance_explods(
    effects: &mut Vec<Explod>,
    programs: &[Arc<RuntimeProgram>; 2],
    paused: [bool; 2],
    common: &BTreeMap<i32, Animation>,
    active: Option<usize>,
) {
    effects.retain_mut(|effect| {
        effect.advanced = false;
        if active
            .is_some_and(|k| effect.pause_move[k] >= 0 && effect.age >= effect.pause_move[k] as u64)
            || (effect.entity < 2 && paused[effect.owner] && !effect.ignore_pause)
        {
            return true;
        }
        effect.advanced = true;
        effect.age = effect.age.saturating_add(1);
        effect.frame_time = effect.frame_time.saturating_add(1);
        let expired = match effect.removetime {
            -1 => false,
            n if n >= 0 => effect.age >= n.max(1) as u64,
            _ => (if effect.common {
                common.get(&effect.action)
            } else {
                programs[effect.owner].action(effect.action)
            })
            .is_none_or(|a| {
                a.finite_duration()
                    .is_some_and(|duration| effect.frame_time >= duration.max(1))
            }),
        };
        if expired {
            return false;
        }
        for axis in 0..2 {
            if effect.bindtime == 0 || effect.target().is_none() {
                effect.position[axis] = bounded(effect.position[axis] + effect.velocity[axis]);
            }
            effect.velocity[axis] = bounded(effect.velocity[axis] + effect.acceleration[axis]);
        }
        true
    });
}
fn execute_explod(
    plan: &ExplodPlan,
    modify: bool,
    p: &RuntimeProgram,
    e: &mut Evaluator,
    c: &mut LiveContext<'_>,
    owner: usize,
) -> Result<()> {
    if c.initializing {
        return Ok(());
    }
    // Evaluate every authored parameter once before mutating the pool.
    let mut num = |param: Option<Param>| -> Result<Option<f64>> {
        param
            .map(|id| {
                p.params
                    .eval(id, e, c, owner as u32)
                    .and_then(|v| v.number())
            })
            .transpose()
    };
    let id = num(plan.id)?.unwrap_or(if modify { -1. } else { 0. }) as i32;
    let action = num(plan.action)?.map(|v| v as i32);
    let action = if modify { None } else { action };
    let angle = num(plan.angle)?;
    let facing = num(plan.facing)?.map(|v| if v < 0. { -1 } else { 1 });
    let vfacing = num(plan.vfacing)?.map(|v| if v < 0. { -1 } else { 1 });
    let bind = num(plan.bindtime)?.map(|v| (v as i32).max(-1));
    let remove = num(plan.removetime)?.map(|v| (v as i32).max(-2));
    let priority = num(plan.priority)?.map(|v| v as i32);
    let top = num(plan.ontop)?.map(|v| v != 0.);
    let ignore = num(plan.ignore_pause)?.map(|v| v != 0.);
    let onhit = num(plan.remove_on_hit)?.map(|v| v != 0.);
    let ownpal = num(plan.ownpal)?.map_or(plan.common, |v| v != 0.);
    let remappal = if ownpal && !modify && !plan.common {
        let group = num(plan.remappal[0])?.unwrap_or(-1.) as i32;
        let number = num(plan.remappal[1])?.unwrap_or(0.) as i32;
        // -1 snapshots the selected character palette. Do not wrap invalid IDs.
        match (u16::try_from(group), u16::try_from(number)) {
            (Ok(g), Ok(n)) => Some(crate::sprite_file::Id(g, n)),
            _ => None,
        }
    } else {
        None
    };
    let pause_move =
        [num(plan.pause_move[0])?, num(plan.pause_move[1])?].map(|v| v.map(|x| (x as i32).max(-2)));
    let supermove = num(plan.supermove)?.is_some_and(|v| v != 0.);
    let mut vec = |pair: [Option<Param>; 2]| -> Result<[Option<f64>; 2]> {
        Ok([num(pair[0])?, num(pair[1])?])
    };
    let pos = vec(plan.pos)?;
    let vel = vec(plan.vel)?;
    let accel = vec(plan.accel)?;
    let scale = vec(plan.scale)?;
    let alpha = vec(plan.alpha)?;
    let random = vec(plan.random)?;
    let root = c.actors.root(owner);
    let blend = if let Some(StageBlend::Add(src, dst)) = plan.blend {
        Some(StageBlend::Add(
            alpha[0].map_or(src, |v| v.clamp(0., 256.) as u16),
            alpha[1].map_or(dst, |v| v.clamp(0., 256.) as u16),
        ))
    } else {
        plan.blend
    };
    if let Some(action) = action {
        if plan.common {
            if !c.common_effects.contains_key(&action) {
                return Ok(());
            }
        } else {
            animation_offset(&c.programs[root], action, 1)?;
        }
    }
    let mut update = |effect: &mut Explod| {
        if let Some(action) = action {
            if !modify || effect.action != action {
                effect.action = action;
                effect.frame_time = 0;
            }
        }
        let reposition = !modify || plan.anchor.is_some();
        if let Some(anchor) = plan.anchor {
            effect.anchor = anchor;
        }
        if reposition {
            effect.direction = effect
                .target()
                .and_then(|i| c.actors.get(i))
                .map_or(1, |a| a.facing);
            // Resolve front/back once, not every time the owner turns.
            let facing_at_spawn = c.actors[owner].facing;
            effect.screen_right = match effect.anchor {
                ExplodAnchor::Back => {
                    effect.direction = facing_at_spawn;
                    Some(facing_at_spawn < 0)
                }
                ExplodAnchor::Front => Some(facing_at_spawn > 0),
                ExplodAnchor::Left => Some(false),
                ExplodAnchor::Right => Some(true),
                _ => None,
            };
            effect.facing = effect.direction * facing.unwrap_or(1);
        }
        if let Some(v) = angle {
            effect.angle = v.rem_euclid(360.);
        }
        if reposition && let Some(v) = vfacing {
            effect.vfacing = v;
        }
        for axis in 0..2 {
            let factor = c.scales[root]
                * if axis == 0 {
                    f64::from(effect.direction)
                } else {
                    1.
                };
            if reposition {
                if let Some(v) = pos[axis] {
                    effect.offset[axis] = bounded(v * factor);
                }
                if let Some(v) = random[axis] {
                    let range = v.clamp(0., 100_000.) as u32;
                    let delta = if range == 0 {
                        0
                    } else {
                        e.random_below(range + 1) as i32 - ((range + 1) / 2) as i32
                    };
                    effect.offset[axis] =
                        bounded(effect.offset[axis] + f64::from(delta) * c.scales[root]);
                }
                if let Some(v) = vel[axis] {
                    effect.velocity[axis] = bounded(v * factor);
                }
                if let Some(v) = accel[axis] {
                    effect.acceleration[axis] = bounded(v * factor);
                }
            }
            if let Some(v) = scale[axis] {
                effect.scale[axis] = v.clamp(-32., 32.);
            }
        }
        if reposition {
            let origin = effect
                .target()
                .and_then(|i| {
                    c.actors
                        .get(i)
                        .map(|a| a.position.map(|v| v * c.scales[c.actors.root(i)]))
                })
                .unwrap_or([0.; 2]);
            effect.relocate(origin);
        }
        if let Some(v) = bind {
            effect.bindtime = v;
        }
        if let Some(v) = remove {
            effect.removetime = v;
        }
        if let Some(v) = priority {
            effect.priority = v;
        }
        if let Some(v) = top {
            effect.ontop = v;
        }
        if let Some(v) = ignore {
            effect.ignore_pause = v;
        }
        if supermove && pause_move[1].unwrap_or(0) == 0 {
            effect.pause_move[1] = -2;
        }
        for (k, value) in pause_move.into_iter().enumerate() {
            if k == 1 && supermove && value == Some(0) {
                continue;
            }
            if let Some(v) = value {
                effect.pause_move[k] = v;
            }
        }
        if let Some(v) = onhit {
            effect.remove_on_hit = v;
        }
        if blend.is_some() {
            effect.blend = blend;
        }
    };
    if modify {
        for effect in c
            .explods
            .iter_mut()
            .filter(|effect| effect.matching(owner, id))
        {
            update(effect);
        }
    } else if c.explods.len() < EXPLOD_LIMIT
        && c.explods
            .iter()
            .filter(|effect| effect.owner == root)
            .count()
            < EXPLOD_OWNER_LIMIT
    {
        let mut effect = Explod::new(root, owner, c.actors[owner].palette);
        effect.common = plan.common;
        effect.ownpal = ownpal;
        effect.remappal = remappal;
        if !plan.common {
            effect.mappings = c.actors[owner].mappings.fork(ownpal);
        }
        if p.modern_explods {
            effect.anchor = ExplodAnchor::World;
        }
        effect.id = id.max(0);
        update(&mut effect);
        c.explods.push(effect);
    }
    Ok(())
}
#[derive(Debug)]
struct PausePlan {
    super_pause: bool,
    time: Option<Param>,
    movetime: Option<Param>,
    pausebg: Option<Param>,
    endcmdbuftime: Option<Param>,
    anim: Option<(bool, Param)>,
    pos: [Option<Param>; 2],
    sound: Option<SoundRefPlan>,
    darken: Option<Param>,
    poweradd: Option<Param>,
    unhittable: Option<Param>,
    p2defmul: Option<Param>,
}
#[derive(Clone, Copy, Default)]
struct PauseSlot {
    remaining: u32,
    background: bool,
    end_buffer: u32,
    darken_owner: Option<usize>,
}
#[derive(Debug)]
struct PalettePlan {
    time: Option<Param>,
    add: [Option<Param>; 3],
    mul: [Option<Param>; 3],
    sinadd: [Option<Param>; 4],
    color: Option<Param>,
    invert: Option<Param>,
}
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct TimedPalette {
    remaining: i32,
    elapsed: u32,
    color: crate::stage_scene::ColorFx,
    wave: [i32; 3],
    period: u32,
}
impl TimedPalette {
    fn evaluate(
        plan: &PalettePlan,
        mut num: impl FnMut(Option<Param>, f64) -> Result<f64>,
    ) -> Result<Self> {
        let mut effect = Self::default();
        effect.remaining = (num(plan.time, 0.)? as i32).max(-1);
        effect.color.color = (num(plan.color, 256.)? as i32).clamp(0, 256);
        effect.color.invert = num(plan.invert, 0.)? != 0.;
        for n in 0..3 {
            effect.color.add[n] = (num(plan.add[n], 0.)? as i32).clamp(-65536, 65536);
            effect.color.mul[n] = (num(plan.mul[n], 256.)? as i32).clamp(-65536, 65536);
            effect.wave[n] = (num(plan.sinadd[n], 0.)? as i32).clamp(-65536, 65536);
        }
        effect.period = (num(plan.sinadd[3], 0.)? as i32).max(0) as u32;
        Ok(effect)
    }
    fn step(&mut self) {
        if self.remaining != 0 {
            self.elapsed = self.elapsed.saturating_add(1);
            if self.remaining > 0 {
                self.remaining -= 1;
            }
        }
    }
    fn sample(self) -> crate::stage_scene::ColorFx {
        if self.remaining == 0 {
            return Default::default();
        }
        let mut fx = self.color;
        if self.period != 0 {
            let wave = (std::f64::consts::TAU * f64::from(self.elapsed % self.period)
                / f64::from(self.period))
            .sin();
            for n in 0..3 {
                fx.add[n] = (f64::from(fx.add[n]) + wave * f64::from(self.wave[n])) as i32;
            }
        }
        fx
    }
}
#[derive(Default)]
struct Shake {
    remaining: u32,
    elapsed: u32,
    freq: f64,
    ampl: f64,
    phase: f64,
}
impl Shake {
    fn step(&mut self) {
        if self.remaining > 0 {
            self.remaining -= 1;
            self.elapsed = self.elapsed.saturating_add(1);
        }
    }
    fn offset(&self) -> f32 {
        if self.remaining == 0 {
            0.
        } else {
            (self.ampl
                * (self.phase + self.freq * f64::from(self.elapsed))
                    .to_radians()
                    .sin()) as f32
        }
    }
}
#[derive(Default)]
struct EnvironmentColor {
    remaining: i32,
    color: [u8; 3],
    under: bool,
}
impl EnvironmentColor {
    fn step(&mut self) {
        if self.remaining > 0 {
            self.remaining -= 1;
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct ScriptZoom {
    pub offset: [f32; 2],
    pub scale: f32,
    pub lag: f32,
}
#[derive(Default)]
struct PauseClock {
    background_fx: TimedPalette,
    all_fx: TimedPalette,
    shake: Shake,
    env: EnvironmentColor,
    zoom: Option<ScriptZoom>,
    slots: [PauseSlot; 2],
    active: Option<usize>,
    current: PauseSlot,
}
impl PauseClock {
    fn next(&self) -> Option<usize> {
        (0..2).rev().find(|&k| self.slots[k].remaining > 0)
    }
    fn begin(&mut self) {
        self.background_fx.step();
        self.all_fx.step();
        self.shake.step();
        self.env.step();
        self.zoom = None;
        self.active = self.next();
        self.current = PauseSlot::default();
        if let Some(k) = self.active {
            self.slots[k].remaining -= 1;
            self.current = self.slots[k];
        }
    }
    fn frozen(&self, actor: &Actor) -> bool {
        self.active.is_some_and(|k| actor.pause_move[k] == 0)
    }
}

#[derive(Debug)]
struct HelperPlan {
    ownpal: Option<Param>,
    remappal: [Option<Param>; 2],
    id: Option<Param>,
    state: Option<Param>,
    pos: [Option<Param>; 2],
    anchor: ExplodAnchor,
    facing: Option<Param>,
    scale: [Option<Param>; 2],
    keyctrl: Option<Param>,
    pause_move: [Option<Param>; 2],
}
#[derive(Debug)]
enum Op {
    Remap([Option<Param>; 2], [Option<Param>; 2]),
    Trans(StageBlend, [Option<Param>; 2]),
    Pause(Box<PausePlan>),
    PaletteFx(u8, Box<PalettePlan>),
    EnvShake([Option<Param>; 4]),
    EnvColor([Option<Param>; 3], Option<Param>, Option<Param>),
    Zoom([Option<Param>; 2], Option<Param>, Option<Param>),
    Helper(Box<HelperPlan>),
    DestroySelf(Option<Param>, Option<Param>),
    Bind(bool, Option<Param>, Option<Param>, [Option<Param>; 2]),
    AngleDraw(Option<Param>, [Option<Param>; 2]),
    Offset([Option<Param>; 2]),
    TargetBind(Option<Param>, Option<Param>, [Option<Param>; 2]),
    TargetState(Param, Option<Param>),
    TargetLifeAdd(Param, Option<Param>, Option<Param>, Option<Param>),
    TargetFacing(Param, Option<Param>),
    TargetVelocity(bool, Option<Param>, [Option<Param>; 2]),
    TargetDrop(Option<Param>),
    State(Param, Option<Param>, Option<Param>),
    SelfState(Param, Option<Param>, Option<Param>),
    Anim(Param, Option<Param>),
    Anim2(Param, Option<Param>),
    LifeAdd(Param, Option<Param>, Option<Param>),
    Ctrl(Param),
    Var(&'static str, Param, Param, bool, bool),
    VarRange(&'static str, Option<Param>, Option<Param>, Param),
    VarRandom(Param, [Option<Param>; 2]),
    Vector(bool, bool, [Option<Param>; 2]),
    Types([Option<char>; 3]),
    VelMul([Option<Param>; 2]),
    Gravity,
    HitDef(Box<HitPlan>),
    Explod(Box<ExplodPlan>, bool),
    Projectile(Box<ProjectilePlan>),
    RemoveExplod(Option<Param>),
    ExplodBindTime(Option<Param>, Param),
    SprPriority(Param),
    PlaySnd(Box<SoundPlan>),
    StopSnd(Param),
    HitFilter(bool, [Option<Attr>; 2], Option<Param>),
    HitVel([Option<Param>; 2]),
    HitFallSet(Option<Param>, [Option<Param>; 2]),
    HitFallVel,
    HitFallDamage,
    PosFreeze(Option<Param>),
    Width([Option<Param>; 2], [Option<Param>; 2]),
    PowerAdd(Param),
    MoveHitReset,
    AttackDist(Param),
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
const NO_STAND_GUARD: u16 = 512;
const NO_CROUCH_GUARD: u16 = 1024;
const NO_AIR_GUARD: u16 = 2048;
const UNGUARDABLE: u16 = 4096;
const INVISIBLE: u16 = 8192;
const NO_BG: u16 = 16384;
const NO_FG: u16 = 32768;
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
        "nostandguard" => NO_STAND_GUARD,
        "nocrouchguard" => NO_CROUCH_GUARD,
        "noairguard" => NO_AIR_GUARD,
        "unguardable" => UNGUARDABLE,
        "invisible" => INVISIBLE,
        "nobg" => NO_BG,
        "nofg" => NO_FG,
        _ => 0,
    }
}
#[derive(Debug)]
struct Controller {
    at: SectionRef,
    line: u32,
    op: Op,
    persistent: u32,
    ignore_pause: bool,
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
    attack_dist: f64,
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
            attack_dist: get("size.attack.dist", 160., 0., 100000.),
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
    local_width: f64,
    modern_explods: bool,
    super_target_defence_mul: f64,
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
            local_width: f64::from(scripts.local_width),
            modern_explods: scripts.modern_explods,
            super_target_defence_mul: scripts.super_target_defence_mul,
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
                    // The legacy parser accepts one component: set X, retain Y.
                    // A nested comma is part of the expression, not a new axis.
                    hit_pair(Some(raw), &mut p.params)?
                } else {
                    [None, None]
                };
                Ok(Entry {
                    types,
                    velocity,
                    facep2: get("facep2").map(|x| p.params.add(x)).transpose()?,
                    poweradd: get("poweradd").map(|x| p.params.add(x)).transpose()?,
                    sprpriority: get("sprpriority").map(|x| p.params.add(x)).transpose()?,
                    hit_persist: get("hitdefpersist").map(|x| p.params.add(x)).transpose()?,
                    contact_persist: get("movehitpersist").map(|x| p.params.add(x)).transpose()?,
                    count_persist: get("hitcountpersist")
                        .map(|x| p.params.add(x))
                        .transpose()?,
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
                    .map(|s| s.trim().parse::<i32>())
                    .transpose();
                let op = (|| -> Result<Op> {
                    let mut optional = |key| {
                        get(key)
                            .map(|x| p.params.controller_param(key, x))
                            .transpose()
                    };
                    Ok(match ty.as_str() {
                        "changestate" => Op::State(
                            optional("value")?.ok_or_else(|| err("Missing state value"))?,
                            optional("ctrl")?,
                            optional("anim")?,
                        ),
                        "selfstate" => Op::SelfState(
                            optional("value")?.ok_or_else(|| err("Missing state value"))?,
                            optional("ctrl")?,
                            optional("anim")?,
                        ),
                        "changeanim" => Op::Anim(
                            optional("value")?.ok_or_else(|| err("Missing animation value"))?,
                            optional("elem")?,
                        ),
                        "changeanim2" => Op::Anim2(
                            optional("value")?.ok_or_else(|| err("Missing animation value"))?,
                            optional("elem")?,
                        ),
                        "lifeadd" => Op::LifeAdd(
                            optional("value")?.ok_or_else(|| err("Missing life value"))?,
                            optional("kill")?,
                            optional("absolute")?,
                        ),
                        "ctrlset" => {
                            Op::Ctrl(optional("value")?.ok_or_else(|| err("Missing ctrl value"))?)
                        }
                        "varset" | "varadd" | "parentvarset" | "parentvaradd" => {
                            let add = ty.ends_with("add");
                            let parent = ty.starts_with("parent");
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
                                    parent,
                                ));
                            };
                            Op::Var(
                                bank,
                                index,
                                optional("value")?.ok_or_else(|| err("Missing variable value"))?,
                                add,
                                parent,
                            )
                        }
                        "varrandom" => {
                            let index =
                                optional("v")?.ok_or_else(|| err("Missing VarRandom index"))?;
                            Op::VarRandom(index, hit_pair(get("range"), &mut p.params)?)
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
                        "playsnd" => {
                            let reference = SoundRefPlan::parse(
                                get("value").ok_or_else(|| err("Missing PlaySnd value"))?,
                                false,
                                &mut p.params,
                            )?;
                            let mut optional = |key| get(key).map(|x| p.params.add(x)).transpose();
                            Op::PlaySnd(Box::new(SoundPlan {
                                reference,
                                channel: optional("channel")?,
                                legacy_volume: optional("volume")?,
                                volume: optional("volumescale")?,
                                absolute: get("abspan").is_some(),
                                pan: if get("abspan").is_some() {
                                    optional("abspan")?
                                } else {
                                    optional("pan")?
                                },
                                freq: optional("freqmul")?,
                                looped: optional("loop")?,
                                low_priority: optional("lowpriority")?,
                            }))
                        }
                        "stopsnd" => Op::StopSnd(
                            optional("channel")?.ok_or_else(|| err("Missing StopSnd channel"))?,
                        ),
                        "helper" => {
                            let anchor = match get("postype")
                                .unwrap_or("p1")
                                .trim()
                                .to_ascii_lowercase()
                                .as_str()
                            {
                                "p1" => ExplodAnchor::Owner,
                                "p2" => ExplodAnchor::Enemy,
                                "none" => ExplodAnchor::World,
                                _ => return Err(err("Helper edge postype unavailable")),
                            };
                            if get("helpertype")
                                .is_some_and(|v| v.trim().eq_ignore_ascii_case("player"))
                            {
                                return Err(err("Player-type Helper unavailable"));
                            }
                            Op::Helper(Box::new(HelperPlan {
                                id: optional("id")?,
                                state: optional("stateno")?,
                                facing: optional("facing")?,
                                scale: [optional("size.xscale")?, optional("size.yscale")?],
                                keyctrl: optional("keyctrl")?,
                                ownpal: optional("ownpal")?,
                                pause_move: [
                                    optional("pausemovetime")?,
                                    optional("supermovetime")?,
                                ],
                                remappal: hit_pair(get("remappal"), &mut p.params)?,
                                pos: hit_pair(get("pos"), &mut p.params)?,
                                anchor,
                            }))
                        }
                        "destroyself" => {
                            Op::DestroySelf(optional("recursive")?, optional("removeexplods")?)
                        }
                        "bindtoparent" | "bindtoroot" => Op::Bind(
                            ty == "bindtoroot",
                            optional("time")?,
                            optional("facing")?,
                            hit_pair(get("pos"), &mut p.params)?,
                        ),
                        "targetbind" => Op::TargetBind(
                            optional("time")?,
                            optional("id")?,
                            hit_pair(get("pos"), &mut p.params)?,
                        ),
                        "targetstate" => Op::TargetState(
                            optional("value")?.ok_or_else(|| err("Missing TargetState value"))?,
                            optional("id")?,
                        ),
                        "targetlifeadd" => Op::TargetLifeAdd(
                            optional("value")?.ok_or_else(|| err("Missing TargetLifeAdd value"))?,
                            optional("id")?,
                            optional("kill")?,
                            optional("absolute")?,
                        ),
                        "targetfacing" => Op::TargetFacing(
                            optional("value")?.ok_or_else(|| err("Missing TargetFacing value"))?,
                            optional("id")?,
                        ),
                        "targetvelset" | "targetveladd" => Op::TargetVelocity(
                            ty == "targetveladd",
                            optional("id")?,
                            [optional("x")?, optional("y")?],
                        ),
                        "targetdrop" => Op::TargetDrop(optional("excludeid")?),
                        "offset" => Op::Offset([optional("x")?, optional("y")?]),
                        "angledraw" => Op::AngleDraw(
                            optional("value")?,
                            hit_pair(get("scale"), &mut p.params)?,
                        ),
                        "projectile" => {
                            Op::Projectile(Box::new(ProjectilePlan::parse(get, &mut p.params)?))
                        }
                        "explod" | "modifyexplod" => Op::Explod(
                            Box::new(ExplodPlan::parse(get, &mut p.params, ty == "modifyexplod")?),
                            ty == "modifyexplod",
                        ),
                        "removeexplod" => Op::RemoveExplod(optional("id")?),
                        "explodbindtime" => Op::ExplodBindTime(
                            optional("id")?,
                            optional("time")?.ok_or_else(|| err("Missing ExplodBindTime time"))?,
                        ),
                        "sprpriority" => Op::SprPriority(
                            optional("value")?.ok_or_else(|| err("Missing SprPriority value"))?,
                        ),
                        "hitdef" => Op::HitDef(Box::new(HitPlan::parse(get, &mut p.params)?)),
                        "hitby" | "nothitby" => {
                            let attrs = [
                                get("value")
                                    .map(|x| {
                                        Attr::parse(x).ok_or_else(|| err("Invalid HitBy value"))
                                    })
                                    .transpose()?,
                                get("value2")
                                    .map(|x| {
                                        Attr::parse(x).ok_or_else(|| err("Invalid HitBy value2"))
                                    })
                                    .transpose()?,
                            ];
                            if attrs.iter().all(Option::is_none) {
                                return Err(err("Missing HitBy value"));
                            }
                            Op::HitFilter(ty == "hitby", attrs, optional("time")?)
                        }
                        "hitvelset" => Op::HitVel([optional("x")?, optional("y")?]),
                        "hitfallset" => Op::HitFallSet(
                            optional("value")?,
                            [optional("xvel")?, optional("yvel")?],
                        ),
                        "hitfallvel" => Op::HitFallVel,
                        "hitfalldamage" => Op::HitFallDamage,
                        "posfreeze" => Op::PosFreeze(optional("value")?),
                        "width" => {
                            let (edge, player) = (get("edge"), get("player"));
                            if edge.is_none() && player.is_none() {
                                let widths = hit_pair(get("value"), &mut p.params)?;
                                Op::Width(widths, widths)
                            } else {
                                Op::Width(
                                    hit_pair(edge, &mut p.params)?,
                                    hit_pair(player, &mut p.params)?,
                                )
                            }
                        }
                        "remappal" => Op::Remap(
                            hit_pair(get("source"), &mut p.params)?,
                            hit_pair(get("dest"), &mut p.params)?,
                        ),
                        "trans" => {
                            let mode = match get("trans")
                                .unwrap_or("none")
                                .trim()
                                .to_ascii_lowercase()
                                .as_str()
                            {
                                "sub" => StageBlend::Sub,
                                "none" => StageBlend::Normal,
                                "add" | "addalpha" => StageBlend::Add(256, 256),
                                "add1" => StageBlend::Add(256, 128),
                                _ => return Err(err("Unsupported Trans mode")),
                            };
                            Op::Trans(mode, hit_pair(get("alpha"), &mut p.params)?)
                        }
                        "palfx" | "bgpalfx" | "allpalfx" => Op::PaletteFx(
                            match ty.as_str() {
                                "bgpalfx" => 1,
                                "allpalfx" => 2,
                                _ => 0,
                            },
                            Box::new(PalettePlan {
                                time: optional("time")?,
                                color: optional("color")?,
                                invert: optional("invertall")?,
                                add: tuple_params(get("add"), &mut p.params)?,
                                mul: tuple_params(get("mul"), &mut p.params)?,
                                sinadd: tuple_params(get("sinadd"), &mut p.params)?,
                            }),
                        ),
                        "envshake" => Op::EnvShake([
                            optional("time")?,
                            optional("freq")?,
                            optional("ampl")?,
                            optional("phase")?,
                        ]),
                        "envcolor" => {
                            let time = optional("time")?;
                            let under = optional("under")?;
                            Op::EnvColor(tuple_params(get("value"), &mut p.params)?, time, under)
                        }
                        "zoom" => {
                            let scale = optional("scale")?;
                            let lag = optional("lag")?;
                            Op::Zoom(hit_pair(get("pos"), &mut p.params)?, scale, lag)
                        }
                        "pause" | "superpause" => {
                            let super_pause = ty == "superpause";
                            let time = optional("time")?;
                            let movetime = optional("movetime")?;
                            let pausebg = optional("pausebg")?;
                            let endcmdbuftime = optional("endcmdbuftime")?;
                            let darken = optional("darken")?;
                            let poweradd = optional("poweradd")?;
                            let unhittable = optional("unhittable")?;
                            let p2defmul = optional("p2defmul")?;
                            let anim = if super_pause {
                                let raw = get("anim").unwrap_or("F100").trim();
                                let (common, value) = match raw.as_bytes().first() {
                                    Some(b'S' | b's') => (false, &raw[1..]),
                                    Some(b'F' | b'f') => (true, &raw[1..]),
                                    _ => (true, raw),
                                };
                                Some((common, p.params.add(value)?))
                            } else {
                                None
                            };
                            let pos = hit_pair(get("pos"), &mut p.params)?;
                            let sound = if super_pause {
                                get("sound")
                                    .map(|raw| {
                                        if pair(raw).is_none() {
                                            SoundRefPlan::parse(
                                                &format!("{raw},0"),
                                                true,
                                                &mut p.params,
                                            )
                                        } else {
                                            SoundRefPlan::parse(raw, true, &mut p.params)
                                        }
                                    })
                                    .transpose()?
                            } else {
                                None
                            };
                            Op::Pause(Box::new(PausePlan {
                                super_pause,
                                time,
                                movetime,
                                pausebg,
                                endcmdbuftime,
                                anim,
                                pos,
                                sound,
                                darken,
                                poweradd,
                                unhittable,
                                p2defmul,
                            }))
                        }
                        "poweradd" => Op::PowerAdd(
                            optional("value")?.ok_or_else(|| err("Missing power value"))?,
                        ),
                        "movehitreset" => Op::MoveHitReset,
                        "attackdist" => Op::AttackDist(
                            optional("value")?.ok_or_else(|| err("Missing attack distance"))?,
                        ),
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
                        (
                            op,
                            if n < 0 {
                                1
                            } else {
                                match value.unwrap_or(1) {
                                    i if i <= 0 => 0,
                                    i @ 1..=128 => i as u32,
                                    _ => 1,
                                }
                            },
                        )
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
                    ignore_pause: get("ignorehitpause")
                        .and_then(|s| s.trim().parse::<i32>().ok())
                        .is_some_and(|n| n != 0),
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
                Op::Anim(param, _)
                | Op::State(_, _, Some(param))
                | Op::SelfState(_, _, Some(param)) => add(param),
                _ => {}
            }
        }
    }
    /// Literal ChangeAnim2 references in the state owner's AIR, ordered with
    /// ordinary throw reactions first. The receiver supplies the SFF, not
    /// this program. This is only a bounded asset prefetch hint.
    pub fn foreign_action_ids(&self) -> Vec<i32> {
        let mut actions = Vec::new();
        let mut seen = BTreeSet::new();
        for pass in 0..3 {
            for (&id, state) in &self.states {
                let hit = state.entry.as_ref().is_ok_and(|e| e.types[1] == Some('h'));
                let priority = if hit && (800..1000).contains(&id) {
                    0
                } else if hit {
                    1
                } else {
                    2
                };
                if priority != pass {
                    continue;
                }
                for &controller in &state.controllers {
                    if let Op::Anim2(param, _) = self.controllers[controller].op {
                        for action in self.params.programs[param as usize].static_integer_choices()
                        {
                            if self.actions.contains_key(&action) && seen.insert(action) {
                                actions.push(action);
                                if actions.len() == 96 {
                                    return actions;
                                }
                            }
                        }
                    }
                }
            }
        }
        actions
    }
    pub fn effect_actions(&self, state_id: i32, common: bool) -> Vec<i32> {
        let mut actions = Vec::new();
        let mut seen = BTreeSet::new();
        let Some(state) = self.states.get(&state_id) else {
            return actions;
        };
        for &index in &state.controllers {
            if !common && let Op::Projectile(plan) = &self.controllers[index].op {
                for param in [
                    Some(plan.action),
                    plan.hit_action,
                    plan.cancel_action,
                    plan.remove_action,
                ]
                .into_iter()
                .flatten()
                {
                    for action in self.params.programs[param as usize].static_integer_choices() {
                        if self.actions.contains_key(&action) && seen.insert(action) {
                            actions.push(action);
                            if actions.len() == 64 {
                                return actions;
                            }
                        }
                    }
                }
                continue;
            }
            let reference = match &self.controllers[index].op {
                Op::Explod(plan, false) => plan.action.map(|id| (plan.common, id)),
                Op::Projectile(plan) => Some((false, plan.action)),
                Op::Pause(plan) => plan.anim,
                _ => None,
            };
            if let Some((source, param)) = reference
                && source == common
            {
                for action in self.params.programs[param as usize].static_integer_choices() {
                    if (common || self.actions.contains_key(&action)) && seen.insert(action) {
                        actions.push(action);
                        if actions.len() == 64 {
                            return actions;
                        }
                    }
                }
            }
        }
        actions
    }
    pub fn startup_effect_actions(&self) -> Vec<i32> {
        // Intro effects, then idle particles. They can spawn on the first tick.
        let mut states = vec![190, 191, 192, 193, 194, 195, 5900, 0, -2, -3];
        let mut cursor = 0;
        let mut result = Vec::new();
        let mut seen = BTreeSet::new();
        while cursor < states.len() && cursor < 40 {
            let state = states[cursor];
            cursor += 1;
            for action in self.effect_actions(state, false) {
                if seen.insert(action) {
                    result.push(action);
                }
            }
            if let Some(state) = self.states.get(&state) {
                for &i in &state.controllers {
                    if let Op::Helper(plan) = &self.controllers[i].op
                        && let Some(param) = plan.state
                    {
                        for n in self.params.programs[param as usize].static_integer_choices() {
                            if states.len() < 40 && !states.contains(&n) {
                                states.push(n);
                            }
                        }
                    }
                }
            }
        }
        result
    }
    pub fn special_effect_actions(&self) -> Vec<i32> {
        let mut seen = BTreeSet::new();
        self.states
            .keys()
            .filter(|&&n| (1000..3000).contains(&n))
            .flat_map(|&n| self.effect_actions(n, false))
            .filter(|id| seen.insert(*id))
            .take(128)
            .collect()
    }
    pub fn common_effect_actions(&self) -> Vec<i32> {
        let mut seen = BTreeSet::new();
        self.states
            .keys()
            .flat_map(|&n| self.effect_actions(n, true))
            .filter(|id| seen.insert(*id))
            .take(128)
            .collect()
    }
    /// Literal spark choices can be warmed with the existing bounded sprite cache.
    pub fn spark_actions(&self, common: bool) -> Vec<i32> {
        let mut seen = BTreeSet::new();
        let mut result = Vec::new();
        for controller in &self.controllers {
            if let Some(plan) = match &controller.op {
                Op::HitDef(plan) => Some(plan.as_ref()),
                Op::Projectile(plan) => plan.hit.as_ref(),
                _ => None,
            } {
                for (k, reference) in plan.sparks.iter().enumerate() {
                    if let Some((kind, param)) = reference
                        && *kind == common
                    {
                        for mut id in self.params.programs[*param as usize].static_integer_choices()
                        {
                            if id == -2 {
                                id = constant(
                                    self,
                                    ["data.sparkno", "data.guard.sparkno"][k],
                                    [2, 40][k],
                                );
                            }
                            if id >= 0 && seen.insert(id) {
                                result.push(id);
                            }
                            if result.len() >= 128 {
                                return result;
                            }
                        }
                    }
                }
            }
        }
        result
    }
    pub fn action_ids(&self) -> impl Iterator<Item = i32> + '_ {
        const COMMON: &[i32] = &[
            0, 5, 6, 10, 11, 12, 20, 21, 40, 41, 42, 43, 44, 45, 46, 47, 48, 50, 51, 52, 53, 100,
            105, 120, 130, 200, 210, 220, 230, 240, 250, 400, 410, 420, 430, 440, 450, 600, 610,
            620, 630, 640, 650, 190, 191, 192, 193, 194, 195,
        ];
        let mut priority = Vec::new();
        let mut seen = BTreeSet::new();
        // Reserve the first few attempts for short hit effects; they otherwise
        // often end before an on-demand decode can complete.
        for id in self
            .spark_actions(false)
            .into_iter()
            .filter(|id| self.actions.contains_key(id))
            .take(8)
        {
            if seen.insert(id) {
                priority.push(id);
            }
        }
        for &id in COMMON {
            if self.actions.contains_key(&id) && seen.insert(id) {
                priority.push(id);
            }
            self.action_references(id, &mut priority, &mut seen);
            if let Some(state) = self.states.get(&id) {
                for &controller in &state.controllers {
                    if let Op::Explod(plan, _) = &self.controllers[controller].op
                        && !plan.common
                        && let Some(param) = plan.action
                    {
                        for action in self.params.programs[param as usize].static_integer_choices()
                        {
                            if self.actions.contains_key(&action) && seen.insert(action) {
                                priority.push(action);
                            }
                        }
                    }
                }
            }
        }
        // A short bounded reservation for state-defined visual helpers.
        // Prefer -2/intro/idle spawns rather than decoding every special.
        let mut helper_states = BTreeSet::new();
        let mut pending: Vec<i32> = vec![-2, -1, 0, 190, 191, 192, 193, 194];
        let max = priority.len().saturating_add(12);
        let mut cursor = 0;
        while cursor < pending.len() && cursor < 32 && priority.len() < max {
            let state_id = pending[cursor];
            cursor += 1;
            let Some(state) = self.states.get(&state_id) else {
                continue;
            };
            for &id in &state.controllers {
                if let Op::Helper(plan) = &self.controllers[id].op
                    && let Some(param) = plan.state
                {
                    for n in self.params.programs[param as usize].static_integer_choices() {
                        if helper_states.insert(n) && pending.len() < 32 {
                            pending.push(n);
                            self.action_references(n, &mut priority, &mut seen);
                        }
                    }
                }
                if priority.len() >= max {
                    break;
                }
            }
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
        for controller in &self.controllers {
            if let Op::Explod(plan, _) = &controller.op
                && !plan.common
                && let Some(param) = plan.action
            {
                for id in self.params.programs[param as usize].static_integer_choices() {
                    if self.actions.contains_key(&id) && seen.insert(id) {
                        priority.push(id);
                    }
                }
            }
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
    /// Program providing the current positive StateDef.
    pub state_owner: usize,
    /// AIR timeline owner; sprite artwork always belongs to the actor.
    pub anim_owner: usize,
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
    // Independent world-direction recoil; never overwrites Vel X.
    corner_recoil: f64,
    pub facing: i8,
    pub vars: Variables,
    pub life: i32,
    pub power: i32,
    pub life_max: i32,
    pub power_max: i32,
    pub palette: u16,
    pub sprpriority: i32,
    palette_fx: TimedPalette,
    pub mappings: PaletteMap,
    pub draw_blend: Option<StageBlend>,
    pub draw_angle: f64,
    pub draw_offset: [f64; 2],
    pub draw_scale: [f64; 2],
    pub push: bool,
    pub screen_bound: bool,
    pub move_camera: [bool; 2],
    pub combat: Combat,
    target: Option<TargetLink>,
    idle_action: i32,
    idle_recovery_pending: bool,
    turned: bool,
    state_epoch: u64,
    display_elapsed: u64,
    pending_entry: bool,
    movement_flags: u16,
    airjumps: u32,
    pos_freeze: bool,
    width_edge: [f64; 2],
    width_player: [f64; 2],
    pause_move: [u32; 2],
    nohit_time: u32,
    super_damage_scale: f64,
}
fn int(n: u64) -> Value {
    Value::Int(n.min(i32::MAX as u64) as i32)
}
fn step_corner_recoil(a: &mut Actor, scale: f64) {
    if a.corner_recoil != 0. {
        a.position[0] = bounded(a.position[0] + a.corner_recoil);
        a.corner_recoil *= 0.7;
        if a.corner_recoil.abs() * scale < 1. {
            a.corner_recoil = 0.;
        }
    }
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
    pub fn palette_effect(&self) -> crate::stage_scene::ColorFx {
        self.palette_fx.sample()
    }
    fn new(p: &RuntimeProgram, position: [f64; 2], facing: i8, anim: i32, owner: usize) -> Self {
        let life_max = constant(p, "data.life", 1000).max(1);
        Self {
            state: 0,
            state_owner: owner,
            anim_owner: owner,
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
            corner_recoil: 0.,
            facing,
            vars: Variables::default(),
            life: life_max,
            power: 0,
            life_max,
            power_max: constant(p, "data.power", 3000).max(0),
            palette: 1,
            sprpriority: 0,
            palette_fx: TimedPalette::default(),
            mappings: PaletteMap::default(),
            draw_blend: None,
            draw_angle: 0.,
            draw_offset: [0.; 2],
            draw_scale: [1.; 2],
            push: true,
            screen_bound: true,
            move_camera: [true; 2],
            combat: Combat::default(),
            target: None,
            idle_action: anim,
            idle_recovery_pending: false,
            turned: false,
            state_epoch: 1,
            display_elapsed: 0,
            pending_entry: false,
            movement_flags: 0,
            airjumps: 0,
            pos_freeze: false,
            width_edge: [0.; 2],
            width_player: [0.; 2],
            pause_move: [0; 2],
            nohit_time: 0,
            super_damage_scale: 1.,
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
    pub fn visible(&self) -> bool {
        self.movement_flags & INVISIBLE == 0
    }
    pub fn render_elapsed(&self) -> u64 {
        self.display_elapsed
    }
    fn animation(&mut self, id: i32, elapsed: u64, owner: usize) {
        // Any authored animation selection wins over compatibility recovery.
        self.idle_recovery_pending = false;
        self.anim = id;
        self.anim_owner = owner;
        self.anim_elapsed = elapsed;
        self.display_elapsed = elapsed;
    }
}
#[derive(Debug, Clone, Copy)]
struct Binding {
    target: usize,
    time: i32,
    facing: i32,
    pos: [f64; 2],
}
/// One accepted direct opponent contact per fighter in the two-root runtime.
#[derive(Debug, Clone, Copy)]
struct TargetLink {
    entity: usize,
    hit_id: i32,
    bind_time: i32,
    offset: [f64; 2],
}
impl TargetLink {
    fn matches(self, id: i32) -> bool {
        id == -1 || self.hit_id == id
    }
}
pub struct Helper {
    pub actor: Actor,
    pub root: usize,
    pub parent: usize,
    pub id: i32,
    pub scale: [f64; 2],
    keyctrl: bool,
    binding: Option<Binding>,
    dead: bool,
    eval: Option<Evaluator>,
    persistence: [Vec<Persistence>; 2],
}
struct Entities<'a> {
    roots: &'a mut [Actor; 2],
    helpers: &'a mut BTreeMap<usize, Helper>,
    next: &'a mut usize,
}
impl Entities<'_> {
    fn root(&self, i: usize) -> usize {
        if i < 2 { i } else { self.helpers[&i].root }
    }
    fn get(&self, i: usize) -> Option<&Actor> {
        if i < 2 {
            self.roots.get(i)
        } else {
            self.helpers.get(&i).filter(|h| !h.dead).map(|h| &h.actor)
        }
    }
    fn get_mut(&mut self, i: usize) -> Option<&mut Actor> {
        if i < 2 {
            self.roots.get_mut(i)
        } else {
            self.helpers
                .get_mut(&i)
                .filter(|h| !h.dead)
                .map(|h| &mut h.actor)
        }
    }
    fn dead(&self, i: usize) -> bool {
        i >= 2 && self.helpers.get(&i).is_none_or(|h| h.dead)
    }
    fn helper_count(&self, root: usize, id: i32) -> i32 {
        self.helpers
            .values()
            .filter(|h| !h.dead && h.root == root && (id == 0 || h.id == id))
            .count() as i32
    }
    fn target(&self, i: usize, id: i32) -> Option<usize> {
        let link = self.get(i)?.target?;
        (link.matches(id) && self.get(link.entity).is_some_and(|a| a.move_type == 'h'))
            .then_some(link.entity)
    }
    fn bind(&mut self, i: usize) {
        let Some(b) = self.helpers.get(&i).and_then(|h| h.binding) else {
            return;
        };
        if b.time == 0 {
            return;
        }
        let Some(target) = self.get(b.target) else {
            self.helpers.get_mut(&i).unwrap().binding = None;
            return;
        };
        let (pos, f) = (target.position, target.facing);
        let actor = &mut self[i];
        actor.position = [
            bounded(pos[0] + b.pos[0] * f64::from(f)),
            bounded(pos[1] + b.pos[1]),
        ];
        if b.facing != 0 {
            actor.face(if b.facing > 0 { f } else { -f });
        }
    }
}
impl std::ops::Index<usize> for Entities<'_> {
    type Output = Actor;
    fn index(&self, i: usize) -> &Actor {
        if i < 2 {
            &self.roots[i]
        } else {
            &self.helpers[&i].actor
        }
    }
}
impl std::ops::IndexMut<usize> for Entities<'_> {
    fn index_mut(&mut self, i: usize) -> &mut Actor {
        if i < 2 {
            &mut self.roots[i]
        } else {
            &mut self.helpers.get_mut(&i).expect("live helper").actor
        }
    }
}
struct LiveContext<'a> {
    actors: Entities<'a>,
    programs: &'a [Arc<RuntimeProgram>; 2],
    commands: [Option<&'a CommandState>; 2],
    scales: [f64; 2],
    audio_view: (f64, f64),
    camera_center: f64,
    edge_bounds: (f64, f64),
    sound_events: &'a mut Vec<SoundEvent>,
    explods: &'a mut Vec<Explod>,
    projectiles: &'a mut Vec<ProjectileVisual>,
    common_effects: &'a BTreeMap<i32, Animation>,
    pause: &'a mut PauseClock,
    hit_sparks: &'a mut Vec<HitSpark>,
    tick: u64,
    initializing: bool,
    round_state: i32,
}
fn queue_sound(events: &mut Vec<SoundEvent>, event: SoundEvent) {
    // Preserve scheduler order, including global stops and simultaneous contacts.
    if events.len() < 128 {
        events.push(event);
    }
}
fn character_volume(program: &RuntimeProgram) -> f64 {
    program
        .triggers
        .constants
        .get("data.volumescale")
        .and_then(|v| v.number().ok())
        .unwrap_or(100.)
        .max(0.)
        / 100.
}
impl Context for LiveContext<'_> {
    fn query(&mut self, entity: u32, name: &str, args: &[Value]) -> Result<Value> {
        let i = entity as usize;
        let a = self
            .actors
            .get(i)
            .ok_or_else(|| err("Entity unavailable"))?;
        let root = self.actors.root(i);
        let enemy = 1 - root;
        let b = &self.actors[enemy];
        let p = &self.programs[root];
        let action = self.programs[a.anim_owner].actions.get(&a.anim);
        if name == "hitdefattr" && a.combat.enabled {
            let mut text = Vec::new();
            for arg in args {
                if let Value::Text(v) = arg {
                    text.push(v.as_ref())
                } else {
                    return Err(err("Invalid hit attribute"));
                }
            }
            let mask = Attr::parse(&text.join(",")).ok_or_else(|| err("Invalid hit attribute"))?;
            return Ok(Value::Int(i32::from(
                a.move_type == 'a' && a.combat.attack.is_some_and(|h| mask.matches(h.attr)),
            )));
        }
        if args.len() == 1 {
            let arg = &args[0];
            return match name {
                "var" | "fvar" | "sysvar" | "sysfvar" => a.vars.read(name, arg.integer()?),
                // These legacy conversion triggers express a reference-resolution
                // distance in the character's authored coordinate system.
                "const240p" | "const480p" | "const720p" => {
                    let reference_width = match name {
                        "const240p" => 320.,
                        "const480p" => 640.,
                        _ => 1280.,
                    };
                    Ok(Value::Float(
                        arg.number()? * p.local_width / reference_width,
                    ))
                }
                "gethitvar" if a.combat.enabled => {
                    let Value::Text(k) = arg else {
                        return Err(err("Expected GetHitVar field"));
                    };
                    let h = a.combat.incoming;
                    Ok(match k.as_ref() {
                        "damage" => Value::Int(h.damage),
                        "xvel" => Value::Float(h.velocity[0]),
                        "yvel" => Value::Float(h.velocity[1]),
                        "yaccel" => Value::Float(h.yaccel),
                        "hitshaketime" => int(h.shake.into()),
                        "hittime" => Value::Int(h.time),
                        "slidetime" => int(h.slide.into()),
                        "ctrltime" => {
                            if h.guarded {
                                int(h.ctrl_time.into())
                            } else {
                                Value::Int(h.time.max(0))
                            }
                        }
                        "animtype" => Value::Int(h.anim),
                        "groundtype" => Value::Int(h.ground_type),
                        "airtype" => Value::Int(h.air_type),
                        "fall" => Value::Int(h.fall as i32),
                        "fall.xvel" => Value::Float(h.fall_data.x.unwrap_or(-(f32::MAX as f64))),
                        "fall.yvel" => Value::Float(h.fall_data.y),
                        "fall.recover" => Value::Int(h.fall_data.recover as i32),
                        "fall.recovertime" => int(h.fall_data.recovery_ticks.into()),
                        "fall.time" => int(h.fall_time.into()),
                        "fall.damage" => Value::Int(h.fall_data.damage),
                        "fall.kill" => Value::Int(h.fall_data.kill as i32),
                        "fallcount" => int(h.fall_count.into()),
                        "recovertime" => int(h.down_remaining.into()),
                        "hitcount" => Value::Int(h.count),
                        "hitid" => Value::Int(h.id),
                        "guarded" => Value::Int(h.guarded as i32),
                        _ => return Err(err(format!("Unavailable GetHitVar: {k}"))),
                    })
                }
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
                            ((i < 2 || self.actors.helpers[&i].keyctrl)
                                && self.commands[root].is_some_and(|c| c.active(k)))
                                as i32,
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
                "animelemvalid" => {
                    let element = arg.integer()?;
                    Ok(Value::Int(i32::from(
                        element > 0 && action.is_some_and(|a| (element as usize) <= a.starts.len()),
                    )))
                }
                "animelemtime" => {
                    let element = arg.integer()?;
                    let action = action.ok_or_else(|| err("Animation unavailable"))?;
                    let start = element
                        .checked_sub(1)
                        .and_then(|n| usize::try_from(n).ok())
                        .and_then(|idx| action.starts.get(idx))
                        .copied();
                    // The legacy query returns bottom with a zero payload
                    // for an absent element. Numeric comparisons (including
                    // explicit AnimelemTime(n) = 0) use that zero. Keep
                    // unavailable animation and unrelated evaluator failures
                    // separate; do not mask them with a generic zero fallback.
                    let Some(start) = start else {
                        return Ok(Value::Int(0));
                    };
                    let t = action.timeline.trigger_tick(a.anim_elapsed);
                    Ok(Value::Int(
                        (t as i128 - start as i128).clamp(i32::MIN as i128, i32::MAX as i128)
                            as i32,
                    ))
                }
                "playeridexist" => Ok(Value::Int(
                    (arg.integer()? > 0 && self.actors.get((arg.integer()? - 1) as usize).is_some())
                        as i32,
                )),
                "numexplod" => {
                    let id = arg.integer()?;
                    Ok(Value::Int(
                        self.explods
                            .iter()
                            .filter(|effect| effect.matching(i, id))
                            .count() as i32,
                    ))
                }
                "numhelper" => Ok(Value::Int(self.actors.helper_count(root, arg.integer()?))),
                "ishelper" => Ok(Value::Int(
                    (i >= 2 && self.actors.helpers[&i].id == arg.integer()?) as i32,
                )),
                "numtarget" => Ok(Value::Int(
                    self.actors.target(i, arg.integer()?).is_some() as i32
                )),
                "numprojid" => {
                    let id = arg.integer()?.max(0);
                    Ok(Value::Int(
                        self.projectiles
                            .iter()
                            .filter(|x| x.owner == root && !x.dead && !x.removing && x.id == id)
                            .count() as i32,
                    ))
                }
                "projhit" | "projguarded" | "projcontact" | "projhittime" | "projguardedtime"
                | "projcontacttime" | "projcanceltime" => {
                    let id = arg.integer()?.max(0);
                    let time = self.actors[root]
                        .combat
                        .projectile_event
                        .filter(|event| {
                            (id == 0 || event.id == id)
                                && match name {
                                    "projhit" | "projhittime" => event.kind == 2,
                                    "projguarded" | "projguardedtime" => event.kind == 1,
                                    "projcanceltime" => event.kind == 3,
                                    _ => event.kind != 3,
                                }
                        })
                        .map_or(-1, |event| {
                            self.tick
                                .saturating_sub(event.tick)
                                .saturating_sub(1)
                                .min(i32::MAX as u64) as i32
                        });
                    Ok(Value::Int(if name.ends_with("time") {
                        time
                    } else {
                        i32::from(time == 0)
                    }))
                }
                _ => Err(err(format!("Unavailable live query: {name}"))),
            };
        }
        if !args.is_empty() {
            return Err(err(format!("Unavailable live query: {name}")));
        }
        let dx = (b.position[0] * self.scales[enemy] / self.scales[root] - a.position[0])
            * a.facing as f64;
        let dy = b.position[1] * self.scales[enemy] / self.scales[root] - a.position[1];
        let body_gap = || {
            // The subject's front edge is the reference even if the
            // opponent has crossed behind it. Overlapping bodies can have a
            // negative distance. Legacy queries use authored size constants,
            // choosing the air row from StateType rather than position.
            let ratio = self.scales[enemy] / self.scales[root];
            let front = p.physics.widths[usize::from(a.state_type == 'a')][1];
            let other_front = (a.position[0] - b.position[0] * ratio) * f64::from(b.facing) > 0.;
            let other_width = self.programs[enemy].physics.widths[usize::from(b.state_type == 'a')]
                [usize::from(other_front)];
            let edge =
                other_width * ratio * f64::from(b.facing) * if other_front { 1. } else { -1. };
            dx - front + edge * f64::from(a.facing)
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
            "pos x" => Value::Float(a.position[0] - self.camera_center / self.scales[root]),
            "pos y" => Value::Float(a.position[1]),
            "vel x" => Value::Float(a.velocity[0]),
            "vel y" => Value::Float(a.velocity[1]),
            "frontedgedist" | "backedgedist" | "frontedgebodydist" | "backedgebodydist" => {
                let front = name.starts_with("front");
                let dir = if front { a.facing } else { -a.facing };
                let edge = if dir > 0 {
                    self.edge_bounds.1
                } else {
                    self.edge_bounds.0
                };
                let distance = (edge / self.scales[root] - a.position[0]) * f64::from(dir);
                let width = if name.contains("body") {
                    a.width_edge[usize::from(!front)]
                        + match a.state_type {
                            'a' => 1.,
                            'l' => 2.,
                            _ => 0.,
                        } / self.scales[root]
                } else {
                    0.
                };
                Value::Float(distance - width)
            }
            "p2dist x" => Value::Float(dx),
            "p2dist y" | "p2bodydist y" => Value::Float(dy),
            "p2bodydist x" => Value::Float(body_gap()),
            "p2stateno" => Value::Int(b.state),
            "p2statetype" => Value::text(b.state_type.to_string()),
            "p2movetype" => Value::text(b.move_type.to_string()),
            "p2life" => Value::Int(b.life),
            "name" | "p1name" => Value::Name(p.character_name.clone()),
            "p2name" => Value::Name(self.programs[enemy].character_name.clone()),
            "p3name" | "p4name" => Value::Name(None),
            "authorname" => Value::Name(p.author_name.clone()),
            "teammode" => Value::text("single"),
            "numpartner" => Value::Int(0),
            "roundstate" => Value::Int(if self.initializing {
                0
            } else {
                self.round_state
            }),
            "teamside" => Value::Int(root as i32 + 1),
            "roundsexisted" => Value::Int(0),
            "palno" => Value::Int(i32::from(a.palette)),
            "roundno" | "numenemy" => Value::Int(1),
            "movecontact" => int(a.combat.contact.into()),
            "movehit" => int(if a.combat.guarded_contact {
                0
            } else {
                a.combat.contact
            }
            .into()),
            "moveguarded" => int(if a.combat.guarded_contact {
                a.combat.contact
            } else {
                0
            }
            .into()),
            "inguarddist" if a.combat.enabled => Value::Int(guard_distance(
                self.actors.roots,
                self.programs,
                self.scales,
                self.projectiles,
                self.actors.helpers,
                root,
            ) as i32),
            "hitcount" if a.combat.enabled => Value::Int(a.combat.count),
            "hitpausetime" => int(a.combat.pause.into()),
            "hitshakeover" if a.combat.enabled => Value::Int((a.combat.incoming.shake == 0) as i32),
            "hitover" if a.combat.enabled => Value::Int((a.combat.incoming.time < 0) as i32),
            "hitfall" if a.combat.enabled => Value::Int(a.combat.incoming.fall as i32),
            "canrecover" if a.combat.enabled => Value::Int(
                (a.combat.incoming.fall_data.recover
                    && a.combat.incoming.fall_time >= a.combat.incoming.fall_data.recovery_ticks)
                    as i32,
            ),
            "hitvel x" if a.combat.enabled => Value::Float(a.combat.incoming.velocity[0]),
            "hitvel y" if a.combat.enabled => Value::Float(a.combat.incoming.velocity[1]),
            "numexplod" => Value::Int(
                self.explods
                    .iter()
                    .filter(|effect| effect.entity == i)
                    .count() as i32,
            ),
            "ishelper" => Value::Int((i >= 2) as i32),
            "numhelper" => Value::Int(self.actors.helper_count(root, 0)),
            "rootdist x" | "rootdist y" | "parentdist x" | "parentdist y" => {
                let target = if name.starts_with("root") {
                    root
                } else {
                    self.actors
                        .helpers
                        .get(&i)
                        .map(|h| h.parent)
                        .ok_or_else(|| err("No parent"))?
                };
                let target = self
                    .actors
                    .get(target)
                    .ok_or_else(|| err("Binding target unavailable"))?;
                let axis = usize::from(name.ends_with('y'));
                Value::Float(
                    (target.position[axis] - a.position[axis])
                        * if axis == 0 { f64::from(a.facing) } else { 1. },
                )
            }
            "numtarget" => Value::Int(self.actors.target(i, -1).is_some() as i32),
            "numproj" => Value::Int(
                self.projectiles
                    .iter()
                    .filter(|x| x.owner == root && !x.dead && !x.removing)
                    .count() as i32,
            ),
            "ailevel" | "movereversed" | "inguarddist" => Value::Int(0),
            _ => return Err(err(format!("Unavailable live query: {name}"))),
        })
    }
    fn redirect(&mut self, entity: u32, selector: &str, index: Option<i32>) -> Result<u32> {
        let i = entity as usize;
        if self.actors.get(i).is_none() {
            return Err(err("Entity unavailable"));
        }
        let root = self.actors.root(i);
        let target = match (selector, index) {
            ("enemy" | "enemynear" | "p2", None | Some(0)) => Some(1 - root),
            ("root", None) => Some(root),
            ("target", id) => self.actors.target(i, id.unwrap_or(-1)),
            ("parent", None) => self.actors.helpers.get(&i).map(|h| h.parent),
            ("playerid", Some(id)) if id > 0 => Some((id - 1) as usize),
            ("helper", id) => self
                .actors
                .helpers
                .iter()
                .find(|(_, h)| {
                    !h.dead && h.root == root && (id.unwrap_or(0) <= 0 || h.id == id.unwrap_or(0))
                })
                .map(|(&id, _)| id),
            _ => None,
        };
        target
            .filter(|&id| self.actors.get(id).is_some())
            .map(|id| id as u32)
            .ok_or_else(|| err(format!("Unavailable live redirection: {selector}")))
    }
    fn missing_redirect_value(&self, selector: &str, error: &EvalError) -> Option<Value> {
        // MUGEN Trigger_RedirectFailed pushes bottom with zero payload;
        // numeric operators use that payload. This is not a fake Helper,
        // and the failed redirect body (including any writes) is not run.
        // Scope this correction to actual missing Helper reads.
        (selector == "helper" && error.0 == "Unavailable live redirection: helper")
            .then_some(Value::Int(0))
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
    request_state_owned(p, c, i, c.actors.root(i), id, ctrl, anim)
}
fn request_state_owned(
    p: &RuntimeProgram,
    c: &mut LiveContext<'_>,
    i: usize,
    owner: usize,
    id: i32,
    ctrl: Option<i32>,
    anim: Option<i32>,
) -> Result<()> {
    let root = c.actors.root(i);
    let entry = p
        .states
        .get(&id)
        .filter(|_| id >= 0)
        .ok_or_else(|| err(format!("Unknown state {id}")))?
        .entry
        .as_ref()
        .map_err(|e| err(e.clone()))?;
    if let Some(anim) = anim.filter(|x| *x != -1) {
        animation_offset(&c.programs[root], anim, 1)?;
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
        a.animation(v, 0, root);
    }
    a.previous = a.state;
    a.state = id;
    a.state_owner = owner;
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
) -> Result<Option<i32>> {
    let id = c.actors[i].state;
    if !c.actors[i].pending_entry || c.actors[i].combat.pause > 0 {
        return Ok(None);
    }
    c.actors[i].pending_entry = false;
    let root = c.actors.root(i);
    let entry = p
        .states
        .get(&id)
        .ok_or_else(|| err(format!("Unknown state {id}")))?
        .entry
        .as_ref()
        .map_err(|e| err(e.clone()))?;
    let val =
        |p: &RuntimeProgram, e: &mut Evaluator, c: &mut LiveContext<'_>, id: Option<Param>| {
            id.map(|id| p.params.eval(id, e, c, i as u32)).transpose()
        };
    e.begin_controller();
    if c.actors[i].combat.enabled {
        for (param, what) in [
            (entry.hit_persist, 0),
            (entry.contact_persist, 1),
            (entry.count_persist, 2),
        ] {
            if !val(p, e, c, param)?
                .map(|v| v.truth())
                .transpose()?
                .unwrap_or(false)
            {
                match what {
                    0 => {
                        c.actors[i].combat.attack = None;
                        c.actors[i].combat.guard_dist = None;
                    }
                    1 => {
                        c.actors[i].combat.contact = 0;
                        c.actors[i].combat.guarded_contact = false;
                    }
                    _ => c.actors[i].combat.count = 0,
                }
            }
        }
    }
    c.actors[i].types(entry.types);
    if let Some(v) = val(p, e, c, entry.sprpriority)? {
        c.actors[i].sprpriority = v.integer()?;
    }
    if id == 40 {
        c.actors[i].airjumps = 0;
    }
    if val(p, e, c, entry.facep2)?
        .map(|v| v.truth())
        .transpose()?
        .unwrap_or(false)
    {
        let delta = c.actors[1 - root].position[0] * c.scales[1 - root]
            - c.actors[i].position[0] * c.scales[root];
        if delta != 0. {
            c.actors[i].face(if delta > 0. { 1 } else { -1 });
        }
    }
    for axis in 0..2 {
        if let Some(v) = val(p, e, c, entry.velocity[axis])? {
            c.actors[i].velocity[axis] = bounded(v.number()?);
        }
    }
    let mut missing_action = None;
    if let Some(v) = val(p, e, c, entry.anim)? {
        let id = v.integer()?;
        if id != -1 {
            if animation_offset(&c.programs[root], id, 1).is_ok() {
                c.actors[i].animation(id, 0, root);
            } else {
                // Missing StateDef animation leaves the active AIR action
                // intact. Other entry fields and time=0 controllers still run.
                missing_action = Some(id);
            }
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
    Ok(missing_action)
}

// Proximity and permission are distinct: InGuardDist reports the attack
// zone even without any direction input. Guard readiness is resolved by the
// authored state or actual held back direction, then checked against HitDef.
fn guard_distance(
    actors: &[Actor; 2],
    programs: &[Arc<RuntimeProgram>; 2],
    scales: [f64; 2],
    projectiles: &[ProjectileVisual],
    helpers: &BTreeMap<usize, Helper>,
    defender: usize,
) -> bool {
    let i = 1 - defender;
    let a = &actors[i];
    let b = &actors[defender];
    let d = (b.position[0] * scales[defender] - a.position[0] * scales[i]) * f64::from(a.facing);
    if projectiles.iter().any(|x| {
        x.owner == i
            && !x.dead
            && !x.removing
            && x.hit.is_some()
            && x.hits_left > 0
            && (b.position[0] * scales[defender] - x.position[0]).abs() < x.guard_dist
    }) {
        return true;
    }
    if helpers.values().any(|h| {
        !h.dead
            && h.root == i
            && h.actor.move_type == 'a'
            && h.actor.life > 0
            && h.actor.combat.attack.is_some()
            && (b.position[0] * scales[defender] - h.actor.position[0] * scales[i]).abs()
                < h.actor
                    .combat
                    .guard_dist
                    .unwrap_or(programs[i].physics.attack_dist)
                    * scales[i]
    }) {
        return true;
    }
    a.move_type == 'a'
        && a.life > 0
        && d >= 0.
        && d < a
            .combat
            .guard_dist
            .unwrap_or(programs[i].physics.attack_dist)
            * scales[i]
}
fn guard_state(state: i32) -> bool {
    matches!(state, 120 | 130..=132 | 140 | 150..=155)
}
fn guard_allowed(a: &Actor, stance: char) -> bool {
    a.life > 0
        && match stance {
            's' => a.movement_flags & NO_STAND_GUARD == 0,
            'c' => a.movement_flags & NO_CROUCH_GUARD == 0,
            'a' => a.movement_flags & NO_AIR_GUARD == 0,
            _ => false,
        }
}
fn holding_back(a: &Actor, command: Option<&CommandState>) -> bool {
    a.movement_flags & NO_KEYS == 0
        && command.is_some_and(|c| {
            let input = c.input();
            input.x * a.facing < 0 && input.y >= 0
        })
}
/// Native input selects existing authored common states, never fabricated
/// motion or animation. A script may override that state in a special pass.
fn native_action(
    p: &RuntimeProgram,
    a: &Actor,
    command: Option<&CommandState>,
    in_guard_dist: bool,
) -> Option<(i32, bool)> {
    let flags = a.movement_flags;
    if flags & NO_KEYS != 0 {
        return None;
    }
    let input = command.map(|c| c.input()).unwrap_or_default();
    let up = input.y < 0;
    let down = input.y > 0;
    let lateral = input.x != 0;
    if a.combat.enabled {
        // The authored guard loop owns stance switches and release. After
        // CtrlSet in guard recovery, regular native input may interrupt it.
        if guard_state(a.state)
            && (!a.ctrl
                || matches!(a.state, 120 | 130..=132)
                || holding_back(a, command) && in_guard_dist)
        {
            return None;
        }
        if a.ctrl
            && a.move_type == 'i'
            && !guard_state(a.state)
            && in_guard_dist
            && holding_back(a, command)
            && guard_allowed(a, a.state_type)
            && p.states.get(&120).is_some_and(|s| s.entry.is_ok())
        {
            return Some((120, a.state_type != 'a' && a.state != 100));
        }
    }
    if a.ctrl && (!a.combat.enabled || a.life > 0) {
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
fn apply_life_add(a: &mut Actor, mut delta: f64, kill: bool, absolute: bool, defence: i32) {
    if !absolute {
        delta *= 100. / f64::from(defence.max(1)) * a.super_damage_scale;
    }
    if delta < 0. && delta > -1. {
        delta = -1.;
    }
    let before = a.life;
    let min = if kill || before == 0 { 0 } else { 1 };
    a.life = a
        .life
        .saturating_add(delta.round().clamp(-100000., 100000.) as i32)
        .clamp(min, a.life_max);
    a.combat.damage_taken = a
        .combat
        .damage_taken
        .saturating_add((before - a.life).max(0) as u64);
}
fn evaluate_hit(
    plan: &HitPlan,
    p: &RuntimeProgram,
    e: &mut Evaluator,
    c: &mut LiveContext<'_>,
    i: usize,
    projectile: bool,
) -> Result<(Hit, f64)> {
    let root = c.actors.root(i);
    let state_owner = c.actors[i].state_owner;
    let mut val = |id| p.params.eval(id, e, c, i as u32);
    let mut num = |id: Option<Param>, default: f64| -> Result<f64> {
        Ok(id
            .map(&mut val)
            .transpose()?
            .map(|v| v.number())
            .transpose()?
            .unwrap_or(default))
    };
    let palette = TimedPalette::evaluate(&plan.palette, &mut num).unwrap_or_default();
    let damage = num(plan.damage, 0.)?.clamp(0., 100000.) as i32;
    let pause = [
        num(plan.pause[0], 0.)?.clamp(0., 600.) as u32,
        num(plan.pause[1], 0.)?.clamp(0., 600.) as u32,
    ];
    let velocity = [
        [
            bounded(num(plan.velocity[0][0], 0.)?),
            bounded(num(plan.velocity[0][1], 0.)?),
        ],
        [
            bounded(num(plan.velocity[1][0], 0.)?),
            bounded(num(plan.velocity[1][1], 0.)?),
        ],
    ];
    let time = [
        num(plan.time[0], 0.)?.clamp(0., 3600.) as u32,
        num(plan.time[1], 20.)?.clamp(0., 3600.) as u32,
    ];
    let slide = num(plan.slide, 0.)?.clamp(0., 3600.) as u32;
    let fall = num(plan.fall, 0.)? != 0.;
    let air_fall = num(plan.air_fall, fall as u8 as f64)? != 0.;
    let fall_data = FallData {
        x: if plan.fall_velocity[0].is_some() {
            Some(bounded(num(plan.fall_velocity[0], 0.)?))
        } else {
            None
        },
        y: bounded(num(plan.fall_velocity[1], -4.5)?),
        recover: num(plan.fall_recover, 1.)? != 0.,
        recovery_ticks: num(plan.fall_recovertime, 4.)?.clamp(0., 3600.) as u32,
        damage: num(plan.fall_damage, 0.)?.clamp(0., 100000.) as i32,
        kill: num(plan.fall_kill, 1.)? != 0.,
    };
    let force_no_fall = num(plan.force_no_fall, 0.)? != 0.;
    let kill = num(plan.kill, 1.)? != 0.;
    let force_stand = num(plan.force_stand, u8::from(velocity[0][1] != 0.) as f64)? != 0.;
    let numhits = num(plan.numhits, 1.)?.clamp(0., 1000.) as i32;
    let power = [
        num(plan.power[0], f64::from(damage))?.clamp(-100000., 100000.) as i32,
        num(plan.power[1], f64::from(damage) / 2.)?.clamp(-100000., 100000.) as i32,
    ];
    let guard_slide = num(plan.guard_slide, f64::from(slide))?.clamp(0., 3600.) as u32;
    let guard_ctrl = num(plan.guard_ctrl[0], f64::from(guard_slide))?.clamp(0., 3600.) as u32;
    let guard = GuardData {
        flags: plan.guard_flags,
        damage: num(plan.guard_damage, 0.)?.clamp(0., 100000.) as i32,
        pause: [
            num(plan.guard_pause[0], f64::from(pause[0]))?.clamp(0., 600.) as u32,
            num(plan.guard_pause[1], f64::from(pause[1]))?.clamp(0., 600.) as u32,
        ],
        velocity: [
            [bounded(num(plan.guard_velocity[0][0], velocity[0][0])?), 0.],
            [
                bounded(num(plan.guard_velocity[1][0], velocity[1][0] * 1.5)?),
                bounded(num(plan.guard_velocity[1][1], velocity[1][1] * 0.5)?),
            ],
        ],
        time: num(plan.guard_time, f64::from(time[0]))?.clamp(0., 3600.) as u32,
        slide: guard_slide,
        ctrl_time: [
            guard_ctrl,
            num(plan.guard_ctrl[1], f64::from(guard_ctrl))?.clamp(0., 3600.) as u32,
        ],
        power: [
            num(plan.guard_power[0], f64::from(power[0]) / 2.)?.clamp(-100000., 100000.) as i32,
            num(plan.guard_power[1], f64::from(power[1]) / 2.)?.clamp(-100000., 100000.) as i32,
        ],
        kill: num(plan.guard_kill, 1.)? != 0.,
    };
    let ground_push = bounded(num(
        plan.corner_push[0],
        if plan.attr.air() {
            0.
        } else {
            guard.velocity[0][0] * 1.3
        },
    )?);
    let guard_push = bounded(num(plan.corner_push[3], ground_push)?);
    let corner_push = [
        ground_push,
        bounded(num(plan.corner_push[1], ground_push)?),
        bounded(num(plan.corner_push[2], ground_push)?),
        guard_push,
        bounded(num(plan.corner_push[4], guard_push)?),
    ];
    let guard_dist = num(plan.guard_dist, -1.)?;
    let id = num(plan.id, 0.)?.clamp(0., i32::MAX as f64) as i32;
    let chain_id = num(plan.chain_id, -1.)? as i32;
    let no_chain = [
        num(plan.no_chain[0], -1.)? as i32,
        num(plan.no_chain[1], -1.)? as i32,
    ];
    let yaccel = num(plan.yaccel, 0.35)?.clamp(-1000., 1000.);
    // Custom victim and attacker destinations are independent.
    // A throw can detect contact with P2StateNo, then select its own
    // follow-up through a separate ChangeState controller.
    let p2_state = num(plan.custom[1], -1.)? as i32;
    let p2_owner = if num(plan.p2_get_p1_state, f64::from(p2_state >= 0))? != 0. {
        state_owner
    } else {
        1 - root
    };
    let attacker_state = num(plan.custom[0], -1.)? as i32;
    let p1_facing = num(plan.p1_facing, 0.)? as i32;
    let p1_get_p2_facing = num(plan.p1_get_p2_facing, 0.)? as i32;
    let p2_facing = num(plan.p2_facing, 0.)? as i32;
    let draw_priority = [
        num(plan.draw_priority[0], 1.)? as i32,
        num(plan.draw_priority[1], 0.)? as i32,
    ];
    // Visual-only parameters fail independently of the damaging contact.
    let spark_values = plan.sparks.map(|reference| {
        let (common, id) = reference?;
        Some((common, val(id).ok()?.integer().ok()?))
    });
    let spark_xy = plan.spark_xy.map(|id| {
        id.and_then(|id| val(id).ok()?.number().ok())
            .filter(|v| v.is_finite())
            .unwrap_or(0.)
            .trunc()
    });
    let mut dist = |pair: [Option<Param>; 2]| {
        pair.map(|id| {
            id.and_then(|id| val(id).ok()?.number().ok())
                .filter(|v| v.is_finite() && *v != -1025.)
                .map(|v| bounded(v.trunc()))
        })
    };
    let min_dist = dist(plan.min_dist);
    let max_dist = dist(plan.max_dist);
    let snap_time = plan
        .snap_time
        .and_then(|id| val(id).ok()?.integer().ok())
        .unwrap_or(0)
        .max(-1);
    let sounds = plan.sounds.each_ref().map(|sound| {
        sound
            .as_ref()
            .and_then(|p| p.evaluate(&mut val).ok().flatten())
    });
    let sparks = std::array::from_fn(|k| {
        let (common, mut action) = spark_values[k]?;
        if action == -2 {
            action = constant(
                &c.programs[root],
                ["data.sparkno", "data.guard.sparkno"][k],
                [2, 40][k],
            );
        }
        (action >= 0).then_some(SparkRef { action, common })
    });
    // State-owner coordinates, converted once to battle world units.
    let spark_xy = spark_xy.map(|v| bounded(v * c.scales[state_owner]));
    if !(plan.attr.direct() || (plan.attr.throw() && (projectile || p2_state >= 0))) {
        return Err(err(
            "HitDef requires an attack attribute or a throw with a victim state",
        ));
    }
    Ok((
        Hit {
            palette,
            draw_priority,
            sounds,
            sparks,
            spark_xy,
            min_dist: min_dist.map(|v| v.map(|v| bounded(v * c.scales[state_owner]))),
            max_dist: max_dist.map(|v| v.map(|v| bounded(v * c.scales[state_owner]))),
            snap_time,
            attr: plan.attr,
            p1_state: attacker_state,
            p1_owner: state_owner,
            p1_facing,
            p1_get_p2_facing,
            p2_facing,
            p2_state,
            p2_owner,
            id,
            chain_id,
            no_chain,
            affects_enemy: plan.affects_enemy,
            flags: plan.flags,
            guard,
            damage,
            pause,
            velocity,
            corner_push,
            time,
            slide,
            anim: plan.anim,
            hit_type: plan.hit_type,
            fall,
            air_fall,
            fall_data,
            force_no_fall,
            fall_anim: plan.fall_anim,
            kill,
            force_stand,
            numhits,
            power,
            yaccel,
            consumed: false,
        },
        guard_dist,
    ))
}
fn execute(
    p: &RuntimeProgram,
    op: &Op,
    e: &mut Evaluator,
    c: &mut LiveContext<'_>,
    i: usize,
) -> Result<bool> {
    let root = c.actors.root(i);
    let state_owner = c.actors[i].state_owner;
    let state_scale = c.scales[state_owner];
    let combat_enabled = c.actors[i].combat.enabled;
    let initializing = c.initializing;
    let mut val = |id| p.params.eval(id, e, c, i as u32);
    match op {
        Op::State(id, ctrl, anim) | Op::SelfState(id, ctrl, anim) => {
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
            let dest_owner = if matches!(op, Op::SelfState(..)) {
                root
            } else {
                state_owner
            };
            let dest = Arc::clone(&c.programs[dest_owner]);
            request_state_owned(&dest, c, i, dest_owner, id, ctrl, anim)?;
            return Ok(true);
        }
        Op::Anim(id, elem) | Op::Anim2(id, elem) => {
            let id = val(*id)?.integer()?;
            let elem = elem
                .map(&mut val)
                .transpose()?
                .map(|v| v.integer())
                .transpose()?
                .unwrap_or(1);
            let anim_owner = if matches!(op, Op::Anim2(..)) {
                state_owner
            } else {
                root
            };
            let elapsed = animation_offset(&c.programs[anim_owner], id, elem)?;
            c.actors[i].animation(id, elapsed, anim_owner);
        }
        Op::Ctrl(id) => {
            let v = val(*id)?.truth()?;
            c.actors[i].ctrl = v;
        }
        Op::Var(bank, index, value, add, parent) => {
            let index = val(*index)?.integer()?;
            let mut v = val(*value)?;
            let target = if *parent {
                c.actors
                    .helpers
                    .get(&i)
                    .map(|h| h.parent)
                    .filter(|&n| c.actors.get(n).is_some())
                    .ok_or_else(|| err("ParentVarSet without live parent"))?
            } else {
                i
            };
            if *add {
                let old = c.actors[target].vars.read(bank, index)?;
                v = if matches!(*bank, "var" | "sysvar") {
                    Value::Int(old.integer()?.wrapping_add(v.integer()?))
                } else {
                    Value::Float(old.number()? + v.number()?)
                };
            }
            c.actors[target].vars.write(bank, index, v)?;
        }
        Op::VarRandom(index, range) => {
            let index = val(*index)?.integer()?;
            let first = range[0]
                .map(&mut val)
                .transpose()?
                .map(|v| v.integer())
                .transpose()?;
            let second = range[1]
                .map(&mut val)
                .transpose()?
                .map(|v| v.integer())
                .transpose()?;
            let (lo, hi) = match (first, second) {
                (Some(a), Some(b)) => (a.min(b), a.max(b)),
                (Some(a), None) => (0.min(a), 0.max(a)),
                (None, None) => (0, 1000),
                (None, Some(_)) => return Err(err("Invalid VarRandom range")),
            };
            let span = (i64::from(hi) - i64::from(lo) + 1) as u64;
            let value = i64::from(lo) + e.random_span(span) as i64;
            c.actors[i]
                .vars
                .write("var", index, Value::Int(value as i32))?;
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
            let camera_center = c.camera_center / c.scales[root];
            let a = &mut c.actors[i];
            let facing = a.facing as f64;
            let dest = if *pos {
                &mut a.position
            } else {
                &mut a.velocity
            };
            for (n, v) in values.into_iter().enumerate() {
                if let Some(mut v) = v {
                    if *pos && n == 0 {
                        if *add {
                            v *= facing;
                        } else {
                            v += camera_center;
                        }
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
        Op::PlaySnd(plan) => {
            let reference = plan.reference.evaluate(&mut val)?;
            let mut num = |id: Option<Param>, default: f64| -> Result<f64> {
                Ok(id
                    .map(&mut val)
                    .transpose()?
                    .map(|v| v.number())
                    .transpose()?
                    .unwrap_or(default))
            };
            let ch = num(plan.channel, -1.)? as i32;
            // Legacy volume is evaluated, but volumescale sets gain (legacy reference behavior).
            let _legacy = num(plan.legacy_volume, 0.)?;
            let volume = num(plan.volume, 100.)?;
            let pan = num(plan.pan, 0.)?;
            let freq = num(plan.freq, 1.)?;
            let looped = num(plan.looped, 0.)? != 0.;
            let priority = num(plan.low_priority, 0.)? != 0.;
            if let Some(reference) = reference
                && !c.initializing
            {
                let actor = &mut c.actors[i];
                let mut cue = PlaySound::cue(root, reference);
                cue.emitter = i;
                cue.channel = u8::try_from(ch).ok().filter(|&ch| ch < CHANNELS_PER_OWNER);
                cue.volume = (volume
                    * if reference.common {
                        1.
                    } else {
                        character_volume(&c.programs[root])
                    })
                .clamp(0., 100.) as u8;
                let offset = pan * f64::from(actor.facing) * c.scales[root];
                let x = if plan.absolute {
                    offset
                } else {
                    actor.position[0] * c.scales[root] - c.audio_view.0 + offset
                };
                cue.pan = (100. * x / c.audio_view.1).clamp(-100., 100.) as i8;
                cue.frequency = freq as f32;
                cue.looped = looped;
                cue.low_priority = priority;
                queue_sound(c.sound_events, SoundEvent::Play(cue));
            }
        }
        Op::StopSnd(channel) => {
            let ch = val(*channel)?.integer()?;
            if !c.initializing {
                if ch == -1 {
                    queue_sound(c.sound_events, SoundEvent::StopAll);
                } else if (0..i32::from(CHANNELS_PER_OWNER)).contains(&ch) {
                    queue_sound(
                        c.sound_events,
                        SoundEvent::Stop {
                            owner: i,
                            channel: Some(ch as u8),
                        },
                    );
                }
            }
        }
        Op::HitDef(plan) => {
            if !combat_enabled {
                return Ok(false);
            }
            let (hit, guard_dist) = evaluate_hit(plan, p, e, c, i, false)?;
            if guard_dist >= 0. {
                c.actors[i].combat.guard_dist = Some(guard_dist.min(100000.));
            }
            c.actors[i].combat.attack = Some(hit);
        }
        Op::HitFilter(allow, attrs, time) => {
            if combat_enabled {
                let time = time
                    .map(&mut val)
                    .transpose()?
                    .map(|v| v.integer())
                    .transpose()?
                    .unwrap_or(1);
                let time = if time < 0 {
                    u32::MAX
                } else {
                    time.clamp(0, 3600) as u32
                };
                for (j, attr) in attrs.iter().enumerate() {
                    if let Some(attr) = attr {
                        c.actors[i].combat.filters[j] = Some(Filter {
                            attr: *attr,
                            allow: *allow,
                            remaining: time,
                        });
                    }
                }
            }
        }
        Op::HitVel(ids) => {
            if combat_enabled {
                let flags = [
                    ids[0]
                        .map(&mut val)
                        .transpose()?
                        .map(|v| v.truth())
                        .transpose()?
                        .unwrap_or(false),
                    ids[1]
                        .map(&mut val)
                        .transpose()?
                        .map(|v| v.truth())
                        .transpose()?
                        .unwrap_or(false),
                ];
                for axis in 0..2 {
                    if flags[axis] {
                        c.actors[i].velocity[axis] = c.actors[i].combat.incoming.velocity[axis];
                    }
                }
            }
        }
        Op::HitFallSet(value, ids) => {
            if combat_enabled {
                let flag = value
                    .map(&mut val)
                    .transpose()?
                    .map(|v| v.integer())
                    .transpose()?;
                let x = ids[0]
                    .map(&mut val)
                    .transpose()?
                    .map(|v| v.number())
                    .transpose()?;
                let y = ids[1]
                    .map(&mut val)
                    .transpose()?
                    .map(|v| v.number())
                    .transpose()?;
                let h = &mut c.actors[i].combat.incoming;
                if let Some(flag) = flag.filter(|f| *f >= 0) {
                    h.fall = flag != 0;
                }
                if let Some(x) = x {
                    h.fall_data.x = Some(bounded(x));
                }
                if let Some(y) = y {
                    h.fall_data.y = bounded(y);
                }
            }
        }
        Op::HitFallVel => {
            if combat_enabled && c.actors[i].move_type == 'h' {
                let a = &mut c.actors[i];
                if let Some(x) = a.combat.incoming.fall_data.x {
                    a.velocity[0] = x;
                }
                a.velocity[1] = a.combat.incoming.fall_data.y;
            }
        }
        Op::HitFallDamage => {
            if combat_enabled && c.actors[i].move_type == 'h' {
                let a = &mut c.actors[i];
                let h = &mut a.combat.incoming.fall_data;
                let damage =
                    std::mem::take(&mut h.damage).min((a.life - i32::from(!h.kill)).max(0));
                a.life -= damage;
                a.combat.damage_taken = a.combat.damage_taken.saturating_add(damage as u64);
            }
        }
        Op::PosFreeze(value) => {
            c.actors[i].pos_freeze = value
                .map(&mut val)
                .transpose()?
                .map(|v| v.truth())
                .transpose()?
                .unwrap_or(true);
        }
        Op::Width(edge, player) => {
            let mut widths = [[0.; 2]; 2];
            for (dest, params) in widths.iter_mut().zip([edge, player]) {
                for (v, param) in dest.iter_mut().zip(params) {
                    *v = param
                        .map(&mut val)
                        .transpose()?
                        .map(|v| v.integer())
                        .transpose()?
                        .unwrap_or(0)
                        .clamp(-8192, 8192) as f64;
                }
            }
            let ratio = c.scales[state_owner] / c.scales[root];
            c.actors[i].width_edge = widths[0].map(|v| v * ratio);
            c.actors[i].width_player = widths[1].map(|v| v * ratio);
        }
        Op::TargetBind(time, id, pos) => {
            let time = time
                .map(&mut val)
                .transpose()?
                .map(|v| v.integer())
                .transpose()?
                .unwrap_or(1)
                .max(-1);
            let id = id
                .map(&mut val)
                .transpose()?
                .map(|v| v.integer())
                .transpose()?
                .unwrap_or(-1);
            let offset = [
                pos[0]
                    .map(&mut val)
                    .transpose()?
                    .map(|v| v.number())
                    .transpose()?,
                pos[1]
                    .map(&mut val)
                    .transpose()?
                    .map(|v| v.number())
                    .transpose()?,
            ];
            if c.actors.target(i, id).is_some() {
                let link = c.actors[i].target.as_mut().unwrap();
                link.bind_time = time;
                for (axis, value) in offset.into_iter().enumerate() {
                    if let Some(v) = value {
                        link.offset[axis] = bounded(v);
                    }
                }
            }
        }
        Op::TargetState(value, id) => {
            let state = val(*value)?.integer()?;
            let id = id
                .map(&mut val)
                .transpose()?
                .map(|v| v.integer())
                .transpose()?
                .unwrap_or(-1);
            if let Some(target) = c.actors.target(i, id) {
                let program = Arc::clone(&c.programs[state_owner]);
                request_state_owned(
                    &program,
                    c,
                    target,
                    state_owner,
                    state.max(0),
                    Some(0),
                    None,
                )?;
            }
        }
        Op::TargetLifeAdd(value, id, kill, absolute) => {
            let delta = val(*value)?.number()?;
            let id = id
                .map(&mut val)
                .transpose()?
                .map(|v| v.integer())
                .transpose()?
                .unwrap_or(-1);
            let kill = kill
                .map(&mut val)
                .transpose()?
                .map(|v| v.truth())
                .transpose()?
                .unwrap_or(true);
            let absolute = absolute
                .map(&mut val)
                .transpose()?
                .map(|v| v.truth())
                .transpose()?
                .unwrap_or(false);
            if let Some(target) = c.actors.target(i, id) {
                let defence = constant(&c.programs[c.actors.root(target)], "data.defence", 100);
                apply_life_add(&mut c.actors[target], delta, kill, absolute, defence);
            }
        }
        Op::TargetFacing(value, id) => {
            let dir = val(*value)?.integer()?;
            let id = id
                .map(&mut val)
                .transpose()?
                .map(|v| v.integer())
                .transpose()?
                .unwrap_or(-1);
            if dir != 0
                && let Some(target) = c.actors.target(i, id)
            {
                let facing = c.actors[i].facing * if dir < 0 { -1 } else { 1 };
                c.actors[target].face(facing);
            }
        }
        Op::TargetVelocity(add, id, axes) => {
            let id = id
                .map(&mut val)
                .transpose()?
                .map(|v| v.integer())
                .transpose()?
                .unwrap_or(-1);
            let values = [
                axes[0]
                    .map(&mut val)
                    .transpose()?
                    .map(|v| v.number())
                    .transpose()?,
                axes[1]
                    .map(&mut val)
                    .transpose()?
                    .map(|v| v.number())
                    .transpose()?,
            ];
            if let Some(target) = c.actors.target(i, id) {
                let ratio = c.scales[root] / c.scales[c.actors.root(target)];
                for (axis, value) in values.into_iter().enumerate() {
                    if let Some(value) = value {
                        let old = if *add {
                            c.actors[target].velocity[axis]
                        } else {
                            0.
                        };
                        c.actors[target].velocity[axis] = bounded(old + value * ratio);
                    }
                }
            }
        }
        Op::TargetDrop(exclude) => {
            let exclude = exclude
                .map(&mut val)
                .transpose()?
                .map(|v| v.integer())
                .transpose()?
                .unwrap_or(-1);
            if c.actors[i]
                .target
                .is_some_and(|link| exclude < 0 || link.hit_id != exclude)
            {
                c.actors[i].target = None;
            }
        }
        Op::LifeAdd(value, kill, absolute) => {
            let delta = val(*value)?.number()?;
            let kill = kill
                .map(&mut val)
                .transpose()?
                .map(|v| v.truth())
                .transpose()?
                .unwrap_or(true);
            let absolute = absolute
                .map(&mut val)
                .transpose()?
                .map(|v| v.truth())
                .transpose()?
                .unwrap_or(false);
            let defence = constant(&c.programs[root], "data.defence", 100);
            apply_life_add(&mut c.actors[i], delta, kill, absolute, defence);
        }
        Op::Remap(source, dest) => {
            let mut part = |id: Option<Param>| -> Result<i32> {
                id.map(&mut val)
                    .transpose()?
                    .map(|v| v.integer())
                    .transpose()
                    .map(|v| v.unwrap_or(1))
            };
            let src = palette_id(part(source[0])?, part(source[1])?)?;
            let dst = palette_id(part(dest[0])?, part(dest[1])?)?;
            c.actors[i].mappings.set(src, dst)?;
        }
        Op::Trans(mode, alpha) => {
            let mut channel = |id: Option<Param>, default: u16| -> Result<u16> {
                id.map(&mut val)
                    .transpose()?
                    .map(|v| v.integer())
                    .transpose()
                    .map(|v| v.map_or(default, |n| n.clamp(0, 256) as u16))
            };
            let blend = match *mode {
                StageBlend::Add(a, b) => {
                    StageBlend::Add(channel(alpha[0], a)?, channel(alpha[1], b)?)
                }
                x => x,
            };
            c.actors[i].draw_blend = Some(blend);
        }
        Op::PaletteFx(kind, plan) => {
            if initializing {
                return Ok(false);
            }
            let mut num = |id: Option<Param>, default: f64| -> Result<f64> {
                id.map(&mut val)
                    .transpose()?
                    .map(|v| v.number())
                    .transpose()
                    .map(|v| v.unwrap_or(default))
            };
            let effect = TimedPalette::evaluate(plan, &mut num)?;
            match kind {
                1 => c.pause.background_fx = effect,
                2 => c.pause.all_fx = effect,
                _ => c.actors[i].palette_fx = effect,
            }
        }
        Op::EnvShake(ids) => {
            if initializing {
                return Ok(false);
            }
            let mut num = |id: Option<Param>, default: f64| -> Result<f64> {
                id.map(&mut val)
                    .transpose()?
                    .map(|v| v.number())
                    .transpose()
                    .map(|v| v.unwrap_or(default))
            };
            let freq = num(ids[1], 60.)?.abs().clamp(0.001, 36000.);
            let ampl = num(ids[2], -4.)? * state_scale;
            let phase = num(ids[3], if freq >= 90. { 90. } else { 0. })?;
            c.pause.shake = Shake {
                remaining: (num(ids[0], 0.)? as i32).max(0) as u32,
                elapsed: 0,
                freq,
                ampl: ampl.clamp(-1024., 1024.),
                phase,
            };
        }
        Op::EnvColor(ids, time, under) => {
            if initializing {
                return Ok(false);
            }
            let mut num = |id: Option<Param>, default: f64| -> Result<f64> {
                id.map(&mut val)
                    .transpose()?
                    .map(|v| v.number())
                    .transpose()
                    .map(|v| v.unwrap_or(default))
            };
            let mut effect = EnvironmentColor::default();
            for n in 0..3 {
                effect.color[n] = (num(ids[n], 255.)? as i32).clamp(0, 255) as u8;
            }
            effect.remaining = (num(*time, 1.)? as i32).max(-1);
            effect.under = num(*under, 0.)? != 0.;
            c.pause.env = effect;
        }
        Op::Zoom(ids, scale, lag) => {
            if initializing {
                return Ok(false);
            }
            let mut num = |id: Option<Param>, default: f64| -> Result<f64> {
                id.map(&mut val)
                    .transpose()?
                    .map(|v| v.number())
                    .transpose()
                    .map(|v| v.unwrap_or(default))
            };
            let zoom = ScriptZoom {
                offset: [num(ids[0], 1.)?, num(ids[1], 1.)?]
                    .map(|v| (v * state_scale).clamp(-100000., 100000.) as f32),
                scale: num(*scale, 1.)?.clamp(1., 4.) as f32,
                lag: num(*lag, 0.)?.clamp(0., 1.) as f32,
            };
            c.pause.zoom = Some(zoom);
        }
        Op::Pause(plan) => {
            if initializing {
                return Ok(false);
            }
            let mut num = |id: Option<Param>, default: f64| -> Result<f64> {
                Ok(id
                    .map(&mut val)
                    .transpose()?
                    .map(|v| v.number())
                    .transpose()?
                    .unwrap_or(default))
            };
            let duration =
                (num(plan.time, if plan.super_pause { 30. } else { 0. })? as i32).max(0) as u32;
            let valid = |v: f64| {
                let v = v as i32;
                if v >= 0 && v as u32 <= duration {
                    v as u32
                } else {
                    0
                }
            };
            let movetime = valid(num(plan.movetime, 0.)?);
            let background = num(plan.pausebg, 1.)? != 0.;
            let end_buffer = valid(num(plan.endcmdbuftime, 0.)?);
            let k = usize::from(plan.super_pause);
            let darken = plan.super_pause && num(plan.darken, 1.)? != 0.;
            let power = if plan.super_pause {
                num(plan.poweradd, 0.)? as i32
            } else {
                0
            };
            let unhittable = plan.super_pause && num(plan.unhittable, 1.)? != 0.;
            let defmul = if plan.super_pause {
                num(plan.p2defmul, 0.)?
            } else {
                1.
            };
            let defmul = if defmul > 0. {
                defmul
            } else {
                p.super_target_defence_mul
            };
            let xy = [num(plan.pos[0], 0.)?, num(plan.pos[1], 0.)?];
            let reference = plan.anim.and_then(|(common, id)| {
                let action = val(id).ok()?.integer().ok()?;
                (action >= 0).then_some(SparkRef { common, action })
            });
            let sound = plan
                .sound
                .as_ref()
                .and_then(|p| p.evaluate(&mut val).ok().flatten());
            c.pause.slots[k] = PauseSlot {
                remaining: duration,
                background,
                end_buffer,
                darken_owner: darken.then_some(root),
            };
            c.actors[i].pause_move[k] = movetime;
            if plan.super_pause {
                // Legacy applies the defence change only to existing targets
                // outside guard distance, not every opposing character.
                if defmul != 1.
                    && let Some(link) = c.actors[i].target
                    && link.entity < 2
                    && !guard_distance(
                        c.actors.roots,
                        c.programs,
                        c.scales,
                        c.projectiles,
                        c.actors.helpers,
                        link.entity,
                    )
                {
                    let target = &mut c.actors[link.entity];
                    target.super_damage_scale =
                        (target.super_damage_scale / defmul).clamp(0.001, 1000.);
                }
                if unhittable {
                    c.actors[i].nohit_time = c.actors[i].nohit_time.max(duration.saturating_add(1));
                }
                let a = &mut c.actors[root];
                a.power = a.power.saturating_add(power).clamp(0, a.power_max);
                let a = &c.actors[i];
                if let Some(reference) = reference {
                    let animation = if reference.common {
                        c.common_effects.get(&reference.action)
                    } else {
                        c.programs[root].action(reference.action)
                    };
                    if let Some(animation) = animation {
                        let duration = animation
                            .finite_duration()
                            .unwrap_or(HIT_SPARK_MAX_TICKS)
                            .min(HIT_SPARK_MAX_TICKS);
                        if duration > 0 {
                            if c.hit_sparks.len() == HIT_SPARK_LIMIT {
                                c.hit_sparks.remove(0);
                            }
                            c.hit_sparks.push(HitSpark {
                                owner: root,
                                reference,
                                position: [
                                    (a.position[0] + xy[0] * f64::from(a.facing)) * c.scales[root],
                                    (a.position[1] + xy[1]) * c.scales[root],
                                ],
                                facing: a.facing,
                                palette: a.palette,
                                elapsed: 0,
                                duration,
                            });
                        }
                    }
                }
                if let Some(reference) = sound {
                    let mut cue = PlaySound::cue(root, reference);
                    cue.emitter = i;
                    cue.volume = (100.
                        * if reference.common {
                            1.
                        } else {
                            character_volume(&c.programs[root])
                        })
                    .clamp(0., 100.) as u8;
                    cue.pan = (100. * (a.position[0] * c.scales[root] - c.audio_view.0)
                        / c.audio_view.1)
                        .clamp(-100., 100.) as i8;
                    queue_sound(c.sound_events, SoundEvent::Play(cue));
                }
            }
        }
        Op::PowerAdd(id) => {
            if combat_enabled {
                let v = val(*id)?.integer()?;
                let a = &mut c.actors[i];
                a.power = a.power.saturating_add(v).clamp(0, a.power_max);
            }
        }
        Op::MoveHitReset => {
            c.actors[i].combat.contact = 0;
            c.actors[i].combat.guarded_contact = false;
        }
        Op::AttackDist(id) => {
            let value = val(*id)?.number()?;
            c.actors[i].combat.guard_dist = (value >= 0.).then_some(value.min(100000.));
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
        Op::Helper(plan) => {
            if initializing {
                return Ok(false);
            }
            let mut num = |id: Option<Param>, default: f64| -> Result<f64> {
                id.map(&mut val)
                    .transpose()?
                    .map(|v| v.number())
                    .transpose()
                    .map(|v| v.unwrap_or(default))
            };
            let id = (num(plan.id, 0.)? as i32).max(0);
            let state = num(plan.state, 0.)? as i32;
            let pos = [num(plan.pos[0], 0.)?, num(plan.pos[1], 0.)?];
            let facing = if num(plan.facing, 1.)? < 0. { -1 } else { 1 };
            let scale = [
                num(plan.scale[0], p.physics.sprite_scale.0)?,
                num(plan.scale[1], p.physics.sprite_scale.1)?,
            ]
            .map(|v| v.clamp(-32., 32.));
            let keyctrl = num(plan.keyctrl, 0.)? != 0.;
            let private = num(plan.ownpal, 0.)? != 0.;
            let destination = if private {
                palette_id(
                    num(plan.remappal[0], -1.)? as i32,
                    num(plan.remappal[1], 0.)? as i32,
                )?
            } else {
                None
            };
            let pause_move = [num(plan.pause_move[0], 0.)?, num(plan.pause_move[1], 0.)?]
                .map(|v| (v as i32).max(0) as u32);
            if c.actors.helpers.len() >= HELPER_LIMIT
                || c.actors.helper_count(root, 0) as usize >= HELPER_OWNER_LIMIT
            {
                return Ok(false);
            }
            if !c.programs[root].states.contains_key(&state) || state < 0 {
                return Err(err("Unknown Helper StateDef"));
            }
            let (origin, dir) = match plan.anchor {
                ExplodAnchor::Owner => (c.actors[i].position, c.actors[i].facing),
                ExplodAnchor::Enemy => (
                    c.actors[1 - root]
                        .position
                        .map(|v| v * c.scales[1 - root] / c.scales[root]),
                    c.actors[1 - root].facing,
                ),
                ExplodAnchor::World => ([0.; 2], 1),
                _ => return Err(err("Helper edge postype unavailable")),
            };
            let entity = *c.actors.next;
            if entity >= i32::MAX as usize - 1 {
                return Ok(false);
            }
            *c.actors.next += 1;
            let mut actor = Actor::new(
                &c.programs[root],
                [
                    bounded(origin[0] + pos[0] * f64::from(dir)),
                    bounded(origin[1] + pos[1]),
                ],
                facing * dir,
                0,
                root,
            );
            actor.combat.enabled = c.actors[root].combat.enabled;
            actor.palette = c.actors[i].palette;
            actor.mappings = c.actors[i].mappings.fork(private);
            if destination.is_some() {
                actor.mappings.set(None, destination)?;
            }
            actor.pause_move = pause_move;
            actor.state = state;
            actor.pending_entry = true;
            actor.ctrl = false;
            actor.push = false;
            actor.screen_bound = false;
            actor.move_camera = [false; 2];
            let mut persistence = [Vec::new(), Vec::new()];
            persistence[root] = vec![Persistence::default(); c.programs[root].controllers.len()];
            c.actors.helpers.insert(
                entity,
                Helper {
                    actor,
                    root,
                    parent: i,
                    id,
                    scale,
                    keyctrl,
                    binding: None,
                    dead: false,
                    eval: Some(Evaluator::new(0xCE1000 + entity as u64)),
                    persistence,
                },
            );
        }
        Op::DestroySelf(recursive, remove) => {
            if i < 2 {
                return Ok(false);
            }
            let recursive = recursive
                .map(&mut val)
                .transpose()?
                .map(|v| v.truth())
                .transpose()?
                .unwrap_or(false);
            let remove = remove
                .map(&mut val)
                .transpose()?
                .map(|v| v.truth())
                .transpose()?
                .unwrap_or(false);
            let mut victims = vec![i];
            if recursive {
                for (&entity, h) in c.actors.helpers.iter() {
                    if victims.contains(&h.parent) {
                        victims.push(entity);
                    }
                }
            }
            for entity in victims {
                c.actors.helpers.get_mut(&entity).unwrap().dead = true;
                if remove {
                    c.explods.retain(|effect| effect.entity != entity);
                }
            }
            return Ok(false);
        }
        Op::Bind(to_root, time, facing, pos) => {
            if i < 2 {
                return Ok(false);
            }
            let mut num = |id: Option<Param>, default: f64| -> Result<f64> {
                id.map(&mut val)
                    .transpose()?
                    .map(|v| v.number())
                    .transpose()
                    .map(|v| v.unwrap_or(default))
            };
            let time = (num(*time, 1.)? as i32).max(-1);
            let facing = num(*facing, 0.)? as i32;
            let pos = [num(pos[0], 0.)?, num(pos[1], 0.)?];
            let target = if *to_root {
                root
            } else {
                c.actors.helpers[&i].parent
            };
            if c.actors.get(target).is_some() {
                c.actors.helpers.get_mut(&i).unwrap().binding = Some(Binding {
                    target,
                    time,
                    facing,
                    pos,
                });
                c.actors.bind(i);
            }
        }
        Op::Offset(ids) => {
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
            for (axis, value) in values.into_iter().enumerate() {
                if let Some(v) = value {
                    c.actors[i].draw_offset[axis] = (v * state_scale).clamp(-100000., 100000.);
                }
            }
        }
        Op::AngleDraw(angle, scale) => {
            let angle = angle
                .map(&mut val)
                .transpose()?
                .map(|v| v.number())
                .transpose()?;
            let size = [
                scale[0]
                    .map(&mut val)
                    .transpose()?
                    .map(|v| v.number())
                    .transpose()?,
                scale[1]
                    .map(&mut val)
                    .transpose()?
                    .map(|v| v.number())
                    .transpose()?,
            ];
            let a = &mut c.actors[i];
            if let Some(v) = angle {
                a.draw_angle = v.rem_euclid(360.);
            }
            for (axis, v) in size.into_iter().enumerate() {
                if let Some(v) = v {
                    a.draw_scale[axis] = v.clamp(-32., 32.);
                }
            }
        }
        Op::Projectile(plan) => execute_projectile(plan, p, e, c, i)?,
        Op::Explod(plan, modify) => execute_explod(plan, *modify, p, e, c, i)?,
        Op::RemoveExplod(id) => {
            let id = id
                .map(&mut val)
                .transpose()?
                .map(|v| v.integer())
                .transpose()?
                .unwrap_or(-1);
            c.explods.retain(|effect| !effect.matching(i, id));
        }
        Op::ExplodBindTime(id, time) => {
            let id = id
                .map(&mut val)
                .transpose()?
                .map(|v| v.integer())
                .transpose()?
                .unwrap_or(-1);
            let time = val(*time)?.integer()?.max(-1);
            for effect in c.explods.iter_mut().filter(|effect| effect.matching(i, id)) {
                effect.bindtime = time;
            }
        }
        Op::SprPriority(value) => c.actors[i].sprpriority = val(*value)?.integer()?,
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
    pub hits: u64,
    pub blocks: u64,
}
#[derive(Clone, Copy, Default)]
struct Persistence {
    epoch: u64,
    remaining: u32,
    fired: bool,
}
/// One actor's shared tick budget, including all destination states and
/// the landing pass. Limits stop the loop without restarting the budget.
struct StateScheduler<'a> {
    i: usize,
    visits: usize,
    transitions: usize,
    exhausted: bool,
    stats: &'a mut Stats,
    persistence: &'a mut [Vec<Persistence>; 2],
    diagnostics: &'a mut Vec<String>,
    logged: &'a mut BTreeSet<(usize, usize)>,
}
impl StateScheduler<'_> {
    fn warn(&mut self, key: usize, message: String) {
        self.stats.errors = self.stats.errors.saturating_add(1);
        if self.diagnostics.len() < 32 && self.logged.insert((self.i, key)) {
            let label = if self.i < 2 {
                format!("P{}", self.i + 1)
            } else {
                format!("Helper entity {}", self.i + 1)
            };
            self.diagnostics.push(format!("{label} {message}"));
        }
    }
    fn run_pass(
        &mut self,
        p: &RuntimeProgram,
        e: &mut Evaluator,
        c: &mut LiveContext<'_>,
        n: i32,
        owner: usize,
    ) -> bool {
        if self.exhausted || c.actors.dead(self.i) {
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
            if c.actors[self.i].combat.pause > 0 && !plan.ignore_pause {
                continue;
            }
            if matches!(plan.op, Op::Unsupported) {
                self.stats.skipped = self.stats.skipped.saturating_add(1);
                continue;
            }
            let epoch = if n < 0 {
                1
            } else {
                c.actors[self.i].state_epoch
            };
            let pers = &mut self.persistence[owner][id];
            if pers.epoch != epoch {
                *pers = Persistence {
                    epoch,
                    ..Default::default()
                };
            }
            // Count only eligible controller visits, never wall-clock ticks
            // spent in hitpause. Negative-state persistence is ignored.
            if n >= 0 {
                if plan.persistent == 0 && pers.fired {
                    continue;
                }
                if pers.remaining > 0 {
                    pers.remaining -= 1;
                    continue;
                }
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
                    pers.fired = true;
                    pers.remaining = plan.persistent.saturating_sub(1);
                    self.stats.fired = self.stats.fired.saturating_add(1);
                    if c.actors.dead(self.i) {
                        return false;
                    }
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
                        id.saturating_mul(2).saturating_add(owner),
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
            && owner == self.i
            && std::mem::take(&mut actor.idle_recovery_pending)
            && blocked_idle_anim
            && actor.anim != actor.idle_action
            && p.action(actor.idle_action).is_some()
        {
            // Workbench fallback only: a missing helper is still unavailable
            // and logged. Do not fabricate helper values or alter state logic.
            actor.animation(actor.idle_action, 0, self.i);
            self.stats.idle_recoveries = self.stats.idle_recoveries.saturating_add(1);
        }
        false
    }
    fn run_current(&mut self, _p: &RuntimeProgram, e: &mut Evaluator, c: &mut LiveContext<'_>) {
        while !self.exhausted && !e.tick_exhausted() && !c.actors.dead(self.i) {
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
            let owner = c.actors[self.i].state_owner;
            let p = Arc::clone(&c.programs[owner]);
            match initialize_state(&p, e, c, self.i) {
                Err(error) => {
                    self.warn(
                        usize::MAX - 3,
                        format!("StateDef {n} initialization: {error}"),
                    );
                    break;
                }
                Ok(Some(action)) => self.warn(
                    usize::MAX - 3,
                    format!("StateDef {n}: unknown AIR action {action}; retaining current action"),
                ),
                Ok(None) => {}
            }
            if !self.run_pass(&p, e, c, n, owner) {
                break;
            }
        }
    }
}

/// Impact effects follow the authored AIR clock independently of fighter hitpause.
#[derive(Clone, Copy, Debug)]
pub struct HitSpark {
    pub owner: usize,
    pub reference: SparkRef,
    pub position: [f64; 2],
    pub facing: i8,
    pub palette: u16,
    pub elapsed: u64,
    duration: u64,
}
const HIT_SPARK_LIMIT: usize = 64;
const HIT_SPARK_MAX_TICKS: u64 = 600;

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
    gameplay_edges: Option<(f64, f64)>,
    audio_view: (f64, f64),
    camera_center: f64,
    sound_events: Vec<SoundEvent>,
    explods: Vec<Explod>,
    projectiles: Vec<ProjectileVisual>,
    hit_sparks: Vec<HitSpark>,
    common_sparks: Arc<BTreeMap<i32, Animation>>,
    pause: PauseClock,
    helpers: BTreeMap<usize, Helper>,
    next_helper: usize,
    pub helper_stats: Stats,
    eval: [Evaluator; 2],
    persistence: [[Vec<Persistence>; 2]; 2],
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
                i,
            );
            actor.palette = palettes[i].clamp(1, 12);
            actor
        });
        let persistence = std::array::from_fn(|_| {
            std::array::from_fn(|owner| {
                vec![Persistence::default(); programs[owner].controllers.len()]
            })
        });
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
            gameplay_edges: None,
            audio_view: (0., 160.),
            camera_center: 0.,
            sound_events: Vec::new(),
            explods: Vec::new(),
            projectiles: Vec::new(),
            hit_sparks: Vec::new(),
            common_sparks: Arc::new(BTreeMap::new()),
            pause: PauseClock::default(),
            helpers: BTreeMap::new(),
            next_helper: 2,
            helper_stats: Stats::default(),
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
                actors: Entities {
                    roots: &mut m.actors,
                    helpers: &mut m.helpers,
                    next: &mut m.next_helper,
                },
                programs: &m.programs,
                commands: [None, None],
                scales,
                audio_view: m.audio_view,
                camera_center: m.camera_center,
                edge_bounds: m.bounds,
                sound_events: &mut m.sound_events,
                explods: &mut m.explods,
                projectiles: &mut m.projectiles,
                common_effects: &m.common_sparks,
                pause: &mut m.pause,
                hit_sparks: &mut m.hit_sparks,
                tick: 0,
                initializing: false,
                round_state: m.round.phase.state(),
            };
            if timing.is_some() {
                let actor = &mut ctx.actors[i];
                actor.ctrl = false;
                if p.actions.contains_key(&0) {
                    actor.animation(0, 0, i);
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
            match result {
                Err(e) => m
                    .diagnostics
                    .push(format!("P{} initial StateDef 0: {e}", i + 1)),
                Ok(Some(action)) => m.diagnostics.push(format!(
                    "P{} initial StateDef 0: unknown AIR action {action}; retaining current action",
                    i + 1
                )),
                Ok(None) => {}
            }
        }
        m
    }
    pub fn set_combat(&mut self, enabled: bool) {
        for (i, a) in self.actors.iter_mut().enumerate() {
            a.combat = Combat {
                enabled,
                ..Default::default()
            };
            a.combat.incoming.down_remaining =
                constant(&self.programs[i], "data.liedown.time", 60).max(0) as u32;
        }
        for helper in self.helpers.values_mut() {
            helper.actor.combat = Combat {
                enabled,
                ..Default::default()
            };
        }
    }
    pub fn combat_enabled(&self) -> bool {
        self.actors[0].combat.enabled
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
            let edge_bounds = self.trigger_edges();
            for i in 0..2 {
                let p = Arc::clone(&self.programs[i]);
                let mut ctx = LiveContext {
                    actors: Entities {
                        roots: &mut self.actors,
                        helpers: &mut self.helpers,
                        next: &mut self.next_helper,
                    },
                    programs: &self.programs,
                    commands: [None, None],
                    scales: self.scales,
                    audio_view: self.audio_view,
                    camera_center: self.camera_center,
                    edge_bounds,
                    sound_events: &mut self.sound_events,
                    explods: &mut self.explods,
                    projectiles: &mut self.projectiles,
                    common_effects: &self.common_sparks,
                    pause: &mut self.pause,
                    hit_sparks: &mut self.hit_sparks,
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
            self.diagnostics.push("Intro has held for 3600 ticks; inspect authored AssertSpecial intro and unfinished controllers. Press Enter to skip the intro in the battle screen.".into());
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
    /// Sound panning uses the last presented camera, not simulation state.
    pub fn set_audio_view(&mut self, center: f64, half_width: f64) {
        if center.is_finite() && half_width.is_finite() && half_width > 0. {
            self.audio_view = (center, half_width);
        }
    }
    pub fn drain_sound_events(&mut self) -> impl Iterator<Item = SoundEvent> + '_ {
        self.sound_events.drain(..)
    }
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
    /// Base camera center, not a scripted zoom or shake. Pos X and PosSet X are relative to it.
    pub fn set_camera_center(&mut self, center: f64) {
        if center.is_finite() {
            self.camera_center = center;
        }
    }
    /// Current automatic camera edges (stage coordinates), including screen margins.
    pub fn set_gameplay_edges(&mut self, edges: (f64, f64)) {
        if edges.0.is_finite() && edges.1.is_finite() && edges.0 <= edges.1 {
            self.gameplay_edges = Some(edges);
        }
    }
    fn trigger_edges(&self) -> (f64, f64) {
        let (left, right) = self.gameplay_edges.unwrap_or(self.bounds);
        let mut lo = self.bounds.0.max(left);
        let mut hi = self.bounds.1.min(right);
        if let Some((screen, _)) = self.screen_limits {
            lo = lo.max(screen.0);
            hi = hi.min(screen.1);
        }
        if lo <= hi { (lo, hi) } else { self.bounds }
    }
    fn axis_bounds(&self, i: usize) -> (f64, f64) {
        let a = &self.actors[i];
        if a.screen_bound {
            let screen = if !a.move_camera[0] {
                self.gameplay_edges
                    .or(self.screen_limits.map(|(screen, _)| screen))
                    .unwrap_or(self.bounds)
            } else {
                self.screen_limits
                    .map(|(screen, _)| screen)
                    .unwrap_or(self.bounds)
            };
            let left = a.width_edge[usize::from(a.facing > 0)] * self.scales[i];
            let right = a.width_edge[usize::from(a.facing < 0)] * self.scales[i];
            let lo = self.bounds.0.max(screen.0 + left);
            let hi = self.bounds.1.min(screen.1 - right);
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
        let width = |i: usize, dir| {
            let a = &self.actors[i];
            (self.programs[i].physics.width(a, dir) + a.width_player[usize::from(a.facing != dir)])
                .max(0.)
                * self.scales[i]
        };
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
            // Width determines separation, not contact. A cinematic can move
            // through the opponent while either AIR frame has no Clsn2.
            if !self
                .collision_boxes(l, false)
                .any(|a| self.collision_boxes(r, false).any(|b| a.overlaps(b)))
            {
                return;
            }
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
        let (actor, root, helper_scale) = if i < 2 {
            (
                &self.actors[i],
                i,
                [
                    self.programs[i].physics.sprite_scale.0,
                    self.programs[i].physics.sprite_scale.1,
                ],
            )
        } else {
            let h = &self.helpers[&i];
            (&h.actor, h.root, h.scale)
        };
        let action = self.programs[actor.anim_owner].action(actor.anim);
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
            self.scales[root] * helper_scale[0],
            self.scales[root] * helper_scale[1],
        );
        let flip = (
            frame.is_some_and(|f| f.flip_x) ^ (actor.facing < 0),
            frame.is_some_and(|f| f.flip_y),
        );
        let axis = (
            (actor.position[0] * self.scales[root]) as f32,
            (actor.position[1] * self.scales[root]) as f32,
        );
        boxes
            .iter()
            .map(move |b| b.project(axis, (scale.0 as f32, scale.1 as f32), flip))
    }
    pub fn attack_overlap(&self, i: usize) -> bool {
        self.collision_boxes(i, true)
            .any(|a| self.collision_boxes(1 - i, false).any(|b| a.overlaps(b)))
    }
    fn contact(
        &self,
        i: usize,
        paused: bool,
        command: Option<&CommandState>,
    ) -> Option<(Hit, i32, bool, bool)> {
        let a = &self.actors[i];
        let mut h = a.combat.attack?;
        h.attr = h.attr.with_state(a.state_type);
        if a.move_type != 'a'
            || a.life <= 0
            || paused
            || a.combat.pause > 0
            || h.consumed
            || !self.attack_overlap(i)
        {
            return None;
        }
        self.contact_reaction(i, i, h, command, false)
    }
    fn contact_reaction(
        &self,
        i: usize,
        entity: usize,
        h: Hit,
        command: Option<&CommandState>,
        projectile: bool,
    ) -> Option<(Hit, i32, bool, bool)> {
        let a = if entity < 2 {
            &self.actors[i]
        } else {
            &self.helpers[&entity].actor
        };
        let b = &self.actors[1 - i];
        if b.life <= 0
            || b.nohit_time > 0
            || !h.affects_enemy
            || (h.chain_id >= 0
                && (!b.combat.incoming.has_attacker || b.combat.incoming.id != h.chain_id))
            || (b.combat.incoming.has_attacker && h.no_chain.contains(&b.combat.incoming.id))
            || !h.flags.permits(
                b.state_type,
                b.move_type == 'h' && !guard_state(b.state),
                b.combat.incoming.fall,
            )
            || !b.combat.filters_allow(h.attr)
        {
            return None;
        }
        let air = b.state_type == 'a';
        let k = usize::from(air);
        if h.hit_type[k] == 0 || (b.state_type == 'l' && h.p2_state < 0) {
            return None;
        }
        // An authored guard state can also be requested by AI/character
        // controllers. The held-direction path covers first-frame contacts.
        let stance = b.state_type;
        let guard_id = match stance {
            'c' => 152,
            'a' => 154,
            _ => 150,
        };
        let guarding = (projectile || !h.attr.throw())
            && self.programs[1 - i]
                .states
                .get(&guard_id)
                .is_some_and(|s| s.entry.is_ok())
            && guard_allowed(b, stance)
            && a.movement_flags & UNGUARDABLE == 0
            && (guard_state(b.state) || (b.move_type == 'i' && b.ctrl && holding_back(b, command)))
            && h.guard
                .flags
                .permits(stance, b.move_type == 'h' && !guard_state(b.state), false);
        // The standard trip reaction is authored in state 5070.
        let id = if guarding {
            guard_id
        } else if h.p2_state >= 0 {
            h.p2_state
        } else if h.hit_type[k] == 3 {
            5070
        } else if air {
            5020
        } else if b.state_type == 'c' && !h.force_stand {
            5010
        } else {
            5000
        };
        let owner = if !guarding && h.p2_state >= 0 {
            h.p2_owner
        } else {
            1 - i
        };
        if self.programs[owner]
            .states
            .get(&id)
            .is_none_or(|s| s.entry.is_err())
        {
            return None;
        }
        if !guarding
            && h.p1_state >= 0
            && self.programs[h.p1_owner]
                .states
                .get(&h.p1_state)
                .is_none_or(|s| s.entry.is_err())
        {
            return None;
        }
        Some((h, id, air, guarding))
    }
    fn resolve_hits(&mut self, commands: [Option<&CommandState>; 2], paused: [bool; 2]) {
        if !self.combat_enabled() || self.round.phase != RoundPhase::Active {
            return;
        }
        let mut candidates = [
            self.contact(0, paused[0], commands[1]),
            self.contact(1, paused[1], commands[0]),
        ];
        // Two simultaneous throws cannot own one another. Prefer the first slot
        // deterministically, preserving normal strike trades.
        if candidates
            .iter()
            .all(|c| c.as_ref().is_some_and(|(h, _, _, _)| h.attr.throw()))
        {
            candidates[1] = None;
        }
        self.apply_contacts(candidates, [None, None], [0, 1], commands);
    }
    // Helpers are independent attackers. Only root defenders are supported in
    // this pass; helper-vs-helper and attacks against helpers are future work.
    fn resolve_helper_hits(&mut self, commands: [Option<&CommandState>; 2]) {
        if !self.combat_enabled() || self.round.phase != RoundPhase::Active {
            return;
        }
        let ids: Vec<_> = self.helpers.keys().copied().collect();
        for entity in ids {
            let helper = &self.helpers[&entity];
            let a = &helper.actor;
            let i = helper.root;
            let Some(mut h) = a.combat.attack else {
                continue;
            };
            if helper.dead || a.move_type == 'i' || a.life <= 0 || a.combat.pause > 0 || h.consumed
            {
                continue;
            }
            h.attr = h.attr.with_state(a.state_type);
            if !self
                .collision_boxes(entity, true)
                .any(|a| self.collision_boxes(1 - i, false).any(|b| a.overlaps(b)))
            {
                continue;
            }
            let Some(contact) = self.contact_reaction(i, entity, h, commands[1 - i], false) else {
                continue;
            };
            let mut candidates = [None, None];
            let mut entities = [0, 1];
            candidates[i] = Some(contact);
            entities[i] = entity;
            self.apply_contacts(candidates, [None, None], entities, commands);
        }
    }
    fn apply_contacts(
        &mut self,
        candidates: [Option<(Hit, i32, bool, bool)>; 2],
        sources: [Option<usize>; 2],
        entities: [usize; 2],
        commands: [Option<&CommandState>; 2],
    ) {
        let traded = candidates.iter().all(Option::is_some);
        let attacker = |i: usize| {
            if entities[i] < 2 {
                &self.actors[i]
            } else {
                &self.helpers[&entities[i]].actor
            }
        };
        let facing = std::array::from_fn::<_, 2, _>(|i| {
            sources[i].map_or(attacker(i).facing, |idx| self.projectiles[idx].facing)
        });
        let origins = std::array::from_fn::<_, 2, _>(|i| {
            sources[i].map_or_else(
                || attacker(i).position.map(|v| v * self.scales[i]),
                |idx| self.projectiles[idx].position,
            )
        });

        let victim_facing = std::array::from_fn::<_, 2, _>(|i| self.actors[1 - i].facing);
        let hit_facing = std::array::from_fn::<_, 2, _>(|i| {
            let Some((h, _, _, guarding)) = candidates[i] else {
                return facing[i];
            };
            if guarding || sources[i].is_some() {
                return facing[i];
            }
            match h.p1_get_p2_facing {
                1 => victim_facing[i],
                -1 => -victim_facing[i],
                _ if h.p1_facing < 0 => -facing[i],
                _ => facing[i],
            }
        });
        let edge_bounds = self.trigger_edges();
        // Snapshot both contacts and credit both attackers before applying reactions.
        for (i, candidate) in candidates.iter().enumerate() {
            let Some((h, _, _, guarding)) = candidate else {
                continue;
            };
            // Impact sound is positioned at the receiver; it is emitted once
            // only after contact checks, not when HitDef is armed.
            let pan = (100.
                * (self.actors[1 - i].position[0] * self.scales[1 - i] - self.audio_view.0)
                / self.audio_view.1)
                .clamp(-100., 100.) as i8;
            if let Some(reference) = h.sparks[usize::from(*guarding)] {
                if sources[i].is_some() {
                    self.spawn_projectile_spark(i, reference, h.spark_xy, origins[i], facing[i]);
                } else {
                    self.spawn_hit_spark(entities[i], reference, h.spark_xy);
                }
            }
            let entity = entities[i];
            if let Some(sound) = h.sounds[usize::from(*guarding)] {
                let mut cue = PlaySound::cue(i, sound);
                cue.emitter = entity;
                cue.pan = pan;
                cue.volume = (100.
                    * if sound.common {
                        1.
                    } else {
                        character_volume(&self.programs[i])
                    })
                .clamp(0., 100.) as u8;
                queue_sound(&mut self.sound_events, SoundEvent::Play(cue));
            }
            let att = if entity < 2 {
                &mut self.actors[i]
            } else {
                &mut self.helpers.get_mut(&entity).unwrap().actor
            };
            if *guarding {
                att.combat.blocks = att.combat.blocks.saturating_add(1);
            } else {
                att.combat.hits = att.combat.hits.saturating_add(1);
                att.combat.count = att.combat.count.saturating_add(h.numhits);
            }
            if let Some(idx) = sources[i] {
                let x = &mut self.projectiles[idx];
                att.combat.projectile_event = Some(crate::combat::ProjectileEvent {
                    id: x.id,
                    kind: if *guarding { 1 } else { 2 },
                    tick: self.tick,
                });
                x.hits_left -= 1;
                if x.hits_left <= 0 && x.remove_on_hit {
                    x.finish(x.hit_action, &self.programs[i]);
                } else {
                    x.hitpause = if *guarding {
                        h.guard.pause[0]
                    } else {
                        h.pause[0]
                    };
                    x.cooldown = x.miss_time;
                }
            } else {
                att.combat.guarded_contact = *guarding;
                att.combat.contact = 1;
                if let Some(hit) = &mut att.combat.attack {
                    hit.consumed = true;
                    hit.attr = h.attr;
                }
                att.combat.pause = if *guarding {
                    h.guard.pause[0]
                } else {
                    h.pause[0]
                };
            }
            let power = if *guarding { h.guard.power } else { h.power };
            let root = &mut self.actors[i];
            root.power = root.power.saturating_add(power[0]).clamp(0, root.power_max);
        }
        for (i, candidate) in candidates.into_iter().enumerate() {
            let Some((h, id, air, guarding)) = candidate else {
                continue;
            };
            let j = 1 - i;
            // The stage screen margin, not the camera center or the physical wall,
            // determines whether an authored corner recoil starts.
            let x = self.x_world(j);
            let at_edge = (x - edge_bounds.0).abs() < 5. || (x - edge_bounds.1).abs() < 5.;
            if sources[i].is_none() && at_edge {
                let mode = if guarding {
                    3 + usize::from(air)
                } else if self.actors[j].state_type == 'l' {
                    2
                } else {
                    usize::from(air)
                };
                let recoil =
                    h.corner_push[mode] * f64::from(hit_facing[i]) * self.scales[h.p1_owner]
                        / self.scales[i];
                let a = if entities[i] < 2 {
                    &mut self.actors[i]
                } else {
                    &mut self.helpers.get_mut(&entities[i]).unwrap().actor
                };
                a.corner_recoil = recoil;
            }
            // Snapshot contact axes before state changes, facing changes or push.
            let origin = origins[i];
            let mut position = self.actors[j].position.map(|v| v * self.scales[j]);
            let mut relative = [
                (position[0] - origin[0]) * f64::from(hit_facing[i]),
                position[1] - origin[1],
            ];
            if !guarding {
                for axis in 0..2 {
                    if let Some(min) = h.min_dist[axis] {
                        relative[axis] = relative[axis].max(min);
                    }
                    if let Some(max) = h.max_dist[axis] {
                        relative[axis] = relative[axis].min(max);
                    }
                }
                position = [
                    origin[0] + relative[0] * f64::from(hit_facing[i]),
                    origin[1] + relative[1],
                ];
            }
            if sources[i].is_none() {
                if entities[i] < 2 {
                    self.actors[i].sprpriority = h.draw_priority[0];
                } else {
                    self.helpers
                        .get_mut(&entities[i])
                        .unwrap()
                        .actor
                        .sprpriority = h.draw_priority[0];
                }
            }
            self.actors[j].sprpriority = h.draw_priority[1];
            if !guarding {
                self.explods
                    .retain(|effect| effect.entity != j || !effect.remove_on_hit);
            }
            let k = usize::from(air);
            let mut ctx = LiveContext {
                actors: Entities {
                    roots: &mut self.actors,
                    helpers: &mut self.helpers,
                    next: &mut self.next_helper,
                },
                programs: &self.programs,
                commands,
                scales: self.scales,
                audio_view: self.audio_view,
                camera_center: self.camera_center,
                edge_bounds,
                sound_events: &mut self.sound_events,
                explods: &mut self.explods,
                projectiles: &mut self.projectiles,
                common_effects: &self.common_sparks,
                pause: &mut self.pause,
                hit_sparks: &mut self.hit_sparks,
                tick: self.tick,
                initializing: false,
                round_state: self.round.phase.state(),
            };
            let owner = if !guarding && h.p2_state >= 0 {
                h.p2_owner
            } else {
                j
            };
            if request_state_owned(&self.programs[owner], &mut ctx, j, owner, id, Some(0), None)
                .is_err()
            {
                continue;
            }
            if !guarding && !traded && h.p1_state >= 0 {
                let program = Arc::clone(&self.programs[h.p1_owner]);
                if request_state_owned(
                    &program,
                    &mut ctx,
                    entities[i],
                    h.p1_owner,
                    h.p1_state,
                    Some(0),
                    None,
                )
                .is_err()
                {
                    continue;
                }
            }
            if sources[i].is_none() && !guarding {
                ctx.actors[entities[i]].face(hit_facing[i]);
            }
            ctx.actors[entities[i]].target = Some(TargetLink {
                entity: j,
                hit_id: h.id,
                bind_time: if guarding { 0 } else { h.snap_time },
                offset: if !guarding && h.snap_time != 0 {
                    relative.map(|v| v / self.scales[i])
                } else {
                    [0.; 2]
                },
            });
            ctx.actors[j].target = None;
            let def = &mut ctx.actors[j];
            if !guarding && h.palette.remaining != 0 {
                def.palette_fx = h.palette;
            }
            if !guarding
                && (h.min_dist.iter().any(Option::is_some)
                    || h.max_dist.iter().any(Option::is_some))
            {
                def.position = position.map(|v| bounded(v / self.scales[j]));
            }
            let attack = f64::from(constant(&self.programs[i], "data.attack", 100).max(0));
            let defence = f64::from(constant(&self.programs[j], "data.defence", 100).max(1));
            let scaled = f64::from(if guarding { h.guard.damage } else { h.damage }) * attack
                / defence
                * def.super_damage_scale;
            let damage = if scaled > 0. {
                scaled.round().clamp(1., 100000.) as i32
            } else {
                0
            };
            let kill = if guarding { h.guard.kill } else { h.kill };
            let damage = damage.min((def.life - if kill { 0 } else { 1 }).max(0));
            def.life -= damage;
            def.combat.damage_taken = def.combat.damage_taken.saturating_add(damage as u64);
            let power = if guarding { h.guard.power } else { h.power };
            def.power = def.power.saturating_add(power[1]).clamp(0, def.power_max);
            let ratio = self.scales[i] / self.scales[j];
            // p2facing=0 preserves the victim's direction; +/-1 is
            // relative to the final attack direction, not the pre-turn axis.
            if !guarding {
                match h.p2_facing {
                    1 => def.face(-hit_facing[i]),
                    -1 => def.face(hit_facing[i]),
                    _ => {}
                }
            }
            def.ctrl = false;
            def.move_type = 'h';
            def.velocity = [0.; 2];
            def.combat.attack = None;
            def.combat.pause = 0;
            if !guarding && let Some(kind) = ctx.pause.active {
                def.pause_move[kind] = def.pause_move[kind].max(h.pause[1]);
            }
            let previous_hit = def.combat.incoming;
            let fall = !guarding
                && ((if air { h.air_fall } else { h.fall })
                    || def.life == 0
                    || h.hit_type[k] == 3
                    || (previous_hit.fall && !h.force_no_fall));
            let v = if guarding {
                h.guard.velocity[k]
            } else {
                h.velocity[k]
            };
            // HitDef velocity is authored relative to the opposite of the
            // contact direction. Actor velocities are facing-relative.
            let mut velocity = [
                bounded(v[0] * ratio * f64::from(-hit_facing[i] * def.facing)),
                bounded(v[1] * ratio),
            ];
            if fall && !air && velocity[1] == 0. {
                velocity[1] = -0.001;
            }
            let fall_data = if guarding {
                FallData::default()
            } else {
                FallData {
                    x: h.fall_data.x.map(|v| bounded(v * ratio)),
                    y: bounded(h.fall_data.y * ratio),
                    ..h.fall_data
                }
            };
            let hit_time = if guarding {
                h.guard.time
            } else if velocity[1] != 0. {
                h.time[1]
            } else {
                h.time[k]
            };
            def.combat.incoming = GetHit {
                guarded: guarding,
                ctrl_time: if guarding {
                    h.guard.ctrl_time[k]
                } else {
                    hit_time
                },
                damage,
                velocity,
                shake: if guarding {
                    h.guard.pause[1]
                } else {
                    h.pause[1]
                },
                time: hit_time as i32,
                slide: if guarding { h.guard.slide } else { h.slide },
                anim: if fall { h.fall_anim } else { h.anim[k] },
                ground_type: h.hit_type[0],
                air_type: h.hit_type[1],
                fall,
                fall_data,
                fall_time: 0,
                fall_count: previous_hit.fall_count,
                down_remaining: previous_hit.down_remaining,
                yaccel: h.yaccel * ratio,
                count: if guarding {
                    previous_hit.count
                } else {
                    h.numhits
                },
                id: h.id,
                has_attacker: true,
            };
            if guarding {
                self.stats[i].blocks = self.stats[i].blocks.saturating_add(1);
            } else {
                self.stats[i].hits = self.stats[i].hits.saturating_add(1);
            }
        }
    }
    fn resolve_projectiles(&mut self, commands: [Option<&CommandState>; 2]) {
        if !self.combat_enabled() || self.round.phase != RoundPhase::Active {
            return;
        }
        // Legacy projectile clashes use Clsn2 against Clsn2 (body boxes),
        // not the Clsn1 rectangles used for hitting fighters.
        let mut paired = [false; 128];
        for a in 0..self.projectiles.len() {
            let x = &self.projectiles[a];
            if paired[a] || !x.can_clash() {
                continue;
            }
            let Some(b) = (a + 1..self.projectiles.len()).find(|&b| {
                let y = &self.projectiles[b];
                !paired[b]
                    && y.owner != x.owner
                    && y.can_clash()
                    && (x.hit.is_some_and(|h| h.affects_enemy)
                        || y.hit.is_some_and(|h| h.affects_enemy))
                    && x.boxes(&self.programs[x.owner], self.scales[x.owner], false)
                        .any(|r| {
                            y.boxes(&self.programs[y.owner], self.scales[y.owner], false)
                                .any(|s| r.overlaps(s))
                        })
            }) else {
                continue;
            };
            paired[a] = true;
            paired[b] = true;
            let (lo, hi) = self.projectiles.split_at_mut(b);
            let x = &mut lo[a];
            let y = &mut hi[0];
            let (px, py) = (x.clash_priority, y.clash_priority);
            if px <= py {
                x.hits_left -= 1;
                y.clash_priority = (py - 1).max(0);
            }
            if py <= px {
                y.hits_left -= 1;
                x.clash_priority = (px - 1).max(0);
            }
            for x in [x, y] {
                if x.hits_left <= 0 {
                    self.actors[x.owner].combat.projectile_event =
                        Some(crate::combat::ProjectileEvent {
                            id: x.id,
                            kind: 3,
                            tick: self.tick,
                        });
                    x.finish(x.cancel_action, &self.programs[x.owner]);
                } else {
                    x.hitpause = x.hit.map_or(0, |h| h.pause[0]);
                    x.frozen = true;
                }
            }
        }
        for idx in 0..self.projectiles.len() {
            let x = &self.projectiles[idx];
            let i = x.owner;
            let Some(h) = x.hit else {
                continue;
            };
            if !x.can_clash()
                || x.cooldown != 0
                || !x
                    .boxes(&self.programs[i], self.scales[i], true)
                    .any(|a| self.collision_boxes(1 - i, false).any(|b| a.overlaps(b)))
            {
                continue;
            }
            let Some(contact) = self.contact_reaction(i, i, h, commands[1 - i], true) else {
                continue;
            };
            let mut contacts = [None, None];
            let mut sources = [None, None];
            contacts[i] = Some(contact);
            sources[i] = Some(idx);
            self.apply_contacts(contacts, sources, [0, 1], commands);
        }
        self.projectiles.retain(|x| !x.dead);
    }
    pub fn helper_world_position(&self, h: &Helper) -> (f32, f32) {
        let k = self.scales[h.root];
        (
            (h.actor.position[0] * k) as f32,
            (h.actor.position[1] * k) as f32,
        )
    }
    pub fn helpers(&self) -> impl Iterator<Item = &Helper> {
        self.helpers.values().filter(|h| !h.dead)
    }
    fn advance_helpers(&mut self, commands: [Option<&CommandState>; 2]) {
        let edge_bounds = self.trigger_edges();
        let mut next = 2;
        // Creation-order traversal permits nested helpers in the same tick.
        // Dead entries stay allocated until this pass ends, bounding even
        // recursive spawn/destroy chains and preserving stable entity IDs.
        while let Some((&i, _)) = self.helpers.range(next..).next() {
            next = i + 1;
            let h = self.helpers.get_mut(&i).unwrap();
            if h.dead || self.pause.frozen(&h.actor) {
                continue;
            }
            let root = h.root;
            let keyctrl = h.keyctrl;
            let mut evaluator = h.eval.take().unwrap();
            let mut persistence = std::mem::take(&mut h.persistence);
            let mut ctx = LiveContext {
                actors: Entities {
                    roots: &mut self.actors,
                    helpers: &mut self.helpers,
                    next: &mut self.next_helper,
                },
                programs: &self.programs,
                commands,
                scales: self.scales,
                audio_view: self.audio_view,
                camera_center: self.camera_center,
                edge_bounds,
                sound_events: &mut self.sound_events,
                explods: &mut self.explods,
                projectiles: &mut self.projectiles,
                common_effects: &self.common_sparks,
                pause: &mut self.pause,
                hit_sparks: &mut self.hit_sparks,
                tick: self.tick,
                initializing: false,
                round_state: self.round.phase.state(),
            };
            let p = Arc::clone(&self.programs[root]);
            let a = &mut ctx.actors[i];
            a.movement_flags = 0;
            a.palette_fx.step();
            a.move_camera = [false; 2];
            a.screen_bound = false;
            a.pos_freeze = false;
            a.width_edge = [0.; 2];
            a.width_player = [0.; 2];
            a.draw_blend = None;
            a.draw_angle = 0.;
            a.draw_offset = [0.; 2];
            a.draw_scale = [1.; 2];
            ctx.actors.bind(i);
            evaluator.begin_tick(HELPER_WORK);
            let mut sched = StateScheduler {
                i,
                visits: 0,
                transitions: 0,
                exhausted: false,
                stats: &mut self.helper_stats,
                persistence: &mut persistence,
                diagnostics: &mut self.diagnostics,
                logged: &mut self.logged,
            };
            if keyctrl {
                sched.run_pass(&p, &mut evaluator, &mut ctx, -1, root);
            }
            let paused = ctx.actors[i].combat.pause > 0;
            sched.run_current(&p, &mut evaluator, &mut ctx);
            if paused && !ctx.actors.dead(i) {
                ctx.actors[i].combat.pause = ctx.actors[i].combat.pause.saturating_sub(1);
            }
            if !paused && !ctx.actors.dead(i) {
                let a = &mut ctx.actors[i];
                if !a.pos_freeze {
                    a.position[0] = bounded(a.position[0] + a.velocity[0] * f64::from(a.facing));
                    a.position[1] = bounded(a.position[1] + a.velocity[1]);
                }
                if ctx.pause.active != Some(1) {
                    step_corner_recoil(a, self.scales[root]);
                }
                if a.screen_bound {
                    let scale = self.scales[root];
                    let lo = edge_bounds.0 / scale + a.width_edge[usize::from(a.facing > 0)];
                    let hi = edge_bounds.1 / scale - a.width_edge[usize::from(a.facing < 0)];
                    if lo <= hi {
                        a.position[0] = a.position[0].clamp(lo, hi);
                    }
                }
                if a.physics == 'a' {
                    a.velocity[1] = bounded(a.velocity[1] + p.physics.gravity);
                }
                if matches!(a.physics, 's' | 'c') {
                    let j = usize::from(a.physics == 'c');
                    a.velocity[0] = bounded(a.velocity[0] * p.physics.friction[j]);
                    if a.velocity[0].abs() < p.physics.threshold[j] {
                        a.velocity[0] = 0.;
                    }
                }
                if !a.pending_entry {
                    a.time = a.time.saturating_add(1);
                }
                a.display_elapsed = a.anim_elapsed;
                a.anim_elapsed = a.anim_elapsed.saturating_add(1);
                if a.combat.contact > 0 {
                    a.combat.contact = a.combat.contact.saturating_add(1);
                }
                a.nohit_time = a.nohit_time.saturating_sub(1);
                if let Some(k) = ctx.pause.active {
                    a.pause_move[k] = a.pause_move[k].saturating_sub(1);
                }
                ctx.actors.bind(i);
                if let Some(b) = ctx.actors.helpers.get_mut(&i).unwrap().binding.as_mut() {
                    if b.time > 0 {
                        b.time -= 1;
                    }
                }
            }
            evaluator.end_tick();
            let h = ctx.actors.helpers.get_mut(&i).unwrap();
            h.eval = Some(evaluator);
            h.persistence = persistence;
        }
        // Detach effects before removing their original entity. An explicit
        // RemoveExplods flag is handled at DestroySelf rather than here.
        for effect in &mut self.explods {
            if effect
                .target()
                .is_some_and(|i| i >= 2 && self.helpers.get(&i).is_none_or(|h| h.dead))
            {
                effect.anchor = ExplodAnchor::World;
                effect.bindtime = 0;
            }
        }
        self.helpers.retain(|_, h| !h.dead);
    }
    pub fn set_common_sparks(&mut self, actions: Arc<BTreeMap<i32, Animation>>) {
        self.common_sparks = actions;
        self.hit_sparks.retain(|s| !s.reference.common);
    }
    pub fn hit_sparks(&self) -> &[HitSpark] {
        &self.hit_sparks
    }
    fn spawn_hit_spark(&mut self, entity: usize, reference: SparkRef, xy: [f64; 2]) {
        let (i, a) = if entity < 2 {
            (entity, &self.actors[entity])
        } else {
            let h = &self.helpers[&entity];
            (h.root, &h.actor)
        };
        let animation = if reference.common {
            self.common_sparks.get(&reference.action)
        } else {
            self.programs[i].action(reference.action)
        };
        let Some(animation) = animation else {
            return;
        };
        let duration = animation
            .finite_duration()
            .unwrap_or(HIT_SPARK_MAX_TICKS)
            .min(HIT_SPARK_MAX_TICKS);
        if duration == 0 {
            return;
        }
        let j = 1 - i;
        let b = &self.actors[j];
        let edge = self.programs[j].physics.width(b, -a.facing) * self.scales[j];
        let position = [
            bounded(b.position[0] * self.scales[j] - (edge + xy[0]) * f64::from(a.facing)),
            bounded(a.position[1] * self.scales[i] + xy[1]),
        ];
        if self.hit_sparks.len() == HIT_SPARK_LIMIT {
            self.hit_sparks.remove(0);
        }
        self.hit_sparks.push(HitSpark {
            owner: i,
            reference,
            position,
            facing: a.facing,
            palette: a.palette,
            elapsed: 0,
            duration,
        });
    }
    fn spawn_projectile_spark(
        &mut self,
        i: usize,
        reference: SparkRef,
        xy: [f64; 2],
        origin: [f64; 2],
        facing: i8,
    ) {
        let Some(animation) = (if reference.common {
            self.common_sparks.get(&reference.action)
        } else {
            self.programs[i].action(reference.action)
        }) else {
            return;
        };
        let duration = animation
            .finite_duration()
            .unwrap_or(HIT_SPARK_MAX_TICKS)
            .min(HIT_SPARK_MAX_TICKS);
        if duration == 0 {
            return;
        }
        if self.hit_sparks.len() == HIT_SPARK_LIMIT {
            self.hit_sparks.remove(0);
        }
        self.hit_sparks.push(HitSpark {
            owner: i,
            reference,
            position: [
                bounded(origin[0] + xy[0] * f64::from(facing)),
                bounded(origin[1] + xy[1]),
            ],
            facing,
            palette: self.actors[i].palette,
            elapsed: 0,
            duration,
        });
    }
    pub fn explod_palette_effect(&self, effect: &Explod) -> crate::stage_scene::ColorFx {
        if effect.common || effect.ownpal {
            return Default::default();
        }
        if effect.entity < 2 {
            self.actors[effect.entity].palette_effect()
        } else {
            self.helpers
                .get(&effect.entity)
                .map(|h| h.actor.palette_effect())
                .unwrap_or_default()
        }
    }
    pub fn projectile_collision_boxes(&self, attack: bool) -> impl Iterator<Item = WorldBox> + '_ {
        self.projectiles
            .iter()
            .filter(|x| !x.dead && !x.removing && x.hits_left > 0 && x.hit.is_some())
            .flat_map(move |x| x.boxes(&self.programs[x.owner], self.scales[x.owner], attack))
    }
    pub fn projectiles(&self) -> &[ProjectileVisual] {
        &self.projectiles
    }
    pub fn explods(&self) -> &[Explod] {
        &self.explods
    }
    // Run the bind after the owner integrates, before the victim executes.
    // Post-tick rebinding used to erase the victim's own reaction offsets.
    fn apply_target_bind(&mut self, i: usize) -> bool {
        let attacker = if i < 2 {
            &self.actors[i]
        } else {
            &self.helpers[&i].actor
        };
        let Some(link) = attacker.target else {
            return false;
        };
        let j = link.entity;
        if j >= 2 || self.actors[j].move_type != 'h' {
            if i < 2 {
                self.actors[i].target = None;
            } else {
                self.helpers.get_mut(&i).unwrap().actor.target = None;
            }
            return false;
        }
        if link.bind_time == 0 {
            return false;
        }
        let root = if i < 2 { i } else { self.helpers[&i].root };
        let (pos, vel, facing) = if i < 2 {
            let (lo, hi) = self.axis_bounds(i);
            self.actors[i].position[0] = self.x_world(i).clamp(lo, hi) / self.scales[i];
            let a = &self.actors[i];
            (a.position, a.velocity, a.facing)
        } else {
            let a = &self.helpers[&i].actor;
            (a.position, a.velocity, a.facing)
        };
        let ratio = self.scales[root] / self.scales[j];
        let target = &mut self.actors[j];
        target.position = [
            bounded((pos[0] + link.offset[0] * f64::from(facing)) * ratio),
            bounded((pos[1] + link.offset[1]) * ratio),
        ];
        target.velocity = [
            vel[0] * f64::from(facing * target.facing) * ratio,
            vel[1] * ratio,
        ];
        target.pos_freeze = true;
        if link.bind_time > 0 {
            let a = if i < 2 {
                &mut self.actors[i]
            } else {
                &mut self.helpers.get_mut(&i).unwrap().actor
            };
            a.target.as_mut().unwrap().bind_time -= 1;
        }
        true
    }
    /// Input history is always sampled; the final pause window retains commands.
    pub fn end_command_buffer(&self, i: usize) -> bool {
        self.pause.next().is_some_and(|k| {
            self.actors[i].pause_move[k] == 0
                && self.pause.slots[k].remaining.saturating_sub(1) < self.pause.slots[k].end_buffer
        })
    }
    pub fn hidden_stage_layers(&self) -> [bool; 2] {
        let flags = self
            .actors
            .iter()
            .chain(self.helpers().map(|h| &h.actor))
            .fold(0u16, |f, a| f | a.movement_flags);
        [flags & NO_BG != 0, flags & NO_FG != 0]
    }
    pub fn background_palette(&self) -> crate::stage_scene::ColorFx {
        self.pause.background_fx.sample()
    }
    pub fn all_palette(&self) -> crate::stage_scene::ColorFx {
        self.pause.all_fx.sample()
    }
    pub fn screen_shake(&self) -> f32 {
        self.pause.shake.offset()
    }
    pub fn environment_color(&self) -> Option<([u8; 3], bool)> {
        (self.pause.env.remaining != 0).then_some((self.pause.env.color, self.pause.env.under))
    }
    pub fn script_zoom(&self) -> Option<ScriptZoom> {
        self.pause.zoom
    }
    pub fn background_paused(&self) -> bool {
        self.pause.active.is_some() && self.pause.current.background
    }
    pub fn darken_owner(&self) -> Option<usize> {
        if self.pause.active == Some(1) && self.pause.current.remaining > 0 {
            self.pause.current.darken_owner
        } else {
            None
        }
    }
    /// Selected kind and post-decrement remaining ticks, for diagnostics.
    pub fn active_pause(&self) -> Option<(bool, u32)> {
        self.pause
            .active
            .map(|k| (k == 1, self.pause.current.remaining))
    }
    pub fn advance(&mut self, commands: [Option<&CommandState>; 2]) {
        self.pause.begin();
        if self.pause.active.is_none() {
            self.begin_round_tick();
        }
        let frozen: [bool; 2] = self.actors.each_ref().map(|a| self.pause.frozen(a));
        let edge_bounds = self.trigger_edges();
        let paused = std::array::from_fn(|i| self.actors[i].combat.pause > 0);
        advance_explods(
            &mut self.explods,
            &self.programs,
            paused,
            &self.common_sparks,
            self.pause.active,
        );
        self.hit_sparks.retain_mut(|spark| {
            spark.elapsed = spark.elapsed.saturating_add(1);
            spark.elapsed < spark.duration
        });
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
        for (i, a) in self.actors.iter_mut().enumerate() {
            // PalFX ticks independently of local hitpause, but a global pause
            // stops the owner unless that actor has remaining move allowance.
            if !frozen[i] {
                a.palette_fx.step();
            }
            if paused[i] || frozen[i] {
                continue;
            }
            a.push = true;
            a.screen_bound = true;
            a.move_camera = [true; 2];
            a.turned = false;
            a.pos_freeze = false;
            a.width_edge = [0.; 2];
            a.width_player = [0.; 2];
            a.draw_blend = None;
            a.draw_angle = 0.;
            a.draw_offset = [0.; 2];
            a.draw_scale = [1.; 2];
        }
        // Attackers execute before defenders. In particular a P2 throw
        // must issue TargetState/TargetBind before the P1 victim runs.
        let root_order = if (self.actors[1].target.is_some() && self.actors[0].move_type == 'h')
            || (self.actors[1].move_type == 'a' && self.actors[0].move_type != 'a')
        {
            [1, 0]
        } else {
            [0, 1]
        };
        let mut bound = false;
        let helper_binds: Vec<_> = self
            .helpers
            .iter()
            .filter(|(_, h)| !h.dead && h.actor.target.is_some())
            .map(|(&i, _)| i)
            .collect();
        for i in helper_binds {
            bound |= self.apply_target_bind(i);
        }
        for i in root_order {
            if frozen[i] {
                continue;
            }
            let p = Arc::clone(&self.programs[i]);
            let mut ctx = LiveContext {
                actors: Entities {
                    roots: &mut self.actors,
                    helpers: &mut self.helpers,
                    next: &mut self.next_helper,
                },
                programs: &self.programs,
                commands,
                scales: self.scales,
                audio_view: self.audio_view,
                camera_center: self.camera_center,
                edge_bounds,
                sound_events: &mut self.sound_events,
                explods: &mut self.explods,
                projectiles: &mut self.projectiles,
                common_effects: &self.common_sparks,
                pause: &mut self.pause,
                hit_sparks: &mut self.hit_sparks,
                tick: self.tick,
                initializing: false,
                round_state: self.round.phase.state(),
            };
            let e = &mut self.eval[i];
            e.begin_tick(MAX_WORK);
            let mut sched = StateScheduler {
                i,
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
            let paused = ctx.actors[i].combat.pause > 0;
            if !paused
                && ctx.actors[i].state_owner == i
                && self.round.phase == RoundPhase::Active
                && let Some((id, brake)) = native_action(
                    &p,
                    &ctx.actors[i],
                    commands[i],
                    guard_distance(
                        ctx.actors.roots,
                        ctx.programs,
                        ctx.scales,
                        ctx.projectiles,
                        ctx.actors.helpers,
                        i,
                    ),
                )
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
                if state == -2 || ctx.actors[i].state_owner == i {
                    sched.run_pass(&p, e, &mut ctx, state, i);
                }
            }
            sched.run_current(&p, e, &mut ctx);
            if paused {
                ctx.actors[i].combat.pause = ctx.actors[i].combat.pause.saturating_sub(1);
                e.end_tick();
                bound |= self.apply_target_bind(i);
                continue;
            }
            // Common-state housekeeping is engine-owned in the legacy runtime.
            // The common CNS defines the get-up animation and its exit, but
            // need not explicitly change 5110 to 5120. Run authored controllers
            // first, so a custom transition or death has precedence.
            if ctx.actors[i].combat.enabled && ctx.actors[i].state_owner == i {
                let a = &mut ctx.actors[i];
                if a.state == 140
                    && ctx.programs[a.anim_owner]
                        .action(a.anim)
                        .is_some_and(|anim| anim.anim_time(a.anim_elapsed) == 0)
                {
                    let dest = match a.state_type {
                        'c' => 11,
                        'a' => 51,
                        _ => 0,
                    };
                    match request_state(&p, &mut ctx, i, dest, None, None) {
                        Ok(()) => {
                            sched.stats.transitions += 1;
                            sched.run_current(&p, e, &mut ctx);
                        }
                        Err(error) => sched.warn(
                            usize::MAX - 5,
                            format!("native guard-end StateDef {dest}: {error}"),
                        ),
                    }
                }
                let a = &mut ctx.actors[i];
                let delay = constant(&p, "data.liedown.time", 60).max(0) as u32;
                if a.move_type != 'h'
                    || guard_state(a.state)
                    || matches!(a.state, 5120 | 5200 | 5210) && a.time == 0
                {
                    a.super_damage_scale = 1.;
                }
                if a.move_type != 'h' {
                    a.combat.incoming.fall = false;
                    a.combat.incoming.id = 0;
                    a.combat.incoming.has_attacker = false;
                    a.combat.incoming.fall_count = 0;
                    a.combat.incoming.down_remaining = delay;
                    a.combat.incoming.shake = 0;
                } else {
                    if matches!(a.state, 5070 | 5100) && a.time == 0 {
                        let h = &mut a.combat.incoming;
                        if a.state == 5100 && h.fall_count > 0 {
                            h.down_remaining /= 2;
                        }
                        h.fall_count = h.fall_count.saturating_add(1);
                    }
                    if a.state == 5110 {
                        if a.combat.incoming.down_remaining > 0 {
                            a.combat.incoming.down_remaining -= 1;
                        } else if a.life > 0 && a.time > 0 {
                            match request_state(&p, &mut ctx, i, 5120, None, None) {
                                Ok(()) => {
                                    ctx.actors[i].combat.incoming.down_remaining = delay;
                                    sched.stats.transitions += 1;
                                    sched.run_current(&p, e, &mut ctx);
                                }
                                Err(error) => sched.warn(
                                    usize::MAX - 4,
                                    format!("native get-up StateDef 5120: {error}"),
                                ),
                            }
                        }
                    }
                }
            }
            // Integrate once per tick. State 105 owns its scripted landing.
            let a = &mut ctx.actors[i];
            if !a.pos_freeze {
                a.position[0] = bounded(a.position[0] + a.velocity[0] * f64::from(a.facing));
                a.position[1] = bounded(a.position[1] + a.velocity[1]);
            }
            if ctx.pause.active != Some(1) {
                step_corner_recoil(a, self.scales[i]);
            }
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
            let landed = a.state_owner == i
                && a.physics == 'a'
                && a.state != 105
                && (!a.combat.enabled || a.move_type != 'h')
                && a.position[1] >= 0.
                && a.velocity[1] > 0.;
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
            if a.combat.enabled {
                if a.combat.contact != 0 {
                    a.combat.contact = a.combat.contact.saturating_add(1);
                }
                if a.move_type == 'h' && a.combat.incoming.fall {
                    a.combat.incoming.fall_time = a.combat.incoming.fall_time.saturating_add(1);
                }
                if a.combat.incoming.shake > 0 {
                    a.combat.incoming.shake -= 1;
                }
                if a.combat.incoming.shake == 0 && a.combat.incoming.time >= 0 {
                    a.combat.incoming.time -= 1;
                }
                // Damage has been applied at contact; its incoming query is
                // visible for the first defender update, not every later tick.
                a.combat.incoming.damage = 0;
            }
            if let Some(k) = ctx.pause.active {
                a.pause_move[k] = a.pause_move[k].saturating_sub(1);
            } else if a.move_type == 'h' {
                a.pause_move = [0; 2];
            }
            e.end_tick();
            bound |= self.apply_target_bind(i);
        }
        self.clamp_axes();
        if !bound
            && !frozen.iter().any(|p| *p)
            && self.actors.iter().all(|a| a.screen_bound)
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
        if !bound && !paused.iter().any(|p| *p) && !frozen.iter().any(|p| *p) {
            self.push_grounded(order);
        }
        for i in 0..2 {
            if frozen[i] {
                continue;
            }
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
        for a in &mut self.actors {
            a.nohit_time = a.nohit_time.saturating_sub(1);
        }
        // Collision remains live for already-armed HitDefs while a scripted
        // pause freezes state execution. The invulnerability timer protects
        // a SuperPause issuer; neither pause kind invents blanket immunity.
        self.resolve_hits(commands, paused);
        self.advance_helpers(commands);
        self.resolve_helper_hits(commands);
        advance_projectiles(
            &mut self.projectiles,
            &self.programs,
            self.pause.active,
            self.bounds,
        );
        self.resolve_projectiles(commands);
        for effect in &mut self.explods {
            if effect.bindtime != 0 && effect.target().is_some() && effect.advanced {
                let target = effect.target().unwrap();
                let origin = if target < 2 {
                    self.actors[target]
                        .position
                        .map(|v| v * self.scales[target])
                } else if let Some(h) = self.helpers.get(&target) {
                    h.actor.position.map(|v| v * self.scales[h.root])
                } else {
                    continue;
                };
                effect.relocate(origin);
                if effect.bindtime > 0 {
                    effect.bindtime -= 1;
                }
            }
        }
        for (i, a) in self.actors.iter_mut().enumerate() {
            if paused[i] || frozen[i] {
                continue;
            }
            for f in a.combat.filters.iter_mut().flatten() {
                if f.remaining != u32::MAX {
                    f.remaining = f.remaining.saturating_sub(1);
                }
            }
        }
        self.tick = self.tick.saturating_add(1);
        if self.pause.active.is_none() {
            self.round.end();
        }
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
