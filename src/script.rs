//! Read-only CNS/CMD/ST front end. Source text is retained once per physical
//! file; compact ranges reference it instead of allocating each expression.
//! No expression or state controller is executed by this module.
use crate::catalog::{Def, read_bounded, resolve, unquote};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    ops::Range,
    path::{Path, PathBuf},
};

pub const FILE_BYTES: usize = 8 * 1024 * 1024;
pub const TEXT_BYTES: usize = 24 * 1024 * 1024;
pub const RECORD_LIMIT: usize = 300_000;
pub const FILE_LIMIT: usize = 128;
const LINE_LIMIT: usize = 64 * 1024;
const REFERENCE_LIMIT: usize = 512;
const DIAGNOSTIC_LIMIT: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf16Le,
    Utf16Be,
    // Keep every original byte distinct rather than conflating invalid UTF-8
    // bytes into replacement characters. This is not a codepage translation.
    LegacyBytes,
}

fn decode_text(bytes: Vec<u8>) -> Result<(String, Encoding), String> {
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        let little = bytes[0] == 0xff;
        let chunks = bytes[2..].chunks_exact(2);
        if !chunks.remainder().is_empty() {
            return Err("Odd byte count in UTF-16 script".into());
        }
        let units = chunks.map(|p| {
            if little {
                u16::from_le_bytes([p[0], p[1]])
            } else {
                u16::from_be_bytes([p[0], p[1]])
            }
        });
        let text: Result<String, _> = char::decode_utf16(units).collect();
        let text = text.map_err(|_| "Invalid UTF-16 script")?;
        if text.contains('\0') {
            return Err("NUL in script".into());
        }
        return Ok((
            text,
            if little {
                Encoding::Utf16Le
            } else {
                Encoding::Utf16Be
            },
        ));
    }
    if bytes.contains(&0) || bytes.starts_with(b"PK\x03\x04") {
        return Err("Binary/archive content is not a plain-text script".into());
    }
    match String::from_utf8(bytes) {
        Ok(text) => Ok((text, Encoding::Utf8)),
        Err(e) => Ok((
            e.into_bytes().into_iter().map(char::from).collect(),
            Encoding::LegacyBytes,
        )),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Span {
    start: u32,
    len: u32,
}
impl Span {
    fn of(text: &str, part: &str) -> Self {
        Self {
            start: (part.as_ptr() as usize - text.as_ptr() as usize) as u32,
            len: part.len() as u32,
        }
    }
    fn get(self, text: &str) -> &str {
        &text[self.start as usize..(self.start + self.len) as usize]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    Constants,
    Commands,
    States,
    NumberedStates(u16),
    Common,
}
impl Role {
    fn key(key: &str) -> Option<Self> {
        match key.to_ascii_lowercase().as_str() {
            "cns" => Some(Self::Constants),
            "cmd" => Some(Self::Commands),
            "st" => Some(Self::States),
            "stcommon" => Some(Self::Common),
            s => s.strip_prefix("st").and_then(|n| {
                (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
                    .then(|| n.parse::<u16>().ok())
                    .flatten()
                    .map(Self::NumberedStates)
            }),
        }
    }
}
impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Constants => f.write_str("cns"),
            Self::Commands => f.write_str("cmd"),
            Self::States => f.write_str("st"),
            Self::NumberedStates(n) => write!(f, "st{n}"),
            Self::Common => f.write_str("stcommon"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SectionKind {
    Preamble,
    Constants,
    StateDef(i32),
    InvalidStateDef,
    Controller,
    Command,
    CommandDefaults,
    Remap,
    Other,
}
fn classify(name: &str) -> SectionKind {
    let (head, rest) = name.split_once(char::is_whitespace).unwrap_or((name, ""));
    if head.eq_ignore_ascii_case("statedef") {
        return rest
            .trim()
            .split(|c: char| c.is_whitespace() || c == ',')
            .next()
            .and_then(|n| n.parse::<i32>().ok())
            .map_or(SectionKind::InvalidStateDef, SectionKind::StateDef);
    }
    if head.eq_ignore_ascii_case("state") {
        return SectionKind::Controller;
    }
    match name.to_ascii_lowercase().as_str() {
        "data" | "size" | "velocity" | "movement" | "quotes" | "constants" => {
            SectionKind::Constants
        }
        "command" => SectionKind::Command,
        "defaults" => SectionKind::CommandDefaults,
        "remap" => SectionKind::Remap,
        _ => SectionKind::Other,
    }
}

#[derive(Clone, Debug)]
pub struct Section {
    pub kind: SectionKind,
    pub line: u32,
    pub recovered: bool,
    header: Span,
    rows: Range<usize>,
}
#[derive(Clone, Copy, Debug)]
pub struct Row {
    pub line: u32,
    key: Option<Span>,
    value: Span,
}

#[derive(Clone, Debug)]
pub struct Diagnostic {
    pub path: PathBuf,
    pub line: Option<u32>,
    pub message: String,
}
impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.path.display())?;
        if let Some(line) = self.line {
            write!(f, ":{line}")?;
        }
        write!(f, ": {}", self.message)
    }
}
#[derive(Debug, Default)]
pub struct Diagnostics {
    pub items: Vec<Diagnostic>,
    pub total: usize,
}
impl Diagnostics {
    fn add(&mut self, path: &Path, line: Option<u32>, message: impl Into<String>) {
        self.total += 1;
        if self.items.len() < DIAGNOSTIC_LIMIT {
            self.items.push(Diagnostic {
                path: path.to_owned(),
                line,
                message: message.into(),
            });
        }
    }
    fn merge(&mut self, other: Diagnostics) {
        self.total += other.total;
        let room = DIAGNOSTIC_LIMIT.saturating_sub(self.items.len());
        self.items.extend(other.items.into_iter().take(room));
    }
}

#[derive(Debug)]
pub struct ScriptFile {
    pub path: PathBuf,
    pub roles: Vec<Role>,
    pub encoding: Encoding,
    text: String,
    pub sections: Vec<Section>,
    rows: Vec<Row>,
    command_default_time: Option<Span>,
    command_default_buffer_time: Option<Span>,
    diagnostics: Diagnostics,
}

fn uncomment(line: &str) -> &str {
    let mut quoted = false;
    let mut escaped = false;
    for (i, c) in line.char_indices() {
        if quoted && escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            ';' if !quoted => return &line[..i],
            _ => {}
        }
    }
    line
}

