//! Bounded, read-only legacy-format manifest import. No scripts are executed.
use std::{
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

pub const TEXT_LIMIT: usize = 4 * 1024 * 1024;
const ENTRY_LIMIT: usize = 16_384;

pub fn read_bounded(path: &Path, max: usize) -> Result<Vec<u8>, String> {
    let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("Not a regular file".into());
    }
    let mut bytes = Vec::new();
    file.take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > max {
        return Err(format!("{} exceeds {max} byte limit", path.display()));
    }
    Ok(bytes)
}

fn uncomment(line: &str) -> &str {
    let mut quoted = false;
    for (i, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ';' if !quoted => return &line[..i],
            _ => {}
        }
    }
    line
}

pub fn unquote(value: &str) -> &str {
    let value = value.trim();
    value
        .strip_prefix('"')
        .and_then(|x| x.strip_suffix('"'))
        .unwrap_or(value)
}

#[derive(Debug, Default)]
pub struct Section {
    pub name: String,
    pub lines: Vec<(usize, String)>,
}

#[derive(Debug, Default)]
pub struct Def {
    pub sections: Vec<Section>,
}

impl Def {
    pub fn parse(text: &str) -> Self {
        let mut result = Self::default();
        for (index, raw) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let line = uncomment(raw).trim();
            if line.is_empty() {
                continue;
            }
            if let Some(name) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                result.sections.push(Section {
                    name: name.trim().to_ascii_lowercase(),
                    lines: Vec::new(),
                });
            } else if let Some(section) = result.sections.last_mut() {
                section.lines.push((index + 1, line.to_owned()));
            }
        }
        result
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let bytes = read_bounded(path, TEXT_LIMIT)?;
        // Read legacy ASCII/UTF-8 safely; non-UTF8 bytes are displayed lossily.
        Ok(Self::parse(&String::from_utf8_lossy(&bytes)))
    }

    /// Later definitions win; repeated sections and their raw lines are preserved.
    pub fn get(&self, section: &str, key: &str) -> Option<&str> {
        self.sections
            .iter()
            .rev()
            .filter(|s| s.name.eq_ignore_ascii_case(section))
            .flat_map(|s| s.lines.iter().rev())
            .filter_map(|(_, s)| s.split_once('='))
            .find(|(k, _)| k.trim().eq_ignore_ascii_case(key))
            .map(|(_, v)| unquote(v))
    }

    pub fn rows<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.sections
            .iter()
            .filter(move |s| s.name.eq_ignore_ascii_case(name))
            .flat_map(|s| s.lines.iter().map(|(_, v)| v.as_str()))
    }
}

/// Only relative paths within the selected root; exact match before case-insensitive match.
/// Never guess a DOS short name or follow links outside the installation.
pub fn resolve(root: &Path, base: &Path, reference: &str) -> Result<PathBuf, String> {
    let normalized = unquote(reference).replace('\\', "/");
    if normalized.is_empty() || normalized.starts_with('/') || normalized.contains(':') {
        return Err(format!("Invalid relative path: {reference}"));
    }
    let root = fs::canonicalize(root).map_err(|e| e.to_string())?;
    let mut current = fs::canonicalize(base).map_err(|e| e.to_string())?;
    if !current.starts_with(&root) {
        return Err("Base outside content root".into());
    }
    for part in normalized.split('/') {
        if part == "." || part.is_empty() {
            continue;
        }
        if part == ".." {
            return Err("Parent traversal rejected".into());
        }
        let exact = current.join(part);
        current = if exact.exists() {
            exact
        } else {
            let mut matches = fs::read_dir(&current)
                .map_err(|e| format!("{reference}: {e}"))?
                .filter_map(Result::ok)
                .filter(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .eq_ignore_ascii_case(part)
                });
            let found = matches
                .next()
                .ok_or_else(|| format!("Missing: {reference}"))?;
            if matches.next().is_some() {
                return Err(format!("Ambiguous case-insensitive path: {reference}"));
            }
            found.path()
        };
        let metadata = fs::symlink_metadata(&current).map_err(|e| e.to_string())?;
        if metadata.file_type().is_symlink() {
            return Err(format!("Symbolic link rejected: {reference}"));
        }
        current = fs::canonicalize(&current).map_err(|e| e.to_string())?;
        if !current.starts_with(&root) {
            return Err(format!("Path outside content root: {reference}"));
        }
    }
    Ok(current)
}

fn resolve_file(root: &Path, base: &Path, reference: &str) -> Result<PathBuf, String> {
    let path = resolve(root, base, reference)?;
    if !path.is_file() {
        return Err(format!("Not a file: {reference}"));
    }
    Ok(path)
}

#[derive(Debug)]
pub struct Slot {
    pub reference: String,
    pub order: Option<u32>,
    pub empty: bool,
    pub resolved: Option<PathBuf>,
}

#[derive(Debug)]
pub struct Stage {
    pub reference: String,
    pub resolved: Option<PathBuf>,
}

