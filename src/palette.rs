//! Bounded legacy character palette import. Only the active preview worker
//! opens palette files; ordinary portraits and stages retain authored colors.
use crate::{
    catalog::{Def, read_bounded, resolve},
    sprite_file::{Id, SpriteFile},
};
use std::{collections::BTreeMap, path::Path};

const MAX_PALETTES: u16 = 12;
const ACT_BYTES: usize = 768;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PaletteInfo {
    pub slots: Vec<u16>,
    pub chosen: Option<u16>,
    pub default: Option<u16>,
}

/// MUGEN ACT stores 256 RGB triples in reverse index order.
pub fn parse_act(bytes: &[u8]) -> Result<Vec<[u8; 4]>, String> {
    if bytes.len() != ACT_BYTES {
        return Err("Expected a 768-byte legacy ACT palette".into());
    }
    let mut colors = vec![[0; 4]; 256];
    for (index, c) in bytes.chunks_exact(3).rev().enumerate() {
        colors[index] = [c[0], c[1], c[2], if index == 0 { 0 } else { 255 }];
    }
    Ok(colors)
}

/// Immutable color tables shared by all playback variants of a fighter.
#[derive(Default)]
pub struct PaletteBank {
    pub info: PaletteInfo,
    options: BTreeMap<u16, Vec<[u8; 4]>>,
    effects: BTreeMap<Id, Vec<[u8; 4]>>,
}
impl PaletteBank {
    pub fn chosen(&self, requested: Option<u16>) -> Option<u16> {
        requested
            .filter(|p| self.options.contains_key(p))
            .or(self.info.default)
    }
    pub fn colors(&self, requested: Option<u16>) -> Option<&[[u8; 4]]> {
        self.options
            .get(&self.chosen(requested)?)
            .map(Vec::as_slice)
    }
    /// Loaded once by the battle worker, not by roster preview jobs.
    pub fn load_effects(
        &mut self,
        sprites: &mut SpriteFile,
        cancelled: impl FnMut() -> bool,
    ) -> Result<(), String> {
        self.effects = sprites.effect_palettes(cancelled)?;
        Ok(())
    }
    /// No fallback to the selected player slot on an invalid explicit ID.
    pub fn effect_colors(&self, id: Id) -> Option<&[[u8; 4]]> {
        self.effects
            .get(&id)
            .or_else(|| {
                if id.0 == 1 {
                    self.options.get(&id.1)
                } else {
                    None
                }
            })
            .map(Vec::as_slice)
    }
    pub fn bytes(&self) -> usize {
        self.options
            .values()
            .chain(self.effects.values())
            .map(|c| c.capacity() * 4)
            .sum()
    }
}
pub fn configure(
    root: &Path,
    manifest: &Path,
    def: &Def,
    sprites: &mut SpriteFile,
    requested: Option<u16>,
    cancelled: impl FnMut() -> bool,
) -> Result<PaletteInfo, String> {
    let bank = load_bank(root, manifest, def, sprites, cancelled)?;
    let chosen = bank.chosen(requested);
    if let Some(colors) = bank.colors(requested) {
        sprites.set_character_palette(colors.to_vec());
    }
    Ok(PaletteInfo {
        chosen,
        ..bank.info
    })
}

pub fn load_bank(
    root: &Path,
    manifest: &Path,
    def: &Def,
    sprites: &mut SpriteFile,
    mut cancelled: impl FnMut() -> bool,
) -> Result<PaletteBank, String> {
    if sprites.character_palette_base().is_none() {
        return Ok(PaletteBank::default());
    }
    let base = manifest.parent().ok_or("Manifest has no parent")?;
    let mut options = BTreeMap::new();
    for slot in 1..=MAX_PALETTES {
        if cancelled() {
            return Err("Cancelled".into());
        }
        // Native SFF2 group 1 palettes are preferred. ACT can fill
        // missing selectable slots; SFF1 uses ACT plus its embedded base.
        if let Ok(Some(colors)) = sprites.embedded_character_palette(slot) {
            options.insert(slot, colors);
            continue;
        }
        let Some(reference) = def.get("files", &format!("pal{slot}")) else {
            continue;
        };
        let Some(path) = [base, root, &root.join("data")]
            .into_iter()
            .find_map(|b| resolve(root, b, reference).ok().filter(|p| p.is_file()))
        else {
            continue;
        };
        let Ok(bytes) = read_bounded(&path, ACT_BYTES) else {
            continue;
        };
        if let Ok(colors) = parse_act(&bytes) {
            options.insert(slot, colors);
        }
    }
    let default = def
        .get("info", "pal.defaults")
        .into_iter()
        .flat_map(|v| v.split(','))
        .filter_map(|v| v.trim().parse::<u16>().ok())
        .find(|p| options.contains_key(p))
        .or_else(|| options.keys().next().copied());
    let slots = options.keys().copied().collect();
    Ok(PaletteBank {
        info: PaletteInfo {
            slots,
            chosen: default,
            default,
        },
        options,
        effects: BTreeMap::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn act_is_reverse_rgb_and_index_zero_is_transparent() {
        let mut input = vec![0; 768];
        input[..3].copy_from_slice(&[1, 2, 3]);
        input[765..].copy_from_slice(&[4, 5, 6]);
        let p = parse_act(&input).unwrap();
        assert_eq!(p[255], [1, 2, 3, 255]);
        assert_eq!(p[0], [4, 5, 6, 0]);
        assert!(parse_act(&input[..767]).is_err());
    }
}