impl ScriptFile {
    fn parse(
        path: PathBuf,
        roles: Vec<Role>,
        bytes: Vec<u8>,
        text_budget: usize,
        record_budget: usize,
        cancel: &impl Fn() -> bool,
    ) -> Result<Self, String> {
        let (mut text, encoding) = decode_text(bytes)?;
        // Normalize old Mac line endings only; ordinary CRLF leaves source
        // line numbering and byte spans intact.
        if text.as_bytes().contains(&b'\r')
            && text
                .as_bytes()
                .windows(2)
                .any(|w| w[0] == b'\r' && w[1] != b'\n')
        {
            text = text.replace("\r\n", "\n").replace('\r', "\n");
        }
        if text.len() > text_budget {
            return Err("Character script text budget exceeded".into());
        }
        if record_budget == 0 {
            return Err("Character script record budget exceeded".into());
        }
        let mut sections = vec![Section {
            kind: SectionKind::Preamble,
            line: 0,
            recovered: false,
            header: Span::default(),
            rows: 0..0,
        }];
        let mut rows = Vec::new();
        let mut diagnostics = Diagnostics::default();
        for (i, raw) in text.lines().enumerate() {
            if i % 128 == 0 && cancel() {
                return Err("Cancelled".into());
            }
            if raw.len() > LINE_LIMIT {
                return Err(format!("Line {} exceeds script line limit", i + 1));
            }
            let raw = raw.trim_start_matches('\u{feff}').trim();
            // Header labels can include semicolons; unlike assignment
            // comments they are delimited by brackets.
            let line = if raw.starts_with('[') {
                raw
            } else {
                uncomment(raw).trim()
            };
            if line.is_empty() {
                continue;
            }
            let number = (i + 1) as u32;
            if sections.len() + rows.len() >= record_budget {
                return Err("Character script record budget exceeded".into());
            }
            if line.starts_with('[') {
                sections.last_mut().unwrap().rows.end = rows.len();
                // A missing closing bracket occurs in some legacy text.
                // Recover recognizable State headers, retaining a flag and
                // diagnostic so runtime compatibility can be validated later.
                let (name, kind, recovered) = if let Some(end) = line.find(']') {
                    let name = line[1..end].trim();
                    let trailing = line[end + 1..].trim();
                    let recovered = !trailing.is_empty() && !trailing.starts_with(';');
                    if recovered {
                        diagnostics.add(&path, Some(number), "Trailing text after section header");
                    }
                    (name, classify(name), recovered)
                } else {
                    let name = uncomment(&line[1..]).trim();
                    let kind = classify(name);
                    diagnostics.add(
                        &path,
                        Some(number),
                        "Missing closing section bracket (header retained)",
                    );
                    let kind = match kind {
                        SectionKind::StateDef(_)
                        | SectionKind::InvalidStateDef
                        | SectionKind::Controller => kind,
                        _ => SectionKind::Other,
                    };
                    (name, kind, true)
                };
                if kind == SectionKind::InvalidStateDef {
                    diagnostics.add(&path, Some(number), "Invalid statedef number");
                }
                sections.push(Section {
                    kind,
                    line: number,
                    recovered,
                    header: Span::of(&text, name),
                    rows: rows.len()..rows.len(),
                });
            } else {
                let (key, value) = if let Some((key, val)) = line.split_once('=') {
                    let key = key.trim();
                    if key.is_empty() {
                        diagnostics.add(&path, Some(number), "Empty assignment key");
                        (None, line)
                    } else {
                        (Some(Span::of(&text, key)), val.trim())
                    }
                } else {
                    diagnostics.add(&path, Some(number), "Non-assignment script line retained");
                    (None, line)
                };
                rows.push(Row {
                    line: number,
                    key,
                    value: Span::of(&text, value),
                });
            }
        }
        sections.last_mut().unwrap().rows.end = rows.len();
        if cancel() {
            return Err("Cancelled".into());
        }
        // Index authored defaults once. Re-scanning all sections for each
        // command would be quadratic for unusually large CMD files.
        let (mut command_default_time, mut command_default_buffer_time) = (None, None);
        for section in &sections {
            if section.kind != SectionKind::CommandDefaults {
                continue;
            }
            for row in &rows[section.rows.clone()] {
                let Some(key) = row.key.map(|s| s.get(&text)) else {
                    continue;
                };
                if key.eq_ignore_ascii_case("command.time") {
                    command_default_time.get_or_insert(row.value);
                } else if key.eq_ignore_ascii_case("command.buffer.time") {
                    command_default_buffer_time.get_or_insert(row.value);
                }
            }
        }
        Ok(Self {
            path,
            roles,
            encoding,
            text,
            sections,
            rows,
            command_default_time,
            command_default_buffer_time,
            diagnostics,
        })
    }

