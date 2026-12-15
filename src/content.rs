//! Read-only installation discovery. Format parsing is deliberately deferred to Phase 2.
use std::{fmt, fs, io, path::PathBuf};

const EXPECTED: [(&str, bool); 9] = [
    ("data", true),
    ("font", true),
    ("chars", true),
    ("stages", true),
    ("sound", true),
    ("data/mugen.cfg", false),
    ("data/system.def", false),
    ("data/select.def", false),
    ("data/fight.def", false),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryStatus {
    Present,
    Missing,
    WrongType,
    Inaccessible,
}

impl fmt::Display for EntryStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Present => "present",
            Self::Missing => "missing",
            Self::WrongType => "wrong type",
            Self::Inaccessible => "inaccessible",
        })
    }
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub relative_path: &'static str,
    pub status: EntryStatus,
}

#[derive(Debug, Clone)]
pub struct ContentReport {
    pub root: PathBuf,
    pub root_is_directory: bool,
    pub entries: Vec<Entry>,
}

impl ContentReport {
    pub fn probe(root: PathBuf) -> Self {
        let root = fs::canonicalize(&root).unwrap_or(root);
        let root_is_directory = root.is_dir();
        let entries = EXPECTED
            .iter()
            .map(|&(relative_path, directory)| {
                let status = match fs::symlink_metadata(root.join(relative_path)) {
                    Ok(metadata) if metadata.file_type().is_symlink() => {
                        // Only report it; don't traverse arbitrary content links at this stage.
                        EntryStatus::Inaccessible
                    }
                    Ok(metadata)
                        if (directory && metadata.is_dir())
                            || (!directory && metadata.is_file()) =>
                    {
                        EntryStatus::Present
                    }
                    Ok(_) => EntryStatus::WrongType,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => EntryStatus::Missing,
                    Err(_) => EntryStatus::Inaccessible,
                };
                Entry {
                    relative_path,
                    status,
                }
            })
            .collect();
        Self {
            root,
            root_is_directory,
            entries,
        }
    }

    pub fn present_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|entry| entry.status == EntryStatus::Present)
            .count()
    }

    pub fn layout_detected(&self) -> bool {
        self.root_is_directory
            && self.entries.iter().any(|entry| {
                entry.relative_path == "data/mugen.cfg" && entry.status == EntryStatus::Present
            })
    }
}

impl fmt::Display for ContentReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "Content root: {}", self.root.display())?;
        writeln!(
            f,
            "Directory: {}",
            if self.root_is_directory {
                "present"
            } else {
                "missing or inaccessible"
            }
        )?;
        writeln!(
            f,
            "Legacy layout: {}",
            if self.layout_detected() {
                "detected"
            } else {
                "not detected"
            }
        )?;
        for entry in &self.entries {
            writeln!(f, "  {:<21} {}", entry.relative_path, entry.status)?;
        }
        writeln!(
            f,
            "Found {}/{} expected paths.",
            self.present_count(),
            self.entries.len()
        )?;
        writeln!(
            f,
            "Phase 1 checks path presence only; no character, stage, or script parsing."
        )
    }
}

/// Default to the executable directory, not the current working directory.
pub fn resolve_root(override_root: Option<PathBuf>) -> io::Result<PathBuf> {
    if let Some(root) = override_root {
        return if root.is_absolute() {
            Ok(root)
        } else {
            Ok(std::env::current_dir()?.join(root))
        };
    }
    std::env::current_exe()?
        .parent()
        .map(PathBuf::from)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "executable has no parent directory",
            )
        })
}
