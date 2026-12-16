//! Bounded legacy character palette import. Only the active preview worker
//! opens palette files; ordinary portraits and stages retain authored colors.
use crate::{
    catalog::{Def, read_bounded, resolve},
    sprite_file::SpriteFile,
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

pub fn configure(
    root: &Path,
    manifest: &Path,
    def: &Def,
    sprites: &mut SpriteFile,
    requested: Option<u16>,
    mut cancelled: impl FnMut() -> bool,
) -> Result<PaletteInfo, String> {
    if sprites.character_palette_base().is_none() {
        return Ok(PaletteInfo::default());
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
    let chosen = requested.filter(|p| options.contains_key(p)).or(default);
    let slots = options.keys().copied().collect();
    if let Some(slot) = chosen {
        sprites.set_character_palette(options.remove(&slot).expect("chosen palette"));
    }
    Ok(PaletteInfo {
        slots,
        chosen,
        default,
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
