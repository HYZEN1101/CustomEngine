//! Deterministic, allocation-free command matching at simulation tick boundaries.
//! This independent input layer does not execute character state controllers.
use crate::script::{
    CharacterScripts, CommandAtom, CommandSequence, Direction, InputKey, SectionKind,
};
use std::{collections::BTreeMap, fmt, sync::Arc};

pub const BUTTONS: [char; 10] = ['a', 'b', 'c', 'x', 'y', 'z', 's', 'd', 'w', 'm'];
pub const MAX_PATTERNS: usize = 4096;
pub const MAX_STEPS: usize = 32768;
const MAX_NAME_BYTES: usize = 512;
const DIR_MASK: u32 = 0xffff;
const KEY_COUNT: usize = 26;

pub fn button_bit(key: char) -> u16 {
    BUTTONS.iter().position(|&c| c == key).map_or(0, |i| 1 << i)
}

/// Absolute screen directions and physical logical fighting-game buttons.
/// Opposite direction cancellation happens in the input router.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InputFrame {
    pub x: i8,
    pub y: i8, // up = -1
    pub buttons: u16,
}
impl InputFrame {
    pub fn held(self, facing: i8) -> String {
        let (x, y) = (
            self.x.signum() * if facing < 0 { -1 } else { 1 },
            self.y.signum(),
        );
        let dir = match (x, y) {
            (0, -1) => "U",
            (0, 1) => "D",
            (1, 0) => "F",
            (-1, 0) => "B",
            (1, -1) => "UF",
            (-1, -1) => "UB",
            (1, 1) => "DF",
            (-1, 1) => "DB",
            _ => "N",
        };
        let mut s = dir.to_owned();
        for b in BUTTONS {
            if self.buttons & button_bit(b) != 0 {
                s.push('+');
                s.push(b);
            }
        }
        s
    }
    fn mask(self, facing: i8) -> u32 {
        let x = self.x.signum() * if facing < 0 { -1 } else { 1 };
        let y = self.y.signum();
        let d = match (x, y) {
            (0, -1) => Some(0),
            (0, 1) => Some(1),
            (1, 0) => Some(2),
            (-1, 0) => Some(3),
            (1, -1) => Some(4),
            (-1, -1) => Some(5),
            (1, 1) => Some(6),
            (-1, 1) => Some(7),
            _ => None,
        };
        let mut m = u32::from(self.buttons & 0x3ff) << 16;
        if let Some(d) = d {
            m |= (1 << d) | (1 << (d + 8));
        }
        if y < 0 {
            m |= 1 << 8;
        } else if y > 0 {
            m |= 1 << 9;
        }
        if x > 0 {
            m |= 1 << 10;
        } else if x < 0 {
            m |= 1 << 11;
        }
        m
    }
}
fn key_index(atom: CommandAtom, remap: &[Option<char>; 10]) -> Result<usize, String> {
    Ok(match atom.key {
        InputKey::Direction(d) => {
            let i = match d {
                Direction::U => 0,
                Direction::D => 1,
                Direction::F => 2,
                Direction::B => 3,
                Direction::UF => 4,
                Direction::UB => 5,
                Direction::DF => 6,
                Direction::DB => 7,
            };
            i + if atom.multi_direction { 8 } else { 0 }
        }
        InputKey::Button(c) => {
            // The parser guarantees an authored supported button.
            let i = BUTTONS.iter().position(|&b| b == c).unwrap();
            let mapped = remap[i].ok_or_else(|| format!("Invalid CMD button remap for {c:?}"))?;
            16 + BUTTONS.iter().position(|&b| b == mapped).unwrap()
        }
    })
}

/// Accept a single physical button, or a single button followed by
/// whitespace and a lone dash (a stray separator found in legacy files).
/// Do not reinterpret concatenated names, numbers or arbitrary suffixes.
fn parse_remap(value: &str) -> Option<(char, bool)> {
    let mut words = value.split_whitespace();
    let key = words.next()?;
    let c = key.chars().next()?;
    if key.len() != 1 || !BUTTONS.contains(&c) {
        return None;
    }
    match (words.next(), words.next()) {
        (None, None) => Some((c, false)),
        (Some("-"), None) => Some((c, true)),
        _ => None,
    }
}