#[derive(Debug)]
pub struct Catalog {
    pub motif: PathBuf,
    pub sprite_archive: Option<PathBuf>,
    pub name: String,
    pub slots: Vec<Slot>,
    pub stages: Vec<Stage>,
    pub grid_cells: Option<usize>,
}

fn csv_fields(line: &str) -> Vec<&str> {
    let mut fields = Vec::new();
    let mut quoted = false;
    let mut start = 0;
    for (i, c) in line.char_indices() {
        if c == '"' {
            quoted = !quoted;
        } else if c == ',' && !quoted {
            fields.push(line[start..i].trim());
            start = i + 1;
        }
    }
    fields.push(line[start..].trim());
    fields
}

fn character_def(root: &Path, name: &str) -> Option<PathBuf> {
    let name = name.replace('\\', "/");
    let reference = if name.to_ascii_lowercase().ends_with(".def") {
        format!("chars/{name}")
    } else {
        let leaf = name.rsplit('/').next()?;
        format!("chars/{name}/{leaf}.def")
    };
    resolve_file(root, root, &reference).ok()
}

impl Catalog {
    pub fn load(root: &Path) -> Result<Self, String> {
        let config_path = resolve_file(root, root, "data/mugen.cfg")?;
        let config = Def::load(&config_path)?;
        // Some configurations place motif under a different section.
        let motif_ref = config
            .sections
            .iter()
            .rev()
            .find_map(|section| config.get(&section.name, "motif"))
            .unwrap_or("data/system.def");
        let motif = resolve_file(root, root, motif_ref)?;
        let theme = Def::load(&motif)?;
        let base = motif.parent().ok_or("Motif has no parent")?;
        let select_path = resolve_file(
            root,
            base,
            theme.get("files", "select").unwrap_or("select.def"),
        )?;
        let selection = Def::load(&select_path)?;
        let sprite_archive = theme
            .get("files", "spr")
            .and_then(|r| resolve_file(root, base, r).ok());
        let mut slots = Vec::new();
        let mut stages = Vec::new();
        for row in selection.rows("characters") {
            if slots.len() >= ENTRY_LIMIT {
                return Err("Too many roster entries".into());
            }
            let fields = csv_fields(row);
            let reference = unquote(fields[0]).to_owned();
            let empty = reference.is_empty() || reference.eq_ignore_ascii_case("empty");
            let order = fields
                .iter()
                .skip(1)
                .filter_map(|f| f.split_once('='))
                .find(|(k, _)| k.trim().eq_ignore_ascii_case("order"))
                .and_then(|(_, v)| v.trim().parse().ok());
            let resolved = if empty {
                None
            } else {
                character_def(root, &reference)
            };
            slots.push(Slot {
                reference,
                order,
                empty,
                resolved,
            });
        }
        for row in selection.rows("extrastages") {
            if stages.len() >= ENTRY_LIMIT {
                return Err("Too many stage entries".into());
            }
            let reference = unquote(row).to_owned();
            let resolved = resolve_file(root, root, &reference).ok();
            stages.push(Stage {
                reference,
                resolved,
            });
        }
        let grid_cells = theme
            .get("select info", "rows")
            .and_then(|v| v.parse::<usize>().ok())
            .zip(
                theme
                    .get("select info", "columns")
                    .and_then(|v| v.parse::<usize>().ok()),
            )
            .and_then(|(a, b)| a.checked_mul(b));
        Ok(Self {
            name: theme
                .get("info", "screenpack name")
                .unwrap_or("Local content")
                .to_owned(),
            motif,
            sprite_archive,
            slots,
            stages,
            grid_cells,
        })
    }

    pub fn summary(&self) -> String {
        let named = self.slots.iter().filter(|s| !s.empty).count();
        let available = self.slots.iter().filter(|s| s.resolved.is_some()).count();
        let stages_available = self.stages.iter().filter(|s| s.resolved.is_some()).count();
        format!(
            "Motif: {}\nName: {}\nRoster: {} named, {} empty, {} unlisted grid slots, {} available, {} unresolved\nStages: {} listed, {} available, {} unresolved\nSprite archive: {}\n",
            self.motif.display(),
            self.name,
            named,
            self.slots.len() - named,
            self.grid_cells
                .unwrap_or(self.slots.len())
                .saturating_sub(self.slots.len()),
            available,
            named - available,
            self.stages.len(),
            stages_available,
            self.stages.len() - stages_available,
            self.sprite_archive
                .as_deref()
                .map_or_else(|| "missing".into(), |p| p.display().to_string())
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_rows_and_last_key_with_quotes() {
        let d = Def::parse(
            "[Files]\nSPR=first.sff\n[Files]\nspr=\"two;parts.sff\" ;ignored\n[Characters]\nA,B, order=2\nempty",
        );
        assert_eq!(d.get("FILES", "spr"), Some("two;parts.sff"));
        assert_eq!(d.rows("characters").count(), 2);
        assert_eq!(csv_fields("\"a,b\", order=2"), vec!["\"a,b\"", "order=2"]);
    }
}