    pub fn source(&self) -> &str {
        &self.text
    }
    pub fn header(&self, section: &Section) -> &str {
        section.header.get(&self.text)
    }
    pub fn rows(&self, section: &Section) -> &[Row] {
        &self.rows[section.rows.clone()]
    }
    pub fn key(&self, row: &Row) -> Option<&str> {
        row.key.map(|s| s.get(&self.text))
    }
    pub fn value(&self, row: &Row) -> &str {
        row.value.get(&self.text)
    }
    /// Ordinary CNS/CMD keys use the first occurrence. Repeated trigger
    /// rows are deliberately collected separately, in authored order.
    pub fn get(&self, section: &Section, key: &str) -> Option<&str> {
        self.rows(section)
            .iter()
            .find(|r| self.key(r).is_some_and(|k| k.eq_ignore_ascii_case(key)))
            .map(|r| self.value(r))
    }
    pub fn trigger_groups<'a>(&'a self, section: &Section) -> Triggers<'a> {
        let mut result = Triggers::default();
        for row in self.rows(section) {
            let Some(key) = self.key(row) else { continue };
            if key.eq_ignore_ascii_case("triggerall") {
                result.all.push(row);
            } else if let Some(n) = key
                .get(..7)
                .filter(|s| s.eq_ignore_ascii_case("trigger"))
                .and_then(|_| key[7..].parse::<u32>().ok())
                .filter(|n| *n > 0)
            {
                result.groups.entry(n).or_default().push(row);
            }
        }
        result
    }
    /// Timing overrides and authored defaults are kept separate. A missing
    /// timing field is not replaced with a guessed legacy runtime default.
    pub fn command_spec(&self, section: &Section) -> Result<CommandSpec<'_>, String> {
        if section.kind != SectionKind::Command {
            return Err("Not a command section".into());
        }
        let name = self
            .get(section, "name")
            .map(unquote)
            .filter(|n| !n.is_empty())
            .ok_or("Missing command name")?;
        let raw_sequence = self
            .get(section, "command")
            .ok_or("Missing command sequence")?;
        let timing = |raw: Option<&str>| {
            raw.map(|v| {
                v.parse::<u32>()
                    .map_err(|_| "Invalid command timing".to_owned())
            })
            .transpose()
        };
        Ok(CommandSpec {
            name,
            raw_sequence,
            sequence: parse_sequence(raw_sequence)?,
            time: timing(self.get(section, "time"))?,
            buffer_time: timing(self.get(section, "buffer.time"))?,
            default_time: timing(self.command_default_time.map(|span| span.get(&self.text)))?,
            default_buffer_time: timing(
                self.command_default_buffer_time
                    .map(|span| span.get(&self.text)),
            )?,
        })
    }
    pub fn records(&self) -> usize {
        self.sections.len() + self.rows.len()
    }
}