#[derive(Clone, Debug)]
struct Chord {
    press: u32,
    hold: u32,
    release: u32,
    charge: Vec<(usize, u32)>,
    strict: bool,
}
impl Chord {
    fn compile(atoms: &[CommandAtom], remap: &[Option<char>; 10]) -> Result<Self, String> {
        let mut c = Self {
            press: 0,
            hold: 0,
            release: 0,
            charge: Vec::new(),
            strict: false,
        };
        for atom in atoms {
            let i = key_index(*atom, remap)?;
            let b = 1 << i;
            c.strict |= atom.strict;
            if let Some(t) = atom.release {
                if atom.hold {
                    return Err("Combined hold and release on one atom".into());
                }
                c.release |= b;
                if t > 0 {
                    c.charge.push((i, t));
                }
            } else if atom.hold {
                c.hold |= b;
            } else {
                c.press |= b;
            }
        }
        if (c.press | c.hold) & c.release != 0 {
            return Err("Chord presses/holds and releases the same key".into());
        }
        // A chord cannot require two mutually exclusive exact directions.
        // Authored diagonals (DF) or directional families ($D+$F) are valid.
        let mut down_possible = false;
        let mut before_possible = false;
        let down = (c.press | c.hold) & DIR_MASK;
        let release = c.release & DIR_MASK;
        for x in -1..=1 {
            for y in -1..=1 {
                let mask = InputFrame { x, y, buttons: 0 }.mask(1);
                down_possible |= mask & down == down && mask & release == 0;
                before_possible |= mask & release == release;
            }
        }
        if !down_possible || !before_possible {
            return Err("Chord requires mutually exclusive directions".into());
        }
        Ok(c)
    }
    fn matches(&self, e: &Edges) -> bool {
        let down = self.press | self.hold;
        (e.down & down) == down
            && (self.press == 0 || e.pressed & self.press != 0)
            && (e.released & self.release) == self.release
            && self.charge.iter().all(|&(i, t)| e.duration[i] >= t)
    }
    fn hold_only(&self) -> bool {
        self.press == 0 && self.release == 0
    }
    // A direction release and its next direction can occur on one tick.
    // A held prefix or a direction-to-button transition can also share a tick.
    // Two repeated tap steps cannot reuse a single edge.
    fn same_tick_after(&self, prev: &Self) -> bool {
        prev.hold_only()
            || (prev.release != 0
                && self.release & prev.release == 0
                && self.press & prev.press == 0)
            || (prev.press != 0
                && prev.press & !DIR_MASK == 0
                && self.press != 0
                && self.press & DIR_MASK == 0
                && self.release == 0)
    }
}
#[derive(Clone, Debug)]
struct Pattern {
    name: usize,
    steps: Vec<Chord>,
    time: u32,
    buffer: u32,
    offset: usize,
}
#[derive(Clone, Debug, Default)]
pub struct CompileStats {
    pub authored: usize,
    pub ready: usize,
    pub names: usize,
    pub steps: usize,
    pub issues: usize,
    pub recovered_remaps: usize,
    pub invalid_remaps: usize,
}
impl fmt::Display for CompileStats {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}/{} command definitions ready, {} unique names, {} steps, {} issues, {} recovered remaps, {} invalid remaps",
            self.ready,
            self.authored,
            self.names,
            self.steps,
            self.issues,
            self.recovered_remaps,
            self.invalid_remaps
        )
    }
}
#[derive(Clone, Debug, Default)]
pub struct CommandBank {
    pub stats: CompileStats,
    pub diagnostics: Vec<String>,
    pub remap_diagnostics: Vec<String>,
    names: Vec<String>,
    lookup: BTreeMap<String, usize>,
    patterns: Vec<Pattern>,
}
impl CommandBank {
    fn insert(
        &mut self,
        name: &str,
        seq: &CommandSequence,
        time: u32,
        buffer: u32,
        remap: &[Option<char>; 10],
    ) -> Result<(), String> {
        if name.len() > MAX_NAME_BYTES
            || seq.is_empty()
            || seq.len() > 256
            || self.patterns.len() >= MAX_PATTERNS
            || self.stats.steps + seq.len() > MAX_STEPS
        {
            return Err("Command definition/name/step budget exceeded".into());
        }
        let steps: Vec<_> = seq
            .iter()
            .map(|c| Chord::compile(c, remap))
            .collect::<Result<_, _>>()?;
        let id = if let Some(&i) = self.lookup.get(name) {
            i
        } else {
            let i = self.names.len();
            self.names.push(name.to_owned());
            self.lookup.insert(name.to_owned(), i);
            i
        };
        let offset = self.stats.steps;
        self.stats.steps += steps.len();
        // A single held chord is a current-input predicate, not a
        // buffered tap. Do not prolong it after the physical release.
        let buffer = if steps.len() == 1 && steps[0].hold_only() {
            1
        } else {
            buffer.max(1)
        };
        self.patterns.push(Pattern {
            name: id,
            steps,
            time,
            buffer,
            offset,
        });
        self.stats.ready += 1;
        self.stats.names = self.names.len();
        Ok(())
    }
    /// Used by tests and headless traces; input atoms are parsed by the same
    /// source parser as imported CMD files.
    pub fn add(&mut self, name: &str, raw: &str, time: u32, buffer: u32) -> Result<(), String> {
        self.stats.authored += 1;
        let result = crate::script::parse_sequence(raw)
            .and_then(|s| self.insert(name, &s, time, buffer, &BUTTONS.map(Some)));
        if let Err(e) = &result {
            self.warn(format!("{name}: {e}"));
        }
        result
    }
    fn warn(&mut self, message: String) {
        self.stats.issues += 1;
        if self.diagnostics.len() < 64 {
            self.diagnostics.push(message);
        }
    }
    fn remap_notice(&mut self, message: String, recovered: bool) {
        if recovered {
            self.stats.recovered_remaps += 1;
        } else {
            self.stats.invalid_remaps += 1;
        }
        if self.remap_diagnostics.len() < 64 {
            self.remap_diagnostics.push(message);
        }
    }
    pub fn compile(scripts: &CharacterScripts, cancel: &impl Fn() -> bool) -> Result<Self, String> {
        let mut bank = Self::default();
        // Read each file's remap just once. Invalid remaps block affected
        // definitions instead of silently mapping a different button.
        let mut remaps = Vec::with_capacity(scripts.files.len());
        for f in &scripts.files {
            if cancel() {
                return Err("Cancelled".into());
            }
            let mut remap = BUTTONS.map(Some);
            for section in &f.sections {
                if section.kind != SectionKind::Remap {
                    continue;
                }
                for row in f.rows(section) {
                    let Some(key) = f.key(row) else { continue };
                    let Some(i) = BUTTONS
                        .iter()
                        .position(|c| key.len() == 1 && key.starts_with(*c))
                    else {
                        continue;
                    };
                    let value = f.value(row).trim();
                    if let Some((c, recovered)) = parse_remap(value) {
                        remap[i] = Some(c);
                        if recovered {
                            bank.remap_notice(format!("{}:{}: Recovered remap {key} = {c} (ignored isolated trailing dash)", f.path.display(), row.line), true);
                        }
                    } else {
                        remap[i] = None;
                        let excerpt: String = value.chars().take(80).collect();
                        bank.remap_notice(format!("{}:{}: Invalid remap {key} = {excerpt:?}; only definitions using {key:?} are blocked", f.path.display(), row.line), false);
                    }
                }
            }
            remaps.push(remap);
        }
        for at in &scripts.commands {
            if cancel() {
                return Err("Cancelled".into());
            }
            bank.stats.authored += 1;
            let Some((f, s)) = scripts.section(*at) else {
                bank.warn("Invalid command source reference".into());
                continue;
            };
            let result = f.command_spec(s).and_then(|spec| {
                let remap = &remaps[at.file];
                bank.insert(
                    spec.name,
                    &spec.sequence,
                    spec.time.or(spec.default_time).unwrap_or(15),
                    spec.buffer_time.or(spec.default_buffer_time).unwrap_or(1),
                    remap,
                )
            });
            if let Err(e) = result {
                bank.warn(format!("{}:{}: {}", f.path.display(), s.line, e));
            }
        }
        Ok(bank)
    }
    pub fn names(&self) -> &[String] {
        &self.names
    }
}

