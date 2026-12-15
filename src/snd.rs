//! Short PCM cues from a local SND archive. No codec DLLs or music buffering.
use crate::{catalog::read_bounded, scene::SpriteId};
use std::{collections::BTreeMap, ops::Range, path::Path};

const BANK_LIMIT: usize = 16 * 1024 * 1024;
const CUE_SECONDS: usize = 8;
pub const OUTPUT_RATE: u32 = 48_000;

fn le32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        b.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}
fn le16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        b.get(at..at.checked_add(2)?)?.try_into().ok()?,
    ))
}
fn checked_range(start: usize, len: usize, max: usize) -> Result<Range<usize>, String> {
    let end = start
        .checked_add(len)
        .filter(|&end| end <= max)
        .ok_or("Sound range exceeds data")?;
    Ok(start..end)
}

pub struct SoundBank {
    bytes: Vec<u8>,
    records: BTreeMap<(u16, u16), Range<usize>>,
}

impl SoundBank {
    pub fn load(path: &Path) -> Result<Self, String> {
        Self::parse(read_bounded(path, BANK_LIMIT)?)
    }

    pub fn parse(bytes: Vec<u8>) -> Result<Self, String> {
        if bytes.len() < 24
            || bytes.len() > BANK_LIMIT
            || &bytes[..12] != b"ElecbyteSnd\0"
            || bytes[15] != 1
        {
            return Err("Invalid or unsupported SND header".into());
        }
        let count = le32(&bytes, 16).ok_or("Missing SND sound count")? as usize;
        if count > 4096 {
            return Err("SND record count exceeds limit".into());
        }
        let mut pos = le32(&bytes, 20).ok_or("Missing SND offset")? as usize;
        let mut records = BTreeMap::new();
        for i in 0..count {
            if pos < 24 {
                return Err("Invalid SND record offset".into());
            }
            let header = checked_range(pos, 16, bytes.len())?;
            let next = le32(&bytes, pos).ok_or("Missing SND next offset")? as usize;
            let size = le32(&bytes, pos + 4).ok_or("Missing SND sound size")? as usize;
            let group = le32(&bytes, pos + 8).ok_or("Missing SND group")?;
            let number = le32(&bytes, pos + 12).ok_or("Missing SND number")?;
            let payload = checked_range(header.end, size, bytes.len())?;
            if i + 1 < count && (next < payload.end || next >= bytes.len()) {
                return Err("Overlapping or cyclic SND record".into());
            }
            if let (Ok(g), Ok(n)) = (u16::try_from(group), u16::try_from(number)) {
                records.insert((g, n), payload);
            }
            pos = next;
        }
        Ok(Self { bytes, records })
    }

    pub fn count(&self) -> usize {
        self.records.len()
    }

    pub fn cue(&self, id: SpriteId) -> Result<Vec<u8>, String> {
        let range = self
            .records
            .get(&(id.0, id.1))
            .ok_or("Sound cue not present")?;
        pcm_stereo(&self.bytes[range.clone()])
    }
}

