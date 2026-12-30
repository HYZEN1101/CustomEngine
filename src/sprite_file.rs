//! Seekable SFF directory reader. Fighter archives are never read in their entirety.
use crate::sprite_decode::{dimensions, indexed, pcx};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
    time::SystemTime,
};

const MAX_RECORDS: usize = 65_536;
const PAYLOAD_LIMIT: usize = 16 * 1024 * 1024;
type Palette = Vec<[u8; 4]>;
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Id(pub u16, pub u16);

pub enum ImageData {
    Indexed(Vec<u8>, Palette),
    IndexedPng(Vec<u8>, Palette),
    TruecolorPng(Vec<u8>),
    Rgba(Vec<u8>),
}
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub data: ImageData,
}

#[derive(Clone, Copy, Debug)]
struct Record {
    id: Id,
    width: u16,
    height: u16,
    axis: (i16, i16),
    offset: u64,
    length: usize,
    linked: usize,
    palette: Option<usize>,
    format: u8,
    depth: u8,
    own_palette: bool,
}
#[derive(Clone, Copy)]
struct PalRecord {
    id: Id,
    offset: u64,
    length: usize,
    colors: usize,
    link: usize,
}
struct Directory {
    len: u64,
    major: u8,
    minor: u8,
    records: Vec<Record>,
    palettes: Vec<PalRecord>,
    lookup: BTreeMap<Id, usize>,
}

pub struct SpriteFile {
    file: File,
    directory: Arc<Directory>,
    // Per-reader only: never mutate the shared immutable SFF directory.
    remap: Option<(usize, Palette)>,
}

// Budget includes a conservative allowance for the lookup tree and record capacity.
const INDEX_BUDGET: usize = 16 * 1024 * 1024;
const INDEX_ENTRIES: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Stamp {
    path: PathBuf,
    len: u64,
    modified: SystemTime,
}
struct CachedIndex {
    directory: Arc<Directory>,
    bytes: usize,
    used: u64,
}

#[derive(Default)]
struct IndexState {
    entries: BTreeMap<Stamp, CachedIndex>,
    building: BTreeSet<Stamp>,
    bytes: usize,
    clock: u64,
}

/// Immutable metadata is shared; each worker owns its own file handle.
#[derive(Default)]
pub struct ArchiveCache {
    state: Mutex<IndexState>,
    ready: Condvar,
}

impl ArchiveCache {
    pub fn open(&self, path: &Path) -> Result<(SpriteFile, bool), String> {
        let mut file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let metadata = file.metadata().map_err(|e| e.to_string())?;
        if !metadata.is_file() {
            return Err("Not a regular sprite file".into());
        }
        let len = metadata.len();
        let Ok(modified) = metadata.modified() else {
            let directory = Arc::new(Directory::parse(&mut file, len)?);
            return Ok((
                SpriteFile {
                    file,
                    directory,
                    remap: None,
                },
                false,
            ));
        };
        let stamp = Stamp {
            path: path.to_owned(),
            len,
            modified,
        };
        let mut state = self.state.lock().unwrap();
        loop {
            state.clock = state.clock.saturating_add(1);
            let used = state.clock;
            if let Some(entry) = state.entries.get_mut(&stamp) {
                entry.used = used;
                return Ok((
                    SpriteFile {
                        file,
                        directory: Arc::clone(&entry.directory),
                        remap: None,
                    },
                    true,
                ));
            }
            if state.building.insert(stamp.clone()) {
                break;
            }
            state = self.ready.wait(state).unwrap();
        }
        drop(state);
        let result = Directory::parse(&mut file, len).and_then(|directory| {
            let now = file.metadata().map_err(|e| e.to_string())?;
            if now.len() != len || now.modified().ok() != Some(modified) {
                return Err("Sprite archive changed while indexing".into());
            }
            Ok(Arc::new(directory))
        });
        let mut state = self.state.lock().unwrap();
        state.building.remove(&stamp);
        if let Ok(directory) = &result {
            let bytes = directory.records.capacity() * (std::mem::size_of::<Record>() + 64)
                + directory.palettes.capacity() * std::mem::size_of::<PalRecord>()
                + 512;
            if bytes <= INDEX_BUDGET {
                while state.bytes + bytes > INDEX_BUDGET || state.entries.len() >= INDEX_ENTRIES {
                    let Some(old) = state
                        .entries
                        .iter()
                        .min_by_key(|(_, e)| e.used)
                        .map(|(k, _)| k.clone())
                    else {
                        break;
                    };
                    if let Some(entry) = state.entries.remove(&old) {
                        state.bytes -= entry.bytes;
                    }
                }
                let used = state.clock;
                state.entries.insert(
                    stamp,
                    CachedIndex {
                        directory: Arc::clone(directory),
                        bytes,
                        used,
                    },
                );
                state.bytes += bytes;
            }
        }
        self.ready.notify_all();
        result.map(|directory| {
            (
                SpriteFile {
                    file,
                    directory,
                    remap: None,
                },
                false,
            )
        })
    }