#[derive(Clone, Copy, Default)]
struct Progress {
    start: u64,
} // zero means absent, tick numbering begins at one
struct Edges {
    down: u32,
    pressed: u32,
    released: u32,
    duration: [u32; KEY_COUNT],
}
impl Edges {
    fn changed(&self) -> bool {
        self.pressed | self.released != 0
    }
}
/// Per-player mutable state. Shared immutable definitions, separate charge,
/// progress, buffers and physical input history. No per-tick heap allocation.
pub struct CommandState {
    bank: Arc<CommandBank>,
    prefixes: Vec<Progress>,
    until: Vec<u64>,
    held: Vec<bool>,
    matched: Vec<u64>,
    fresh: Vec<usize>,
    recent: Vec<usize>,
    last_tick: u64,
    tick: u64,
    previous: InputFrame,
    facing: i8,
    counters: [u32; KEY_COUNT],
    armed: bool,
    up_edge: bool,
}
impl CommandState {
    pub fn new(bank: Arc<CommandBank>) -> Self {
        let prefixes = vec![Progress::default(); bank.stats.steps];
        let until = vec![0; bank.stats.names];
        let matched = vec![0; bank.stats.names];
        let fresh = Vec::with_capacity(bank.stats.names);
        let recent = Vec::with_capacity(bank.stats.names);
        Self {
            bank,
            prefixes,
            held: vec![false; until.len()],
            until,
            matched,
            fresh,
            recent,
            last_tick: 0,
            tick: 0,
            previous: InputFrame::default(),
            facing: 1,
            counters: [0; KEY_COUNT],
            armed: true,
            up_edge: false,
        }
    }
    pub fn reset(&mut self) {
        self.prefixes.fill(Progress::default());
        self.until.fill(0);
        self.held.fill(false);
        self.matched.fill(0);
        self.fresh.clear();
        self.recent.clear();
        self.tick = 0;
        self.last_tick = 0;
        self.previous = InputFrame::default();
        self.facing = 1;
        self.counters.fill(0);
        self.armed = true;
        self.up_edge = false;
    }
    /// Lose focus or input routing: discard sequences and charges. Rebase on
    /// the next sample so a key held while unfocused cannot synthesize a tap.
    pub fn rebase(&mut self) {
        self.reset();
        self.armed = false;
    }
    pub fn bank(&self) -> &CommandBank {
        &self.bank
    }
    pub fn tick(&self) -> u64 {
        self.tick
    }
    /// Native locomotion uses physical directions, not authored command names.
    pub fn input(&self) -> InputFrame {
        self.previous
    }
    pub fn up_pressed(&self) -> bool {
        self.up_edge
    }
    pub fn active(&self, name: &str) -> bool {
        self.tick != 0
            && self
                .bank
                .lookup
                .get(name)
                .is_some_and(|&i| self.held[i] || self.until[i] >= self.tick)
    }
    pub fn active_names(&self) -> impl Iterator<Item = &str> {
        self.bank
            .names
            .iter()
            .enumerate()
            .filter(move |(i, _)| self.tick != 0 && (self.held[*i] || self.until[*i] >= self.tick))
            .map(|(_, s)| s.as_str())
    }
    pub fn new_names(&self) -> impl Iterator<Item = &str> {
        self.fresh.iter().map(|&i| self.bank.names[i].as_str())
    }
    pub fn recent_names(&self) -> impl Iterator<Item = &str> {
        self.recent.iter().map(|&i| self.bank.names[i].as_str())
    }
    pub fn recent_age(&self) -> Option<u64> {
        (self.last_tick != 0).then(|| self.tick - self.last_tick)
    }
    pub fn advance(&mut self, input: InputFrame, facing: i8) {
        self.advance_with_hitpause(input, facing, false);
    }
    /// Input history still records physical frames during hitpause, while
    /// a completed tap/motion's buffer is frozen. Held-only predicates
    /// remain live and expire on release even if rendering is frozen.
    pub fn advance_with_hitpause(&mut self, input: InputFrame, facing: i8, hitpause: bool) {
        self.advance_with_pause(input, facing, hitpause, false);
    }
    /// Scripted pause samples physical inputs normally. In the authored
    /// endcmdbuftime window, keep active motions alive into the next tick.
    pub fn advance_with_pause(
        &mut self,
        input: InputFrame,
        facing: i8,
        hitpause: bool,
        end_buffer: bool,
    ) {
        self.held.fill(false);
        if hitpause || end_buffer {
            for expiry in &mut self.until {
                if *expiry != 0 && *expiry >= self.tick {
                    *expiry = expiry.saturating_add(1);
                }
            }
        }
        self.tick = self.tick.saturating_add(1);
        let tick = self.tick;
        let facing = if facing < 0 { -1 } else { 1 };
        // Re-express the previous physical direction and charge durations in
        // current facing. Crossing sides cannot alone create a press/release.
        if self.facing != facing {
            for (a, b) in [(2, 3), (4, 5), (6, 7), (10, 11), (12, 13), (14, 15)] {
                self.counters.swap(a, b);
            }
            // Do not carry relative motion prefixes across a facing change.
            self.prefixes.fill(Progress::default());
        }
        let down = input.mask(facing);
        let before = if self.armed {
            self.previous.mask(facing)
        } else {
            down
        };
        let edges = Edges {
            down,
            pressed: down & !before,
            released: before & !down,
            duration: self.counters,
        };
        self.facing = facing;
        self.previous = input;
        self.up_edge = edges.pressed & (1 << 8) != 0;
        self.armed = true;
        for (i, c) in self.counters.iter_mut().enumerate() {
            *c = if down & (1 << i) != 0 {
                c.saturating_add(1)
            } else {
                0
            };
        }
        self.fresh.clear();
        for pat in &self.bank.patterns {
            let mut prior = Progress::default(); // previous tick's preceding prefix
            let mut same = Progress::default(); // preceding step matched now
            let max_age = u64::from(pat.time);
            for (j, step) in pat.steps.iter().enumerate() {
                let slot = &mut self.prefixes[pat.offset + j];
                let old = *slot;
                let fresh = |p: Progress| p.start != 0 && tick - p.start <= max_age;
                let mut start = 0;
                if step.matches(&edges) {
                    if j == 0 {
                        start = tick;
                    } else {
                        let ps = &pat.steps[j - 1];
                        // A held prefix is required until its successor. A
                        // successor explicitly releasing that key may release it.
                        let required = ps.hold & !step.release;
                        if (edges.down & required) == required {
                            if fresh(prior) {
                                start = prior.start;
                            }
                            if fresh(same) && step.same_tick_after(ps) {
                                start = start.max(same.start);
                            }
                        }
                    }
                }
                // Retain the most recent valid earlier prefix. A strict next
                // step rejects unmatched intervening physical input changes.
                let strict_next = pat.steps.get(j + 1).is_some_and(|s| s.strict);
                let invalidate_waiting = strict_next && edges.changed();
                let still_held = edges.down & step.hold == step.hold;
                *slot = if start != 0 {
                    Progress { start }
                } else if fresh(old) && still_held && !invalidate_waiting {
                    old
                } else {
                    Progress::default()
                };
                prior = old;
                same = Progress { start };
                if j + 1 == pat.steps.len() && start != 0 {
                    let until = &mut self.until[pat.name];
                    // Record real completions once per name/tick. A continuous
                    // hold refreshes its buffer without flooding the log.
                    let last = &mut self.matched[pat.name];
                    if *last != tick && (!step.hold_only() || *last == 0 || *last + 1 < tick) {
                        self.fresh.push(pat.name);
                    }
                    *last = tick;
                    if pat.steps.len() == 1 && step.hold_only() {
                        self.held[pat.name] = true;
                    } else {
                        *until = (*until).max(tick.saturating_add(
                            u64::from(pat.buffer) - 1 + u64::from(hitpause || end_buffer),
                        ));
                    }
                    // Do not recycle an already completed final step as a new prefix.
                    *slot = Progress::default();
                }
            }
        }
        if !self.fresh.is_empty() {
            // Deduplicate is inherent: activating one definition extends the
            // shared name's expiry before any later definition runs.
            self.recent.clear();
            self.recent.extend_from_slice(&self.fresh);
            self.last_tick = tick;
        }
    }
}