#[derive(Debug, Default)]
pub struct Triggers<'a> {
    pub all: Vec<&'a Row>,
    pub groups: BTreeMap<u32, Vec<&'a Row>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SectionRef {
    pub file: usize,
    pub section: usize,
}
#[derive(Debug)]
pub struct StateBlock {
    pub number: i32,
    pub definition: SectionRef,
    pub controllers: Vec<SectionRef>,
}

#[derive(Clone, Debug, Default)]
pub struct ScriptStats {
    pub files: usize,
    pub missing: usize,
    pub skipped: usize,
    pub text_bytes: usize,
    pub records: usize,
    pub states: usize,
    pub distinct_states: usize,
    pub controllers: usize,
    pub orphan_controllers: usize,
    pub recovered_headers: usize,
    pub commands: usize,
    pub command_errors: usize,
    pub constant_sections: usize,
    pub duplicate_states: usize,
    pub diagnostics: usize,
}
impl fmt::Display for ScriptStats {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} files, {} state blocks ({} IDs, {} duplicates), {} controllers ({} orphan), {} recovered headers, {} commands ({} issues), {} constants sections, {:.2} MiB text, {} records, {} missing, {} skipped, {} diagnostics",
            self.files,
            self.states,
            self.distinct_states,
            self.duplicate_states,
            self.controllers,
            self.orphan_controllers,
            self.recovered_headers,
            self.commands,
            self.command_errors,
            self.constant_sections,
            self.text_bytes as f64 / 1048576.,
            self.records,
            self.missing,
            self.skipped,
            self.diagnostics
        )
    }
}
#[derive(Debug)]
pub struct CharacterScripts {
    pub manifest: PathBuf,
    pub character_name: Option<String>,
    pub author_name: Option<String>,
    pub local_width: f32,
    pub modern_explods: bool,
    pub super_target_defence_mul: f64,
    pub files: Vec<ScriptFile>,
    pub states: Vec<StateBlock>,
    pub state_index: BTreeMap<i32, Vec<usize>>,
    pub commands: Vec<SectionRef>,
    pub diagnostics: Diagnostics,
    pub stats: ScriptStats,
}

// All reads use the same exact/case-insensitive, symlink rejecting resolver.
// Permit legacy parent components only within the installation boundary.
fn from_base(root: &Path, base: &Path, reference: &str) -> Result<PathBuf, String> {
    let reference = unquote(reference).replace('\\', "/");
    if reference.is_empty() || reference.starts_with('/') || reference.contains(':') {
        return Err("Expected a relative script path".into());
    }
    let mut current = base.canonicalize().map_err(|e| e.to_string())?;
    if !current.starts_with(root) {
        return Err("Script path outside content root".into());
    }
    for part in reference.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if current == root || !current.pop() {
                    return Err("Script path outside content root".into());
                }
            }
            _ => current = resolve(root, &current, part)?,
        }
    }
    if current.is_file() {
        Ok(current)
    } else {
        Err("Not a regular script file".into())
    }
}

