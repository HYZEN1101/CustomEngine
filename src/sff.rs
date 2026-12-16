//! Small SFF v2 index and preview reader. No executable or external data is loaded.
use crate::catalog::read_bounded;
use std::{ops::Range, path::Path};

const ARCHIVE_LIMIT: usize = 32 * 1024 * 1024;
const MAX_RECORDS: usize = 65_536;
const MAX_PIXELS: usize = 4 * 1024 * 1024;
const MAX_SIDE: usize = 8192;

fn u16_at(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}
fn u32_at(b: &[u8], i: usize) -> usize {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as usize
}
fn range(start: usize, length: usize, limit: usize) -> Result<Range<usize>, String> {
    let end = start
        .checked_add(length)
        .filter(|&v| v <= limit)
        .ok_or("SFF range exceeds data")?;
    Ok(start..end)
}

#[derive(Debug, Clone)]
pub struct Sprite {
    pub group: u16,
    pub number: u16,
    pub width: u16,
    pub height: u16,
    pub axis_x: i16,
    pub axis_y: i16,
    pub format: u8,
    pub depth: u8,
    link: usize,
    data: Range<usize>,
    palette: usize,
}

#[derive(Debug, Clone)]
struct Palette {
    colors: usize,
    link: usize,
    data: Range<usize>,
}

pub struct Archive {
    bytes: Vec<u8>,
    pub sprites: Vec<Sprite>,
    palettes: Vec<Palette>,
    pub minor: u8,
}

pub enum Preview<'a> {
    Indexed {
        pixels: Vec<u8>,
        palette: Vec<[u8; 4]>,
    },
    Png {
        bytes: &'a [u8],
        palette: Vec<[u8; 4]>,
    },
}

impl Archive {
    pub fn load(path: &Path) -> Result<Self, String> {
        Self::parse(read_bounded(path, ARCHIVE_LIMIT)?)
    }

    pub fn parse(bytes: Vec<u8>) -> Result<Self, String> {
        if bytes.len() < 68 || bytes.len() > ARCHIVE_LIMIT || &bytes[..12] != b"ElecbyteSpr\0" {
            return Err("Invalid or oversized SFF header".into());
        }
        if bytes[15] != 2 || bytes[14] != 0 || bytes[13] > 1 {
            return Err("Preview currently supports SFF 2.00/2.01 only".into());
        }
        let minor = bytes[13];
        let sprite_count = u32_at(&bytes, 40);
        let palette_count = u32_at(&bytes, 48);
        if sprite_count > MAX_RECORDS || palette_count > MAX_RECORDS {
            return Err("SFF record limit exceeded".into());
        }
        let sprite_table = range(u32_at(&bytes, 36), sprite_count * 28, bytes.len())?;
        let palette_table = range(u32_at(&bytes, 44), palette_count * 16, bytes.len())?;
        let ldata = range(u32_at(&bytes, 52), u32_at(&bytes, 56), bytes.len())?;
        let tdata = range(u32_at(&bytes, 60), u32_at(&bytes, 64), bytes.len())?;
        let data_range = |block: &Range<usize>, offset: usize, len: usize| {
            // A zero-length record is a link, not an offset into the data.
            if len == 0 {
                return Ok(0..0);
            }
            let local = range(offset, len, block.len())?;
            Ok::<_, String>((block.start + local.start)..(block.start + local.end))
        };
        let mut sprites = Vec::with_capacity(sprite_count);
        for record in bytes[sprite_table].chunks_exact(28) {
            let block = if u16_at(record, 26) & 1 == 0 {
                &ldata
            } else {
                &tdata
            };
            sprites.push(Sprite {
                group: u16_at(record, 0),
                number: u16_at(record, 2),
                width: u16_at(record, 4),
                height: u16_at(record, 6),
                axis_x: u16_at(record, 8) as i16,
                axis_y: u16_at(record, 10) as i16,
                link: u16_at(record, 12) as usize,
                format: record[14],
                depth: record[15],
                data: data_range(block, u32_at(record, 16), u32_at(record, 20))?,
                palette: u16_at(record, 24) as usize,
            });
        }
        let mut palettes = Vec::with_capacity(palette_count);
        for record in bytes[palette_table].chunks_exact(16) {
            palettes.push(Palette {
                colors: u16_at(record, 4) as usize,
                link: u16_at(record, 6) as usize,
                data: data_range(&ldata, u32_at(record, 8), u32_at(record, 12))?,
            });
        }
        Ok(Self {
            bytes,
            sprites,
            palettes,
            minor,
        })
    }