/// Compact deterministic input trace for audits and regression fixtures.
/// E.g. D*3,DF*2,F+a,N*5; one tick unless *duration is specified.
pub fn parse_trace(raw: &str) -> Result<Vec<(InputFrame, u32)>, String> {
    if raw.len() > 16384 {
        return Err("Trace text budget exceeded".into());
    }
    let mut frames = Vec::new();
    let mut total = 0u32;
    for segment in raw.split(',') {
        let (keys, n) = if let Some((keys, duration)) = segment.trim().split_once('*') {
            let n = duration
                .trim()
                .parse::<u32>()
                .ok()
                .filter(|&v| v > 0 && v <= 3600)
                .ok_or("Trace duration must be 1..3600 ticks")?;
            (keys, n)
        } else {
            (segment, 1)
        };
        total = total.saturating_add(n);
        if total > 3600 || frames.len() >= 1024 {
            return Err("Trace exceeds 3600 ticks or 1024 segments".into());
        }
        let mut frame = InputFrame::default();
        let mut dir = false;
        for key in keys.split('+').map(str::trim) {
            let d = match key {
                "N" => Some((0, 0)),
                "U" => Some((0, -1)),
                "D" => Some((0, 1)),
                "F" => Some((1, 0)),
                "B" => Some((-1, 0)),
                "UF" => Some((1, -1)),
                "UB" => Some((-1, -1)),
                "DF" => Some((1, 1)),
                "DB" => Some((-1, 1)),
                _ => None,
            };
            if let Some((x, y)) = d {
                if dir {
                    return Err("Use one combined direction per trace segment".into());
                }
                dir = true;
                frame.x = x;
                frame.y = y;
            } else if key.len() == 1 {
                let b = button_bit(key.chars().next().unwrap());
                if b == 0 {
                    return Err(format!("Invalid trace input: {key:?}"));
                }
                frame.buttons |= b;
            } else {
                return Err(format!("Invalid trace input: {key:?}"));
            }
        }
        frames.push((frame, n));
    }
    Ok(frames)
}