pub fn resolve_manifest(root: &Path, reference: &str) -> Result<PathBuf, String> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    from_base(&root, &root, reference)
}

fn reference_path(root: &Path, parent: &Path, reference: &str) -> Result<PathBuf, String> {
    if let Ok(p) = from_base(root, parent, reference) {
        return Ok(p);
    }
    if let Ok(p) = from_base(root, root, reference) {
        return Ok(p);
    }
    if let Ok(data) = resolve(root, root, "data")
        && data.is_dir()
        && let Ok(p) = from_base(root, &data, reference)
    {
        return Ok(p);
    }
    Err(format!("Missing or unsafe script reference: {reference}"))
}

impl CharacterScripts {
    pub fn load(root: &Path, manifest: &Path, cancel: &impl Fn() -> bool) -> Result<Self, String> {
        if cancel() {
            return Err("Cancelled".into());
        }
        let root = root.canonicalize().map_err(|e| e.to_string())?;
        let manifest = manifest.canonicalize().map_err(|e| e.to_string())?;
        // Canonical manifest paths are supplied by the validated roster or
        // resolve_manifest. Check the canonical boundary again for API callers.
        if !manifest.starts_with(&root) || !manifest.is_file() {
            return Err("Character DEF outside content root or not a file".into());
        }
        let parent = manifest.parent().ok_or("Character DEF parent missing")?;
        let (def_text, _) = decode_text(read_bounded(&manifest, crate::catalog::TEXT_LIMIT)?)?;
        let def = Def::parse(&def_text);
        // Last assignment wins per role. Numeric stN order is deterministic;
        // role precedence for executing duplicate states is deliberately not
        // decided by this importer.
        let mut refs = BTreeMap::<Role, String>::new();
        for line in def.rows("files") {
            if let Some((key, value)) = line.split_once('=')
                && let Some(role) = Role::key(key.trim())
            {
                refs.insert(role, unquote(value).to_owned());
            }
        }
        let mut out = Self {
            manifest: manifest.clone(),
            character_name: def
                .get("info", "name")
                .filter(|s| s.len() <= 1024)
                .map(str::to_owned),
            author_name: def
                .get("info", "author")
                .filter(|s| s.len() <= 1024)
                .map(str::to_owned),
            local_width: crate::battle::FighterGeometry::parse(&def, None).local_width,
            modern_explods: def
                .get("info", "mugenversion")
                .and_then(|s| s.trim().split_once('.'))
                .and_then(|(a, b)| Some((a.parse::<u32>().ok()?, b.parse::<u32>().ok()?)))
                .is_some_and(|v| v >= (1, 1)),
            super_target_defence_mul: from_base(&root, &root, "data/mugen.cfg")
                .ok()
                .and_then(|path| Def::load(&path).ok())
                .and_then(|cfg| {
                    cfg.get("rules", "super.targetdefencemul")?
                        .parse::<f64>()
                        .ok()
                })
                .filter(|v| v.is_finite() && *v > 0.)
                .unwrap_or(1.),
            files: Vec::new(),
            states: Vec::new(),
            state_index: BTreeMap::new(),
            commands: Vec::new(),
            diagnostics: Diagnostics::default(),
            stats: ScriptStats::default(),
        };
        if refs.is_empty() {
            out.diagnostics
                .add(&manifest, None, "No CNS/CMD/state references in [Files]");
        }
        // Resolve each physical path once. Repeated roles remain visible on it.
        let mut ordered: Vec<(PathBuf, Vec<Role>)> = Vec::new();
        let mut seen = BTreeMap::<PathBuf, usize>::new();
        for (index, (role, reference)) in refs.into_iter().enumerate() {
            if index >= REFERENCE_LIMIT {
                out.stats.skipped += 1;
                if index == REFERENCE_LIMIT {
                    out.diagnostics
                        .add(&manifest, None, "Script reference count exceeds budget");
                }
                continue;
            }
            if cancel() {
                return Err("Cancelled".into());
            }
            if reference.trim().is_empty() {
                continue;
            }
            match reference_path(&root, parent, &reference) {
                Ok(path) => {
                    if let Some(&i) = seen.get(&path) {
                        ordered[i].1.push(role);
                    } else if ordered.len() >= FILE_LIMIT {
                        out.stats.skipped += 1;
                        out.diagnostics
                            .add(&manifest, None, "Script file count exceeds budget");
                    } else {
                        seen.insert(path.clone(), ordered.len());
                        ordered.push((path, vec![role]));
                    }
                }
                Err(e) => {
                    out.stats.missing += 1;
                    out.diagnostics.add(&manifest, None, format!("{role}: {e}"));
                }
            }
        }
        for (path, roles) in ordered {
            if cancel() {
                return Err("Cancelled".into());
            }
            let budget = TEXT_BYTES - out.stats.text_bytes;
            let parsed = if budget == 0 {
                Err("Character script text budget exceeded".into())
            } else {
                read_bounded(&path, FILE_BYTES.min(budget)).and_then(|bytes| {
                    ScriptFile::parse(
                        path.clone(),
                        roles,
                        bytes,
                        budget,
                        RECORD_LIMIT - out.stats.records,
                        cancel,
                    )
                })
            };
            match parsed {
                Ok(mut file) => {
                    out.stats.text_bytes += file.source().len();
                    out.stats.records += file.records();
                    out.diagnostics.merge(std::mem::take(&mut file.diagnostics));
                    out.files.push(file);
                }
                Err(e) => {
                    if cancel() {
                        return Err("Cancelled".into());
                    }
                    out.stats.skipped += 1;
                    out.diagnostics.add(&path, None, e);
                }
            }
        }
        out.build_index(cancel)?;
        Ok(out)
    }
    pub fn section(&self, at: SectionRef) -> Option<(&ScriptFile, &Section)> {
        let f = self.files.get(at.file)?;
        Some((f, f.sections.get(at.section)?))
    }
    fn build_index(&mut self, cancel: &impl Fn() -> bool) -> Result<(), String> {
        for (file, f) in self.files.iter().enumerate() {
            let mut active: Option<usize> = None;
            for (section, s) in f.sections.iter().enumerate() {
                if section % 128 == 0 && cancel() {
                    return Err("Cancelled".into());
                }
                if s.recovered {
                    self.stats.recovered_headers += 1;
                }
                let at = SectionRef { file, section };
                match s.kind {
                    SectionKind::StateDef(number) => {
                        let i = self.states.len();
                        self.states.push(StateBlock {
                            number,
                            definition: at,
                            controllers: Vec::new(),
                        });
                        self.state_index.entry(number).or_default().push(i);
                        active = Some(i);
                    }
                    SectionKind::Controller => {
                        self.stats.controllers += 1;
                        // The label on [State ...] is descriptive, not the
                        // owning state number. Attach in physical source order.
                        if let Some(i) = active {
                            self.states[i].controllers.push(at);
                        } else {
                            self.stats.orphan_controllers += 1;
                            self.diagnostics.add(
                                &f.path,
                                Some(s.line),
                                "Controller before a valid Statedef",
                            );
                        }
                        if f.get(s, "type").is_none_or(str::is_empty) {
                            self.diagnostics
                                .add(&f.path, Some(s.line), "Controller has no type");
                        }
                    }
                    SectionKind::Command => {
                        active = None;
                        self.commands.push(at);
                        if let Err(error) = f.command_spec(s) {
                            self.stats.command_errors += 1;
                            self.diagnostics.add(
                                &f.path,
                                Some(s.line),
                                format!("Incomplete/unsupported command: {error}"),
                            );
                        }
                    }
                    SectionKind::Constants => {
                        active = None;
                        self.stats.constant_sections += 1;
                    }
                    _ => active = None,
                }
            }
        }
        self.stats.files = self.files.len();
        self.stats.states = self.states.len();
        self.stats.distinct_states = self.state_index.len();
        self.stats.duplicate_states = self.stats.states - self.stats.distinct_states;
        self.stats.commands = self.commands.len();
        self.stats.diagnostics = self.diagnostics.total;
        Ok(())
    }
    pub fn controller_types(&self) -> BTreeMap<String, usize> {
        let mut result = BTreeMap::new();
        for f in &self.files {
            for s in &f.sections {
                if s.kind == SectionKind::Controller
                    && let Some(kind) = f.get(s, "type")
                {
                    *result.entry(kind.to_ascii_lowercase()).or_insert(0) += 1;
                }
            }
        }
        result
    }
    pub fn distinct_command_names(&self) -> usize {
        self.commands
            .iter()
            .filter_map(|at| self.section(*at))
            .filter_map(|(f, s)| f.get(s, "name").map(unquote))
            .collect::<BTreeSet<_>>()
            .len()
    }
}