pub fn pcm_stereo(wav: &[u8]) -> Result<Vec<u8>, String> {
    if wav.len() < 12 || &wav[..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return Err("Cue is not a RIFF/WAV".into());
    }
    let end = 8_usize
        .checked_add(le32(wav, 4).ok_or("Missing RIFF length")? as usize)
        .filter(|&end| end <= wav.len() && end >= 12)
        .ok_or("RIFF length invalid")?;
    let mut pos = 12;
    let mut format = None;
    let mut data = None;
    while pos < end {
        let header = checked_range(pos, 8, end)?;
        let size = le32(wav, pos + 4).ok_or("Missing WAV chunk length")? as usize;
        let payload = checked_range(header.end, size, end)?;
        match &wav[pos..pos + 4] {
            b"fmt " if size >= 16 => {
                let b = &wav[payload.clone()];
                format = Some((
                    le16(b, 0).unwrap_or(0),
                    le16(b, 2).unwrap_or(0),
                    le32(b, 4).unwrap_or(0),
                    le16(b, 12).unwrap_or(0),
                    le16(b, 14).unwrap_or(0),
                ));
            }
            b"data" => data = Some(payload.clone()),
            _ => {}
        }
        pos = payload
            .end
            .checked_add(size % 2)
            .ok_or("WAV padding overflow")?;
        if pos > end {
            return Err("WAV padding outside RIFF".into());
        }
    }
    let (encoding, channels, rate, alignment, bits) = format.ok_or("Missing WAV format")?;
    if encoding != 1
        || !matches!(channels, 1 | 2)
        || !matches!(bits, 8 | 16)
        || !(8000..=96_000).contains(&rate)
        || alignment != channels * (bits / 8)
    {
        return Err("Only mono/stereo 8-bit or 16-bit PCM cues supported".into());
    }
    let data = &wav[data.ok_or("Missing WAV data")?];
    let stride = usize::from(alignment);
    let frames = data.len() / stride;
    if frames == 0 || frames > rate as usize * CUE_SECONDS || data.len() % stride != 0 {
        return Err("Cue length invalid or exceeds short sound budget".into());
    }
    let output_frames =
        ((frames as u64 * OUTPUT_RATE as u64 + rate as u64 - 1) / rate as u64) as usize;
    let mut output = Vec::with_capacity(output_frames * 4);
    let sample = |frame: usize, channel: usize| -> i32 {
        let channel = channel.min(usize::from(channels) - 1);
        let offset = frame * stride + channel * usize::from(bits / 8);
        if bits == 8 {
            (i32::from(data[offset]) - 128) * 256
        } else {
            i32::from(i16::from_le_bytes([data[offset], data[offset + 1]]))
        }
    };
    for out in 0..output_frames {
        let phase = out as u64 * rate as u64;
        let frame = (phase / OUTPUT_RATE as u64) as usize;
        let frame = frame.min(frames - 1);
        let next = (frame + 1).min(frames - 1);
        let fraction = (phase % OUTPUT_RATE as u64) as i32;
        for channel in 0..2 {
            let a = sample(frame, channel);
            let b = sample(next, channel);
            let mixed = a + (((b - a) as i64 * fraction as i64) / OUTPUT_RATE as i64) as i32;
            // Conservative cue gain; user-facing independent volume controls can follow.
            let mixed = (mixed * 2 / 5) as i16;
            output.extend_from_slice(&mixed.to_le_bytes());
        }
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn wav() -> Vec<u8> {
        let mut b = Vec::new();
        b.extend(b"RIFF");
        b.extend(38u32.to_le_bytes());
        b.extend(b"WAVEfmt ");
        b.extend(16u32.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(48_000u32.to_le_bytes());
        b.extend(48_000u32.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(8u16.to_le_bytes());
        b.extend(b"data");
        b.extend(2u32.to_le_bytes());
        b.extend([128, 255]);
        b
    }
    #[test]
    fn original_pcm_cue_resamples_to_stereo() {
        let out = pcm_stereo(&wav()).unwrap();
        assert_eq!(out.len(), 8);
        assert_eq!(&out[..4], &[0; 4]);
        assert_eq!(&out[4..6], &out[6..8]);
        assert!(pcm_stereo(&wav()[..40]).is_err());
    }
    #[test]
    fn bank_rejects_overlapping_records() {
        let mut b = vec![0; 64];
        b[..12].copy_from_slice(b"ElecbyteSnd\0");
        b[15] = 1;
        b[16..20].copy_from_slice(&2u32.to_le_bytes());
        b[20..24].copy_from_slice(&24u32.to_le_bytes());
        b[24..28].copy_from_slice(&24u32.to_le_bytes());
        assert!(SoundBank::parse(b).is_err());
    }
}
