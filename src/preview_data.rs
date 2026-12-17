//! Read a selected manifest and just the requested sprite payload.
use crate::{
    catalog::{Def, resolve},
    scene::{Animation, animation, animations},
    sprite_file::{ArchiveCache, Id, Image, SpriteFile},
};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Small,
    Large,
    Stage,
}
impl Kind {
    pub fn limit(self) -> (u32, u32) {
        match self {
            Self::Small => (44, 24),
            Self::Large => (240, 200),
            Self::Stage => (256, 192),
        }
    }
}

pub struct Loaded {
    pub name: String,
    pub image: Result<Image, String>,
}

fn asset_path(root: &Path, base: &Path, reference: &str) -> Result<PathBuf, String> {
    // Character-local assets normally use a sibling path; stage defs often
    // reference a root-relative stages/... file. Both searches stay in root.
    let path = resolve(root, base, reference).or_else(|_| resolve(root, root, reference))?;
    if !path.is_file() {
        return Err("Referenced asset is not a regular file".into());
    }
    Ok(path)
}

fn pair(value: &str) -> Option<Id> {
    let mut parts = value.split(',').map(str::trim);
    Some(Id(parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}
fn section_key<'a>(section: &'a crate::catalog::Section, key: &str) -> Option<&'a str> {
    section
        .lines
        .iter()
        .rev()
        .filter_map(|(_, line)| line.split_once('='))
        .find(|(name, _)| name.trim().eq_ignore_ascii_case(key))
        .map(|(_, value)| crate::catalog::unquote(value))
}

fn character_preview(
    sprites: &mut SpriteFile,
    air: Option<&Path>,
    kind: Kind,
) -> Result<Image, String> {
    let candidates = if kind == Kind::Small {
        [Id(9000, 0), Id(9000, 1)]
    } else {
        [Id(9000, 1), Id(9000, 0)]
    };
    let mut failure = "Character has no standard portrait".to_owned();
    for id in candidates {
        if let Some(i) = sprites.find(id) {
            match sprites.decode(i) {
                Ok(image) => return Ok(image),
                Err(e) => failure = e,
            }
        }
    }
    // A static idle frame is a fallback, not gameplay animation execution.
    if let Some(path) = air
        && let Ok(air) = Def::load(path)
        && let Some(action) = animation(&air, 0)
    {
        for id in action.frames.iter().filter_map(|f| f.sprite).take(8) {
            if let Some(i) = sprites.find(Id(id.0, id.1))
                && let Ok(image) = sprites.decode(i)
            {
                return Ok(image);
            }
        }
    }
    Err(failure)
}

fn stage_preview(sprites: &mut SpriteFile, def: &Def) -> Result<Image, String> {
    let actions = animations(def);
    let mut ids = Vec::new();
    for section in def
        .sections
        .iter()
        .filter(|s| s.name.starts_with("bg "))
        .take(32)
    {
        if let Some(id) = section_key(section, "spriteno").and_then(pair) {
            ids.push(id);
        } else if let Some(id) =
            section_key(section, "actionno").and_then(|n| n.parse::<i32>().ok())
            && let Some(action) = actions.get(&id)
            && let Some(sprite) = action.frames.iter().find_map(|f| f.sprite)
        {
            ids.push(Id(sprite.0, sprite.1));
        }
    }
    let mut candidate = None;
    let mut tries = 0;
    for id in ids.into_iter().chain(
        (0..sprites.count().min(8))
            .filter_map(|i| sprites.id(i))
            .collect::<Vec<_>>(),
    ) {
        if tries >= 8 {
            break;
        }
        if let Some(i) = sprites.find(id) {
            tries += 1;
            if let Ok(image) = sprites.decode(i) {
                if image.width >= 128 && image.height >= 96 {
                    return Ok(image);
                }
                if candidate.is_none() {
                    candidate = Some(image);
                }
            }
        }
    }
    candidate.ok_or_else(|| "No decodable representative stage sprite".into())
}

/// The inexpensive manifest and resolved dependency paths are separated from archive indexing.
pub struct Prepared {
    pub manifest: PathBuf,
    pub archive: PathBuf,
    pub air: Option<PathBuf>,
    def: Def,
    kind: Kind,
}

impl Prepared {
    pub fn definition(&self) -> &Def {
        &self.def
    }