    fn source(&self, index: usize) -> Result<&Sprite, String> {
        let mut index = index;
        for _ in 0..self.sprites.len().min(256) {
            let sprite = self.sprites.get(index).ok_or("Invalid sprite link")?;
            if !sprite.data.is_empty() {
                return Ok(sprite);
            }
            index = sprite.link;
        }
        Err("Sprite link cycle or excessive chain".into())
    }

    fn palette(&self, index: usize) -> Result<Vec<[u8; 4]>, String> {
        let mut index = index;
        for _ in 0..self.palettes.len().min(256) {
            let p = self.palettes.get(index).ok_or("Invalid palette link")?;
            if p.data.is_empty() {
                index = p.link;
                continue;
            }
            if p.colors == 0 || p.colors > 256 || p.data.len() != p.colors * 4 {
                return Err("Unsupported palette size".into());
            }
            let mut colors = vec![[0, 0, 0, 0]; 256];
            for (i, rgba) in self.bytes[p.data.clone()].chunks_exact(4).enumerate() {
                colors[i] = [
                    rgba[0],
                    rgba[1],
                    rgba[2],
                    if i == 0 {
                        0
                    } else if self.minor == 0 {
                        255
                    } else {
                        rgba[3]
                    },
                ];
            }
            return Ok(colors);
        }
        Err("Palette link cycle or excessive chain".into())
    }

    pub fn can_preview(&self, index: usize) -> bool {
        self.source(index)
            .is_ok_and(|s| s.depth == 8 && matches!(s.format, 0 | 2 | 3 | 4 | 10))
    }

    /// The linked record has its own palette and axes; use the source image dimensions.
    pub fn dimensions(&self, index: usize) -> Result<(u32, u32), String> {
        let s = self.source(index)?;
        let (w, h) = (usize::from(s.width), usize::from(s.height));
        if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || w * h > MAX_PIXELS {
            return Err("Sprite dimension limit exceeded".into());
        }
        Ok((w as u32, h as u32))
    }

    pub fn preview(&self, index: usize) -> Result<Preview<'_>, String> {
        let selected = self.sprites.get(index).ok_or("Invalid sprite index")?;
        let source = self.source(index)?;
        if source.depth != 8 {
            return Err("Only indexed 8-bit sprites supported in this preview".into());
        }
        let (w, h) = self.dimensions(index)?;
        let count = (w * h) as usize;
        let data = &self.bytes[source.data.clone()];
        let palette = self.palette(selected.palette)?;
        match source.format {
            3 | 4 => {
                let pixels = crate::sprite_decode::indexed(source.format, data, count)?;
                Ok(Preview::Indexed { pixels, palette })
            }
            0 => {
                if data.len() != count {
                    return Err("Raw sprite length mismatch".into());
                }
                Ok(Preview::Indexed {
                    pixels: data.to_vec(),
                    palette,
                })
            }
            2 => {
                if data.len() < 4 || u32_at(data, 0) != count {
                    return Err("Invalid RLE8 size".into());
                }
                let mut pixels = Vec::with_capacity(count);
                let mut input = data[4..].iter().copied();
                while let Some(byte) = input.next() {
                    let (len, color) = if byte & 0xC0 == 0x40 {
                        (
                            usize::from(byte & 0x3F),
                            input.next().ok_or("Truncated RLE8 run")?,
                        )
                    } else {
                        (1, byte)
                    };
                    if len == 0 || pixels.len() + len > count {
                        return Err("Invalid RLE8 output size".into());
                    }
                    pixels.resize(pixels.len() + len, color);
                }
                if pixels.len() != count {
                    return Err("Incomplete RLE8 output".into());
                }
                Ok(Preview::Indexed { pixels, palette })
            }
            10 => {
                if data.len() < 37 || u32_at(data, 0) != count {
                    return Err("Invalid indexed PNG size".into());
                }
                let png = &data[4..];
                validate_png(png, w, h)?;
                Ok(Preview::Png {
                    bytes: png,
                    palette,
                })
            }
            f => Err(format!("SFF format {f} is indexed but not decoded yet")),
        }
    }
}

