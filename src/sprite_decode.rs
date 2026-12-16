//! Independent bounded indexed compression and PCX readers.
pub const MAX_PIXELS: usize = 4 * 1024 * 1024;
pub const MAX_SIDE: usize = 8192;

pub fn dimensions(w: usize, h: usize) -> Result<usize, String> {
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
        return Err("Sprite dimension limit exceeded".into());
    }
    w.checked_mul(h)
        .filter(|&n| n <= MAX_PIXELS)
        .ok_or_else(|| "Sprite pixel budget exceeded".into())
}

fn read(data: &[u8], cursor: &mut usize) -> Result<u8, String> {
    let b = *data.get(*cursor).ok_or("Truncated compressed sprite")?;
    *cursor += 1;
    Ok(b)
}

fn run(out: &mut Vec<u8>, color: u8, count: usize, expected: usize) -> Result<(), String> {
    let end = out
        .len()
        .checked_add(count)
        .filter(|&n| count != 0 && n <= expected)
        .ok_or("Run exceeds sprite output")?;
    out.resize(end, color);
    Ok(())
}

/// Decode the SFF v2 RLE packet stream, including its four-byte pixel count.
pub fn indexed(format: u8, data: &[u8], expected: usize) -> Result<Vec<u8>, String> {
    if expected == 0 || expected > MAX_PIXELS {
        return Err("Invalid decoded sprite size".into());
    }
    if format == 0 {
        return if data.len() == expected {
            Ok(data.to_vec())
        } else {
            Err("Raw indexed sprite size mismatch".into())
        };
    }
    let header = data.get(..4).ok_or("Missing compressed size")?;
    if u32::from_le_bytes(header.try_into().map_err(|_| "Invalid compressed header")?) as usize
        != expected
    {
        return Err("Compressed pixel count mismatch".into());
    }
    let mut i = 4;
    let mut out = Vec::with_capacity(expected);
    match format {
        2 => {
            while out.len() < expected {
                let b = read(data, &mut i)?;
                if b & 0xc0 == 0x40 {
                    let color = read(data, &mut i)?;
                    run(&mut out, color, usize::from(b & 0x3f), expected)?;
                } else {
                    run(&mut out, b, 1, expected)?;
                }
            }
        }
        3 => {
            // A packet starts with an extended run (default color 0), followed
            // by a counted list of compact color/run pairs. Lengths are biased by 1.
            while out.len() < expected {
                let len = usize::from(read(data, &mut i)?) + 1;
                let descriptor = read(data, &mut i)?;
                let color = if descriptor & 0x80 != 0 {
                    read(data, &mut i)?
                } else {
                    0
                };
                if color > 31 {
                    return Err("Invalid 5-bit RLE color".into());
                }
                run(&mut out, color, len, expected)?;
                for _ in 0..(descriptor & 0x7f) {
                    let pair = read(data, &mut i)?;
                    run(&mut out, pair & 31, usize::from(pair >> 5) + 1, expected)?;
                }
            }
        }
        4 => {
            // LZ5 control bits choose a run or a backwards copy. Four short
            // copies share their top two descriptor bits as a recycled offset.
            let mut recycled = 0u8;
            let mut short_copies = 0u8;
            while out.len() < expected {
                let control = read(data, &mut i)?;
                for bit in 0..8 {
                    if out.len() == expected {
                        break;
                    }
                    let descriptor = read(data, &mut i)?;
                    if control & (1 << bit) == 0 {
                        let len = if descriptor >> 5 == 0 {
                            usize::from(read(data, &mut i)?) + 8
                        } else {
                            usize::from(descriptor >> 5)
                        };
                        run(&mut out, descriptor & 31, len, expected)?;
                    } else {
                        let (distance, len) = if descriptor & 63 == 0 {
                            let low = usize::from(read(data, &mut i)?);
                            let high = usize::from(descriptor & 192) << 2;
                            ((high | low) + 1, usize::from(read(data, &mut i)?) + 3)
                        } else {
                            let len = usize::from(descriptor & 63) + 1;
                            recycled = (recycled << 2) | (descriptor >> 6);
                            short_copies += 1;
                            let distance = if short_copies == 4 {
                                let d = usize::from(recycled) + 1;
                                recycled = 0;
                                short_copies = 0;
                                d
                            } else {
                                usize::from(read(data, &mut i)?) + 1
                            };
                            (distance, len)
                        };
                        if distance > out.len() || out.len() + len > expected {
                            return Err("Invalid LZ5 backwards copy".into());
                        }
                        for _ in 0..len {
                            let value = out[out.len() - distance];
                            out.push(value);
                        }
                    }
                }
            }
        }
        _ => return Err(format!("Unsupported indexed compression {format}")),
    }
    if out.len() != expected || i != data.len() {
        return Err("Compressed sprite length mismatch".into());
    }
    Ok(out)
}