    pub fn estimated_bytes(&self) -> usize {
        self.state.lock().unwrap().bytes
    }
}

fn u16le(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}
fn u32le(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}
fn read_exact_at(file: &mut File, len: u64, offset: u64, bytes: &mut [u8]) -> Result<(), String> {
    if bytes.len() > PAYLOAD_LIMIT
        || offset
            .checked_add(bytes.len() as u64)
            .is_none_or(|end| end > len)
    {
        return Err("Sprite file read exceeds bounds or budget".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileExt;
        file.read_exact_at(bytes, offset).map_err(|e| e.to_string())
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt;
        let mut filled = 0;
        while filled < bytes.len() {
            match file.seek_read(&mut bytes[filled..], offset + filled as u64) {
                Ok(0) => return Err("Unexpected end of sprite file".into()),
                Ok(n) => filled += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
        Ok(())
    }
    #[cfg(not(any(unix, windows)))]
    {
        use std::io::{Read, Seek, SeekFrom};
        file.seek(SeekFrom::Start(offset))
            .map_err(|e| e.to_string())?;
        file.read_exact(bytes).map_err(|e| e.to_string())
    }
}
fn read_at(file: &mut File, len: u64, offset: u64, size: usize) -> Result<Vec<u8>, String> {
    if size > PAYLOAD_LIMIT || offset.checked_add(size as u64).is_none_or(|end| end > len) {
        return Err("Sprite file read exceeds bounds or budget".into());
    }
    let mut bytes = vec![0; size];
    read_exact_at(file, len, offset, &mut bytes)?;
    Ok(bytes)
}

fn block_read(
    base: u64,
    block_len: u64,
    offset: u32,
    size: u32,
    file_len: u64,
) -> Result<(u64, usize), String> {
    if size == 0 {
        return Ok((0, 0));
    }
    let offset = u64::from(offset);
    let size = u64::from(size);
    if offset.checked_add(size).is_none_or(|n| n > block_len)
        || base
            .checked_add(offset)
            .and_then(|n| n.checked_add(size))
            .is_none_or(|n| n > file_len)
    {
        return Err("Sprite block exceeds file bounds".into());
    }
    Ok((base + offset, size as usize))
}

impl Directory {
    fn parse(file: &mut File, len: u64) -> Result<Self, String> {
        let head = read_at(file, len, 0, 68)?;
        if &head[..12] != b"ElecbyteSpr\0" {
            return Err("Bad SFF signature".into());
        }
        let major = head[15];
        let minor = head[13];
        let mut result = Self {
            len,
            major,
            minor,
            records: Vec::new(),
            palettes: Vec::new(),
            lookup: BTreeMap::new(),
        };
        match major {
            1 => result.read_v1(file, &head)?,
            2 if head[14] == 0 && minor <= 1 => result.read_v2(file, &head)?,
            _ => return Err("Unsupported SFF version".into()),
        }
        for (i, record) in result.records.iter().enumerate() {
            result.lookup.entry(record.id).or_insert(i);
        }
        Ok(result)
    }

    fn read_v1(&mut self, file: &mut File, head: &[u8]) -> Result<(), String> {
        let count = u32le(head, 20) as usize;
        let mut offset = u64::from(u32le(head, 24));
        // SFF1 subheaders are 32 bytes; some authoring tools leave the
        // advisory header-size field unset or incorrect.
        let header = 32usize;
        if count > MAX_RECORDS {
            return Err(format!("SFF1 directory limit exceeded ({count} records)"));
        }
        let mut last_palette = None;
        for i in 0..count {
            if offset < 512 {
                return Err("SFF1 invalid subfile offset".into());
            }
            let mut buffer = [0u8; 32];
            let b = &mut buffer[..header];
            read_exact_at(file, self.len, offset, b)?;
            let next = u64::from(u32le(&b, 0));
            let length = u32le(&b, 4) as usize;
            let start = offset + header as u64;
            let end = start
                .checked_add(length as u64)
                .filter(|&end| end <= self.len)
                .ok_or("SFF1 subfile exceeds file")?;
            if i + 1 < count && (next < end || next >= self.len || next <= offset) {
                return Err("SFF1 linked list invalid".into());
            }
            let linked = u16le(&b, 16) as usize;
            let own_palette = length > 0 && b[18] == 0;
            let palette = if own_palette {
                last_palette = Some(i);
                last_palette
            } else if length == 0 && linked < i {
                self.records.get(linked).and_then(|r| r.palette)
            } else {
                last_palette
            };
            self.records.push(Record {
                id: Id(u16le(&b, 12), u16le(&b, 14)),
                width: 0,
                height: 0,
                axis: (u16le(b, 8) as i16, u16le(b, 10) as i16),
                offset: start,
                length,
                linked,
                palette,
                format: 0,
                depth: 8,
                own_palette,
            });
            offset = next;
        }
        Ok(())
    }

    fn read_v2(&mut self, file: &mut File, head: &[u8]) -> Result<(), String> {
        let count = u32le(head, 40) as usize;
        let pcount = u32le(head, 48) as usize;
        if count > MAX_RECORDS || pcount > MAX_RECORDS {
            return Err("SFF2 directory limit exceeded".into());
        }
        let sprite_table = read_at(file, self.len, u64::from(u32le(head, 36)), count * 28)?;
        let palette_table = read_at(file, self.len, u64::from(u32le(head, 44)), pcount * 16)?;
        let ld = (u64::from(u32le(head, 52)), u64::from(u32le(head, 56)));
        let td = (u64::from(u32le(head, 60)), u64::from(u32le(head, 64)));
        for r in sprite_table.chunks_exact(28) {
            let (base, len) = if u16le(r, 26) & 1 == 0 { ld } else { td };
            let (offset, length) = block_read(base, len, u32le(r, 16), u32le(r, 20), self.len)?;
            self.records.push(Record {
                id: Id(u16le(r, 0), u16le(r, 2)),
                width: u16le(r, 4),
                height: u16le(r, 6),
                axis: (u16le(r, 8) as i16, u16le(r, 10) as i16),
                offset,
                length,
                linked: u16le(r, 12) as usize,
                palette: Some(u16le(r, 24) as usize),
                format: r[14],
                depth: r[15],
                own_palette: false,
            });
        }
        for r in palette_table.chunks_exact(16) {
            let (offset, length) = block_read(ld.0, ld.1, u32le(r, 8), u32le(r, 12), self.len)?;
            self.palettes.push(PalRecord {
                id: Id(u16le(r, 0), u16le(r, 2)),
                offset,
                length,
                colors: u16le(r, 4) as usize,
                link: u16le(r, 6) as usize,
            });
        }
        Ok(())
    }
}

impl SpriteFile {
    pub fn open(path: &Path) -> Result<Self, String> {
        let mut file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let metadata = file.metadata().map_err(|e| e.to_string())?;
        if !metadata.is_file() {
            return Err("Not a regular sprite file".into());
        }
        let directory = Arc::new(Directory::parse(&mut file, metadata.len())?);
        Ok(Self {
            file,
            directory,
            remap: None,
        })
    }
    pub fn count(&self) -> usize {
        self.directory.records.len()
    }
    pub fn find(&self, id: Id) -> Option<usize> {
        self.directory.lookup.get(&id).copied()
    }
    pub fn id(&self, index: usize) -> Option<Id> {
        self.directory.records.get(index).map(|r| r.id)
    }
    /// The selected record retains its own origin even when its pixels are linked.
    pub fn axis(&self, index: usize) -> Option<(i16, i16)> {
        self.directory.records.get(index).map(|r| r.axis)
    }
    fn source(&self, mut index: usize) -> Result<Record, String> {
        for _ in 0..self.directory.records.len().min(256) {
            let r = *self
                .directory
                .records
                .get(index)
                .ok_or("Invalid linked sprite index")?;
            if r.length != 0 {
                return Ok(r);
            }
            index = r.linked;
        }
        Err("Sprite link cycle or excessive chain".into())
    }

    fn palette_v1(&mut self, index: usize) -> Result<Palette, String> {
        let r = *self
            .directory
            .records
            .get(index)
            .ok_or("Missing PCX palette owner")?;
        let start = r
            .offset
            .checked_add(r.length.checked_sub(769).ok_or("PCX palette missing")? as u64)
            .ok_or("PCX palette offset overflow")?;
        let bytes = read_at(&mut self.file, self.directory.len, start, 769)?;
        if bytes[0] != 12 {
            return Err("PCX palette marker missing".into());
        }
        Ok(bytes[1..]
            .chunks_exact(3)
            .enumerate()
            .map(|(i, c)| [c[0], c[1], c[2], if i == 0 { 0 } else { 255 }])
            .collect())
    }

    fn canonical_palette(&self, mut index: usize) -> Result<usize, String> {
        for _ in 0..self.directory.palettes.len().min(256) {
            let p = self
                .directory
                .palettes
                .get(index)
                .ok_or("Invalid SFF2 palette index")?;
            if p.length != 0 {
                return Ok(index);
            }
            index = p.link;
        }
        Err("Palette link cycle or excessive chain".into())
    }

    fn named_palette(&self, slot: u16) -> Option<usize> {
        self.directory
            .palettes
            .iter()
            .position(|p| p.id == Id(1, slot))
    }

    /// Character colors are scoped to the main palette, not every indexed sprite.
    pub fn character_palette_base(&self) -> Option<usize> {
        if self.directory.major == 1 {
            // Many legacy SFF archives put 9000-series portraits first,
            // followed by a separate shared PCX palette for group 0 poses.
            // Prefer the base stance's palette owner, not record order.
            // A linked 0,0 already carries its resolved palette owner.
            self.find(Id(0, 0))
                .and_then(|i| self.directory.records.get(i)?.palette)
                .or_else(|| {
                    self.directory
                        .records
                        .iter()
                        .filter(|r| r.id.0 == 0)
                        .find_map(|r| r.palette)
                })
                // Preserve the previous fallback for partial archives without
                // group 0. Do not assign ACT colors to all independent sprites.
                .or_else(|| self.directory.records.first()?.palette)
        } else {
            self.canonical_palette(self.named_palette(1)?).ok()
        }
    }

    /// Match the same palette-owner rules as decode; independent effects,
    /// portraits and truecolor sprites must never receive a fighter's colors.
    pub fn uses_character_palette(&self, index: usize) -> bool {
        let Some(base) = self.character_palette_base() else {
            return false;
        };
        let Some(selected) = self.directory.records.get(index) else {
            return false;
        };
        let Ok(source) = self.source(index) else {
            return false;
        };
        if self.directory.major == 1 {
            selected.palette.or(source.palette) == Some(base)
        } else if matches!(
            (source.format, source.depth),
            (0 | 2 | 3 | 4, 5 | 8) | (10, 8)
        ) {
            selected
                .palette
                .filter(|&p| p != usize::from(u16::MAX))
                .or(source.palette.filter(|&p| p != usize::from(u16::MAX)))
                .and_then(|p| self.canonical_palette(p).ok())
                == Some(base)
        } else {
            false
        }
    }

    /// Absolute SFF2 palette destinations, independent of playable slots.
    /// Resolve links via the same bounded reader as sprite decoding. Do not
    /// consult the current character remap or modify the archive.
    pub fn effect_palettes(
        &mut self,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<BTreeMap<Id, Palette>, String> {
        let mut out = BTreeMap::new();
        // At most 1 MiB of RGBA tables per unique battle archive.
        for index in 0..self.directory.palettes.len().min(1024) {
            if cancelled() {
                return Err("Cancelled".into());
            }
            let id = self.directory.palettes[index].id;
            if !out.contains_key(&id)
                && let Ok(colors) = self.raw_palette_v2(index)
            {
                out.insert(id, colors);
            }
        }
        Ok(out)
    }

    /// Original table identity, not the ID of a decoded color variant.
    pub fn palette_source(&self, index: usize) -> Option<Id> {
        if self.directory.major == 1 {
            return self.uses_character_palette(index).then_some(Id(1, 1));
        }
        let selected = self.directory.records.get(index)?;
        let source = self.source(index).ok()?;
        let slot = selected
            .palette
            .filter(|&p| p != usize::from(u16::MAX))
            .or(source.palette)?;
        Some(self.directory.palettes.get(slot)?.id)
    }

    pub fn embedded_character_palette(&mut self, slot: u16) -> Result<Option<Palette>, String> {
        let Some(index) = self.named_palette(slot) else {
            return Ok(None);
        };
        self.raw_palette_v2(index).map(Some)
    }

    pub fn set_character_palette(&mut self, colors: Palette) -> bool {
        if colors.len() != 256 {
            return false;
        }
        let Some(base) = self.character_palette_base() else {
            return false;
        };
        self.remap = Some((base, colors));
        true
    }

    fn raw_palette_v2(&mut self, index: usize) -> Result<Palette, String> {
        let index = self.canonical_palette(index)?;
        let p = self.directory.palettes[index];
        if p.colors == 0 || p.colors > 256 || p.length != p.colors * 4 {
            return Err("Unsupported palette length".into());
        }
        let bytes = read_at(&mut self.file, self.directory.len, p.offset, p.length)?;
        let mut palette = vec![[0; 4]; 256];
        for (i, c) in bytes.chunks_exact(4).enumerate() {
            palette[i] = [
                c[0],
                c[1],
                c[2],
                if i == 0 {
                    0
                } else if self.directory.minor == 0 {
                    255
                } else {
                    c[3]
                },
            ];
        }
        Ok(palette)
    }

    fn palette_v2(&mut self, index: usize) -> Result<Palette, String> {
        let owner = self.canonical_palette(index)?;
        if let Some((base, colors)) = &self.remap
            && owner == *base
        {
            return Ok(colors.clone());
        }
        self.raw_palette_v2(owner)
    }

    pub fn decode(&mut self, index: usize) -> Result<Image, String> {
        let selected = *self
            .directory
            .records
            .get(index)
            .ok_or("Invalid sprite index")?;
        let source = self.source(index)?;
        let bytes = read_at(
            &mut self.file,
            self.directory.len,
            source.offset,
            source.length,
        )?;
        if self.directory.major == 1 {
            let palette_owner = selected
                .palette
                .or(source.palette)
                .ok_or("No shared PCX palette")?;
            // Shared records may include redundant palette bytes; decoding
            // stops at the expected padded pixel count in that case.
            let image = pcx(&bytes, source.own_palette)?;
            let palette = if let Some((base, colors)) = &self.remap
                && palette_owner == *base
            {
                colors.clone()
            } else {
                self.palette_v1(palette_owner)?
            };
            return Ok(Image {
                width: image.width,
                height: image.height,
                data: ImageData::Indexed(image.pixels, palette),
            });
        }
        let width = u32::from(source.width);
        let height = u32::from(source.height);
        let count = dimensions(width as usize, height as usize)?;
        let palette_index = selected
            .palette
            .filter(|&p| p != usize::from(u16::MAX))
            .or(source.palette.filter(|&p| p != usize::from(u16::MAX)));
        let data = match (source.format, source.depth) {
            (0 | 2 | 3 | 4, 5 | 8) => {
                let palette = self.palette_v2(palette_index.ok_or("No palette index")?)?;
                ImageData::Indexed(indexed(source.format, &bytes, count)?, palette)
            }
            (10, 8) => {
                let png = png_payload(&bytes, width, height, 3)?;
                let palette = self.palette_v2(palette_index.ok_or("No palette index")?)?;
                ImageData::IndexedPng(png, palette)
            }
            (11, 24) | (12, 32) => ImageData::TruecolorPng(png_payload(
                &bytes,
                width,
                height,
                if source.depth == 24 { 2 } else { 6 },
            )?),
            (0, 24 | 32) => {
                let channels = usize::from(source.depth / 8);
                if bytes.len() != count * channels {
                    return Err("Truecolor raw size mismatch".into());
                }
                let mut rgba = Vec::with_capacity(count * 4);
                for p in bytes.chunks_exact(channels) {
                    rgba.extend_from_slice(&[
                        p[0],
                        p[1],
                        p[2],
                        if channels == 4 { p[3] } else { 255 },
                    ]);
                }
                ImageData::Rgba(rgba)
            }
            (format, depth) => {
                return Err(format!(
                    "Unsupported SFF2 sprite format {format}, depth {depth}"
                ));
            }
        };
        Ok(Image {
            width,
            height,
            data,
        })
    }
}

fn png_payload(bytes: &[u8], width: u32, height: u32, color: u8) -> Result<Vec<u8>, String> {
    let png = bytes.get(4..).ok_or("Missing PNG prefix")?;
    if png.len() < 33 || &png[..8] != b"\x89PNG\r\n\x1a\n" || &png[8..16] != b"\0\0\0\rIHDR" {
        return Err("Invalid embedded PNG header".into());
    }
    let be = |b: &[u8]| u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
    if be(&png[16..20]) != width || be(&png[20..24]) != height || png[24..29] != [8, color, 0, 0, 0]
    {
        return Err("Unsupported embedded PNG dimensions or format".into());
    }
    // Limit chunk types and validate extents before calling SDL. Only trusted
    // local images are in scope; this is not a hostile input security sandbox.
    let mut pos = 8usize;
    let mut data = false;
    while pos < png.len() {
        let header = png
            .get(pos..pos.checked_add(8).ok_or("PNG header overflow")?)
            .ok_or("Truncated PNG chunk")?;
        let len = be(&header[..4]) as usize;
        let kind = &header[4..8];
        let end = pos
            .checked_add(12)
            .and_then(|n| n.checked_add(len))
            .filter(|&n| n <= png.len())
            .ok_or("PNG chunk outside payload")?;
        match kind {
            b"IHDR" if pos == 8 && len == 13 => {}
            b"PLTE" if !data && len > 0 && len <= 768 && len % 3 == 0 => {}
            b"IDAT" => data = true,
            b"tRNS" if !data && len <= 256 => {}
            b"sBIT" if len <= 4 => {}
            b"pHYs" if len == 9 => {}
            b"IEND" if data && len == 0 && end == png.len() => return Ok(png.to_vec()),
            _ => return Err("Unsupported embedded PNG chunk".into()),
        }
        pos = end;
    }
    Err("Embedded PNG lacks IEND".into())
}