// Validate the IHDR and chunk extents before handing a trusted local PNG to SDL.
// Limit decoding to non-interlaced 8-bit indexed sprites and a small chunk allowlist.
fn validate_png(png: &[u8], w: u32, h: u32) -> Result<(), String> {
    if png.len() < 33 || &png[..8] != b"\x89PNG\r\n\x1a\n" || &png[8..16] != b"\0\0\0\rIHDR" {
        return Err("Invalid PNG header".into());
    }
    let be = |b: &[u8]| u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
    if be(&png[16..20]) != w || be(&png[20..24]) != h || png[24..29] != [8, 3, 0, 0, 0] {
        return Err("Unsupported PNG encoding or dimensions".into());
    }
    let mut pos = 8;
    let mut saw_data = false;
    let mut saw_palette = false;
    while pos < png.len() {
        let header = range(pos, 8, png.len())?;
        let length = be(&png[header.start..header.start + 4]) as usize;
        let kind = &png[pos + 4..pos + 8];
        let chunk_end = range(
            pos + 8,
            length.checked_add(4).ok_or("PNG chunk overflow")?,
            png.len(),
        )?
        .end;
        match kind {
            b"IHDR" if pos == 8 && length == 13 => {}
            b"PLTE"
                if !saw_palette && !saw_data && length > 0 && length <= 768 && length % 3 == 0 =>
            {
                saw_palette = true;
            }
            b"IDAT" if saw_palette => {
                saw_data = true;
            }
            b"sBIT" if length == 3 => {}
            b"pHYs" if length == 9 => {}
            b"tRNS" if !saw_data && length <= 256 => {}
            b"IEND" => {}
            _ => return Err("Unsupported PNG chunk in preview".into()),
        }
        if kind == b"IEND" {
            return if saw_data && length == 0 && chunk_end == png.len() {
                Ok(())
            } else {
                Err("Invalid PNG ending".into())
            };
        }
        pos = chunk_end;
    }
    Err("PNG missing IEND".into())
}

pub fn expand_indexed(indices: &[u8], palette: &[[u8; 4]]) -> Result<Vec<u8>, String> {
    if indices.len() > MAX_PIXELS || palette.len() != 256 {
        return Err("Invalid indexed preview".into());
    }
    let mut rgba = Vec::with_capacity(indices.len() * 4);
    for &index in indices {
        rgba.extend_from_slice(&palette[usize::from(index)]);
    }
    Ok(rgba)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Vec<u8> {
        // Two original 2x1 sprites (second linked), one two-color palette.
        let mut b = vec![0; 150];
        b[..12].copy_from_slice(b"ElecbyteSpr\0");
        b[15] = 2;
        let put32 = |b: &mut [u8], i: usize, v: u32| b[i..i + 4].copy_from_slice(&v.to_le_bytes());
        for (i, v) in [
            (36, 68),
            (40, 2),
            (44, 124),
            (48, 1),
            (52, 140),
            (56, 10),
            (60, 150),
        ] {
            put32(&mut b, i, v);
        }
        for off in [68, 96] {
            b[off + 4] = 2;
            b[off + 6] = 1;
            b[off + 15] = 8;
        }
        b[98] = 1;
        put32(&mut b, 84, 8);
        put32(&mut b, 88, 2);
        b[128] = 2;
        put32(&mut b, 136, 8);
        b[140..150].copy_from_slice(&[0, 0, 0, 0, 200, 100, 50, 255, 0, 1]);
        b
    }

    #[test]
    fn raw_and_linked_sprite() {
        let a = Archive::parse(fixture()).unwrap();
        assert_eq!(a.dimensions(1).unwrap(), (2, 1));
        let Preview::Indexed { pixels, palette } = a.preview(1).unwrap() else {
            panic!("expected raw");
        };
        assert_eq!(
            expand_indexed(&pixels, &palette).unwrap(),
            [0, 0, 0, 0, 200, 100, 50, 255]
        );
    }

    #[test]
    fn rejects_truncated_ranges_and_cycles() {
        let mut bytes = fixture();
        bytes[88..92].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Archive::parse(bytes).is_err());
        let mut bytes = fixture();
        bytes[88..92].fill(0);
        let a = Archive::parse(bytes).unwrap();
        assert!(a.preview(1).is_err());
        for len in 0..68 {
            assert!(Archive::parse(vec![0; len]).is_err());
        }
    }
}