/// CMD syntax only. Case is significant (B is back, b is a button);
/// zero-tick timing values remain legal source values. The command module
/// compiles these atoms into bounded tick-based recognizers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputKey {
    Direction(Direction),
    Button(char),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    U,
    D,
    F,
    B,
    UF,
    UB,
    DF,
    DB,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandAtom {
    pub key: InputKey,
    pub hold: bool,
    pub release: Option<u32>,
    pub multi_direction: bool,
    pub strict: bool,
}
#[derive(Debug)]
pub struct CommandSpec<'a> {
    pub name: &'a str,
    pub raw_sequence: &'a str,
    pub sequence: CommandSequence,
    pub time: Option<u32>,
    pub buffer_time: Option<u32>,
    pub default_time: Option<u32>,
    pub default_buffer_time: Option<u32>,
}
pub type CommandSequence = Vec<Vec<CommandAtom>>;

pub fn parse_sequence(raw: &str) -> Result<CommandSequence, String> {
    let mut sequence = Vec::new();
    for (i, step) in raw.split(',').enumerate() {
        if i >= 256 {
            return Err("Command sequence exceeds 256 steps".into());
        }
        let mut chord = Vec::new();
        for (j, atom) in step.split('+').enumerate() {
            if j >= 16 {
                return Err("Command chord exceeds 16 keys".into());
            }
            let mut s = atom.trim();
            let (mut hold, mut release, mut multi, mut strict) = (false, None, false, false);
            loop {
                if let Some(rest) = s.strip_prefix('/') {
                    hold = true;
                    s = rest;
                } else if let Some(rest) = s.strip_prefix('$') {
                    multi = true;
                    s = rest;
                } else if let Some(rest) = s.strip_prefix('>') {
                    strict = true;
                    s = rest;
                } else if let Some(rest) = s.strip_prefix('~') {
                    let n = rest.bytes().take_while(u8::is_ascii_digit).count();
                    release = Some(if n == 0 {
                        0
                    } else {
                        rest[..n]
                            .parse::<u32>()
                            .map_err(|_| "Release duration exceeds u32")?
                    });
                    s = &rest[n..];
                } else {
                    break;
                }
                s = s.trim_start();
            }
            let key = match s {
                "U" => InputKey::Direction(Direction::U),
                "D" => InputKey::Direction(Direction::D),
                "F" => InputKey::Direction(Direction::F),
                "B" => InputKey::Direction(Direction::B),
                "UF" | "FU" => InputKey::Direction(Direction::UF),
                "UB" | "BU" => InputKey::Direction(Direction::UB),
                "DF" | "FD" => InputKey::Direction(Direction::DF),
                "DB" | "BD" => InputKey::Direction(Direction::DB),
                "a" | "b" | "c" | "x" | "y" | "z" | "s" | "d" | "w" | "m" => {
                    InputKey::Button(s.chars().next().unwrap())
                }
                _ => {
                    return Err(format!(
                        "Unrecognized input atom {:?} at step {}",
                        s.chars().take(48).collect::<String>(),
                        i + 1
                    ));
                }
            };
            chord.push(CommandAtom {
                key,
                hold,
                release,
                multi_direction: multi,
                strict,
            });
        }
        sequence.push(chord);
    }
    Ok(sequence)
}