fn word(data: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([data[at], data[at + 1]])
}

pub struct Pcx {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}
pub fn pcx(data: &[u8], has_palette: bool) -> Result<Pcx, String> {
    if data.len() < 128
        || data[0] != 10
        || !matches!(data[2], 0 | 1)
        || data[3] != 8
        || data[65] != 1
    {
        return Err("Only single-plane 8-bit PCX supported".into());
    }
    let (xmin, ymin, xmax, ymax) = (word(data, 4), word(data, 6), word(data, 8), word(data, 10));
    let w = usize::from(xmax.checked_sub(xmin).ok_or("Invalid PCX x bounds")?) + 1;
    let h = usize::from(ymax.checked_sub(ymin).ok_or("Invalid PCX y bounds")?) + 1;
    dimensions(w, h)?;
    let pitch = usize::from(word(data, 66));
    if pitch < w || pitch > MAX_SIDE * 2 || pitch * h > MAX_PIXELS * 2 {
        return Err("PCX stride exceeds budget".into());
    }
    let end = if has_palette {
        let at = data
            .len()
            .checked_sub(769)
            .filter(|&p| p >= 128 && data[p] == 12)
            .ok_or("Missing PCX palette marker")?;
        at
    } else {
        data.len()
    };
    let body = &data[..end];
    let mut i = 128;
    let mut padded = Vec::with_capacity(pitch * h);
    while padded.len() < pitch * h {
        let b = read(body, &mut i)?;
        if data[2] == 1 && b & 0xc0 == 0xc0 {
            let color = read(body, &mut i)?;
            run(&mut padded, color, usize::from(b & 63), pitch * h)?;
        } else {
            run(&mut padded, b, 1, pitch * h)?;
        }
    }
    let mut pixels = Vec::with_capacity(w * h);
    for row in padded.chunks_exact(pitch) {
        pixels.extend_from_slice(&row[..w]);
    }
    Ok(Pcx {
        width: w as u32,
        height: h as u32,
        pixels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn packed(n: u32, body: &[u8]) -> Vec<u8> {
        let mut v = n.to_le_bytes().to_vec();
        v.extend_from_slice(body);
        v
    }
    #[test]
    fn rle5_literal_color_and_compact_runs() {
        assert_eq!(
            indexed(3, &packed(5, &[1, 0x81, 3, 0x44]), 5).unwrap(),
            [3, 3, 4, 4, 4]
        );
        assert!(indexed(3, &packed(2, &[7, 0]), 2).is_err());
    }
    #[test]
    fn lz5_runs_and_overlapping_backwards_copy() {
        assert_eq!(indexed(4, &packed(5, &[2, 0x22, 3, 0]), 5).unwrap(), [2; 5]);
        assert!(indexed(4, &packed(2, &[1, 1, 0]), 2).is_err());
        assert!(indexed(4, &packed(2, &[0, 0, 0]), 2).is_err());
    }
    #[test]
    fn lz5_recycled_short_offset_and_long_run() {
        // Four 2-pixel backreferences at distance 1. Last offset is recycled.
        let body = [0x1e, 0x21, 1, 0, 1, 0, 1, 0, 1];
        assert_eq!(indexed(4, &packed(9, &body), 9).unwrap(), [1; 9]);
        assert_eq!(indexed(4, &packed(10, &[0, 3, 2]), 10).unwrap(), [3; 10]);
    }
    #[test]
    fn pcx_padding_and_truncation() {
        let mut p = vec![0; 128];
        p[0] = 10;
        p[2] = 1;
        p[3] = 8;
        p[8] = 2;
        p[65] = 1;
        p[66] = 4;
        p.extend([1, 2, 3, 99]);
        let decoded = pcx(&p, false).unwrap();
        assert_eq!((decoded.width, decoded.height), (3, 1));
        assert_eq!(decoded.pixels, [1, 2, 3]);
        p.pop();
        assert!(pcx(&p, false).is_err());
    }
}