    /// Select literal idle hints or, for variable-selected idle states,
    /// a bounded default-palette configuration probe. Action 0 remains
    /// the conventional fallback. Explicit preview overrides win.
    pub fn portrait_candidates(
        &self,
        root: &Path,
        cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<(i32, Animation)>, String> {
        self.idle_candidates(root, cancelled, true)
    }

    /// The actual battle workbench must not inherit a UI-only preview opt-out
    /// or a custom pose override. Use the discovered state-0 hints and AIR 0.
    pub fn battle_candidates(
        &self,
        root: &Path,
        cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<(i32, Animation)>, String> {
        self.idle_candidates(root, cancelled, false)
    }

    fn idle_candidates(
        &self,
        root: &Path,
        mut cancelled: impl FnMut() -> bool,
        preview_override: bool,
    ) -> Result<Vec<(i32, Animation)>, String> {
        if self.kind == Kind::Stage {
            return Ok(vec![]);
        }
        let explicit = preview_override
            .then(|| self.def.get("customengine preview", "action"))
            .flatten()
            .map(|v| {
                v.trim()
                    .parse::<i32>()
                    .map_err(|_| "Invalid preview action".to_owned())
            })
            .transpose()?;
        if explicit.is_some_and(|id| id < 0) {
            return Ok(vec![]);
        }
        let Some(path) = self.air.as_deref() else {
            return Ok(vec![]);
        };
        let air = Def::load(path)?;
        let ids = if let Some(id) = explicit {
            vec![id]
        } else {
            let base = self
                .manifest
                .parent()
                .ok_or("Manifest has no parent directory")?;
            let (mut ids, config_dependent) =
                crate::idle_preview::discover(root, base, &self.def, &mut cancelled)?;
            if config_dependent {
                // Preview assets share a stance across palettes: approximate
                // the DEF's default slot. Live matches use each actual PalNo.
                let palette = self
                    .def
                    .get("info", "pal.defaults")
                    .into_iter()
                    .flat_map(|v| v.split(','))
                    .filter_map(|v| v.trim().parse::<u16>().ok())
                    .find(|v| (1..=12).contains(v))
                    .unwrap_or(1);
                let cancel = std::cell::RefCell::new(&mut cancelled);
                if let Some(id) = crate::state_runtime::configured_idle_action(
                    root,
                    &self.manifest,
                    &air,
                    palette,
                    &|| (cancel.borrow_mut())(),
                ) {
                    ids.retain(|v| *v != id);
                    ids.insert(0, id);
                }
            }
            if cancelled() {
                return Err("Cancelled".into());
            }
            if !ids.contains(&0) {
                ids.push(0);
            }
            ids
        };
        Ok(ids
            .into_iter()
            .filter_map(|id| animation(&air, id).map(|a| (id, a)))
            .collect())
    }

    pub fn open(&self, cache: Option<&ArchiveCache>) -> Result<(SpriteFile, bool), String> {
        if let Some(cache) = cache {
            cache.open(&self.archive)
        } else {
            SpriteFile::open(&self.archive).map(|file| (file, false))
        }
    }

    pub fn decode(&self, sprites: &mut SpriteFile) -> Result<Image, String> {
        if self.kind == Kind::Stage {
            stage_preview(sprites, &self.def)
        } else {
            character_preview(sprites, self.air.as_deref(), self.kind)
        }
    }

    /// Include all inputs actually used by the current decoder, even optional AIR fallback.
    /// ACT is deliberately not included until external palette overrides are supported.
    pub fn cache_key(&self) -> Option<Vec<u8>> {
        // Complete composed first frames have a distinct, versioned key.
        // Never reuse Phase 2C's representative single-sprite thumbnails.
        use std::{fs, time::UNIX_EPOCH};
        let mut key = if self.kind == Kind::Stage {
            b"CE-stage-still-v2".to_vec()
        } else {
            b"CE-thumbnail-v2".to_vec()
        };
        key.push(self.kind as u8);
        let (w, h) = self.kind.limit();
        key.extend(w.to_le_bytes());
        key.extend(h.to_le_bytes());
        for path in [
            Some(self.manifest.as_path()),
            Some(self.archive.as_path()),
            self.air.as_deref(),
        ] {
            let Some(path) = path else {
                key.push(0);
                continue;
            };
            let metadata = fs::metadata(path).ok()?;
            if !metadata.is_file() {
                return None;
            }
            let modified = metadata.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
            let encoded = path.as_os_str().as_encoded_bytes();
            let len = u32::try_from(encoded.len()).ok()?;
            key.push(1);
            key.extend(len.to_le_bytes());
            key.extend(encoded);
            key.extend(metadata.len().to_le_bytes());
            key.extend(modified.as_secs().to_le_bytes());
            key.extend(modified.subsec_nanos().to_le_bytes());
        }
        (key.len() <= 32 * 1024).then_some(key)
    }
}

pub fn prepare(root: &Path, path: &Path, kind: Kind) -> (String, Result<Prepared, String>) {
    let fallback = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Local asset".into());
    let def = match Def::load(path) {
        Ok(def) => def,
        Err(e) => return (fallback, Err(e)),
    };
    let name = def
        .get("info", "displayname")
        .filter(|s| !s.is_empty())
        .or_else(|| def.get("info", "name").filter(|s| !s.is_empty()))
        .unwrap_or(&fallback)
        .chars()
        .take(120)
        .collect();
    let result = (|| {
        let base = path.parent().ok_or("Manifest has no parent directory")?;
        let reference = if kind == Kind::Stage {
            def.get("bgdef", "spr")
        } else {
            def.get("files", "sprite")
                .or_else(|| def.get("files", "spr"))
        }
        .ok_or("No sprite archive reference")?;
        let archive = asset_path(root, base, reference)?;
        let air = if kind != Kind::Stage {
            def.get("files", "anim")
                .and_then(|reference| asset_path(root, base, reference).ok())
        } else {
            None
        };
        Ok(Prepared {
            manifest: path.to_owned(),
            archive,
            air,
            def,
            kind,
        })
    })();
    (name, result)
}

pub fn load(root: &Path, path: &Path, kind: Kind) -> Loaded {
    let (name, prepared) = prepare(root, path, kind);
    let image = prepared.and_then(|p| {
        let (mut sprites, _) = p.open(None)?;
        p.decode(&mut sprites)
    });
    Loaded { name, image }
}
