//! Independent battle-audio configuration, seekable SND directory, packet
//! decoder, streaming resampler, and bounded sound mixer. No SDL dependency.
use crate::catalog::{Def, resolve, unquote};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{Cursor, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::Arc,
};
use symphonia::core::{
    audio::SampleBuffer,
    codecs::{CODEC_TYPE_NULL, Decoder, DecoderOptions},
    errors::Error as DecodeError,
    formats::{FormatOptions, FormatReader, SeekMode, SeekTo},
    io::{MediaSource, MediaSourceStream},
    meta::{Limit, MetadataOptions},
    probe::Hint,
    units::{Time, TimeBase},
};

pub const RATE: u32 = 48_000;
pub const SOUND_CACHE_BYTES: usize = 24 * 1024 * 1024;
pub const CHANNELS_PER_OWNER: u8 = 32;
pub const AUTO_CHANNELS_PER_OWNER: u8 = 16;
// Helper entities share the same bounded match-wide voice budget.
pub const MAX_VOICES: usize = 128;
const MAX_SOUNDS: usize = 65_536;
const MAX_CLIP_PAYLOAD: usize = 16 * 1024 * 1024;
const MAX_CLIP_FRAMES: usize = RATE as usize * 30;
const MAX_CACHE_ENTRIES: usize = 256;
const MAX_PACKET_FRAMES: usize = 65_536;
const MAX_MUSIC_FILE: u64 = 1024 * 1024 * 1024;
pub type SoundId = (u32, u32);
pub type Stereo = [f32; 2];
pub type Clip = Arc<[[i16; 2]]>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioSettings {
    pub music: u8,
    pub effects: u8,
}
impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            music: 65,
            effects: 80,
        }
    }
}
impl AudioSettings {
    pub fn adjust(&mut self, music: bool, delta: i16) {
        let target = if music {
            &mut self.music
        } else {
            &mut self.effects
        };
        *target = (i16::from(*target) + delta).clamp(0, 100) as u8;
    }
}

#[derive(Clone, Debug)]
pub struct MusicSpec {
    pub path: PathBuf,
    pub gain: f32,
    pub looping: bool,
    pub loop_start: u64,
    pub loop_end: Option<u64>, // exclusive, native source sample frames
}
fn find_file(
    root: &Path,
    manifest: &Path,
    reference: &str,
    music: bool,
) -> Result<PathBuf, String> {
    let base = manifest.parent().ok_or("Manifest parent missing")?;
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let reference = reference.replace('\\', "/");
    if reference.is_empty() || reference.starts_with('/') || reference.contains(':') {
        return Err("Invalid relative audio path".into());
    }
    let relative = |folder: &Path| -> Result<PathBuf, String> {
        let mut current = folder.canonicalize().map_err(|e| e.to_string())?;
        if !current.starts_with(&root) {
            return Err("Audio base outside content root".into());
        }
        for part in reference.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    if current == root || !current.pop() {
                        return Err("Audio traversal outside root".into());
                    }
                }
                _ => current = resolve(&root, &current, part)?,
            }
        }
        if current.is_file() {
            Ok(current)
        } else {
            Err("Not an audio file".into())
        }
    };
    for folder in [base, &root] {
        if let Ok(p) = relative(folder) {
            return Ok(p);
        }
    }
    if music
        && let Ok(folder) = resolve(&root, &root, "sound")
        && let Ok(p) = relative(&folder)
    {
        return Ok(p);
    }
    Err(format!("Missing or unsafe audio path: {reference}"))
}
impl MusicSpec {
    pub fn from_stage(root: &Path, manifest: &Path, def: &Def) -> Result<Option<Self>, String> {
        let val = |key| def.get("music", key);
        let Some(path) = val("bgmusic")
            .or_else(|| val("bgm"))
            .map(unquote)
            .filter(|p| !p.trim().is_empty())
        else {
            return Ok(None);
        };
        let path = find_file(root, manifest, path, true)?;
        let number = |key| val(key).and_then(|s| s.trim().parse::<i64>().ok());
        let gain = if let Some(v) = number("bgmvolume") {
            v.clamp(0, 100) as f32 / 100.
        } else {
            number("bgvolume").unwrap_or(255).clamp(0, 255) as f32 / 255.
        };
        let loop_start = number("bgmloopstart").unwrap_or(0).max(0) as u64;
        let loop_end = number("bgmloopend").filter(|n| *n > 0).map(|n| n as u64);
        if let Some(end) = loop_end
            && end <= loop_start
        {
            return Err("BGM loop end must exceed loop start".into());
        }
        Ok(Some(Self {
            path,
            gain,
            looping: number("bgmloop").unwrap_or(1) != 0,
            loop_start,
            loop_end,
        }))
    }
}

#[derive(Clone, Debug, Default)]
pub struct AudioPlan {
    pub music: Option<MusicSpec>,
    pub banks: [Option<PathBuf>; 2],
    pub common_bank: Option<PathBuf>,
    pub warnings: Vec<String>,
}
impl AudioPlan {
    pub fn load(root: &Path, fighters: &[PathBuf; 2], stage: &Path, def: &Def) -> Self {
        let mut out = Self::default();
        match MusicSpec::from_stage(root, stage, def) {
            Ok(m) => out.music = m,
            Err(e) => out.warnings.push(e),
        }
        for (i, p) in fighters.iter().enumerate() {
            if i == 1 && fighters[0] == fighters[1] {
                out.banks[1] = out.banks[0].clone();
                continue;
            }
            match Def::load(p).and_then(|d| {
                d.get("files", "sound")
                    .map(unquote)
                    .filter(|r| !r.is_empty())
                    .map(|r| find_file(root, p, r, false))
                    .transpose()
            }) {
                Ok(b) => out.banks[i] = b,
                Err(e) => out.warnings.push(format!("P{} SND: {e}", i + 1)),
            }
        }
        out
    }

    pub fn load_common(&mut self, root: &Path, fight: &Path) {
        match Def::load(fight).and_then(|def| {
            def.get("files", "common.snd")
                .map(unquote)
                .filter(|s| !s.is_empty())
                .map(|s| find_file(root, fight, s, false))
                .transpose()
        }) {
            Ok(path) => self.common_bank = path,
            Err(e) => self.warnings.push(format!("Common SND: {e}")),
        }
    }
}

/// SND records are indexed by seeking through headers only. Even multi-GB
/// archives never require retaining all payloads in RAM.
pub struct SoundArchive {
    file: File,
    records: BTreeMap<SoundId, (u64, usize)>,
}
fn le32(b: &[u8], n: usize) -> u32 {
    u32::from_le_bytes(b[n..n + 4].try_into().unwrap())
}
impl SoundArchive {
    pub fn open(path: &Path, mut cancel: impl FnMut() -> bool) -> Result<Self, String> {
        let mut file = File::open(path).map_err(|e| e.to_string())?;
        let meta = file.metadata().map_err(|e| e.to_string())?;
        if !meta.is_file() {
            return Err("Not a regular SND file".into());
        }
        let len = meta.len();
        let mut h = [0u8; 24];
        file.read_exact(&mut h).map_err(|e| e.to_string())?;
        // Some older authoring tools write the version bytes in the opposite
        // order (e.g. 01 00 01 00); their record layout is identical.
        if &h[..12] != b"ElecbyteSnd\0" || (h[15] != 1 && h[12..16] != [1, 0, 1, 0]) {
            return Err("Invalid or unsupported SND header".into());
        }
        let count = le32(&h, 16) as usize;
        if count > MAX_SOUNDS {
            return Err("SND record count exceeds limit".into());
        }
        let mut pos = le32(&h, 20) as u64;
        let mut records = BTreeMap::new();
        for i in 0..count {
            if cancel() {
                return Err("Cancelled".into());
            }
            if pos < 24 || pos + 16 > len {
                return Err("SND record outside file".into());
            }
            file.seek(SeekFrom::Start(pos)).map_err(|e| e.to_string())?;
            let mut sh = [0u8; 16];
            file.read_exact(&mut sh).map_err(|e| e.to_string())?;
            let next = le32(&sh, 0) as u64;
            let size = le32(&sh, 4) as usize;
            let start = pos + 16;
            let end = start + size as u64;
            if end > len || (i + 1 < count && (next < end || next + 16 > len)) {
                return Err("Truncated, overlapping or cyclic SND record".into());
            }
            records.insert((le32(&sh, 8), le32(&sh, 12)), (start, size));
            pos = next;
        }
        Ok(Self { file, records })
    }
    pub fn count(&self) -> usize {
        self.records.len()
    }
    pub fn ids(&self) -> impl Iterator<Item = SoundId> + '_ {
        self.records.keys().copied()
    }
    pub fn payload(&mut self, id: SoundId) -> Result<Vec<u8>, String> {
        let &(offset, size) = self.records.get(&id).ok_or("Sound ID not found")?;
        if size == 0 || size > MAX_CLIP_PAYLOAD {
            return Err("Sound payload exceeds clip budget".into());
        }
        let mut bytes = vec![0; size];
        self.file
            .seek(SeekFrom::Start(offset))
            .map_err(|e| e.to_string())?;
        self.file
            .read_exact(&mut bytes)
            .map_err(|e| e.to_string())?;
        Ok(bytes)
    }
}

/// Demux + decode a single packet at a time, preserving the source sample
/// rate. The packet buffer is reused; the audio thread never reads a whole BGM.
struct Track {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    id: u32,
    rate: u32,
    time_base: Option<TimeBase>,
    chunk: Vec<Stereo>,
    cursor: usize,
}
impl Track {
    fn open(source: Box<dyn MediaSource>, extension: Option<&str>) -> Result<Self, String> {
        let stream = MediaSourceStream::new(source, Default::default());
        let mut hint = Hint::new();
        if let Some(ext) = extension {
            hint.with_extension(ext);
        }
        let opts = FormatOptions {
            enable_gapless: true,
            ..Default::default()
        };
        let metadata = MetadataOptions {
            limit_metadata_bytes: Limit::Maximum(256 * 1024),
            limit_visual_bytes: Limit::Maximum(256 * 1024),
        };
        let probed = symphonia::default::get_probe()
            .format(&hint, stream, &opts, &metadata)
            .map_err(|e| e.to_string())?;
        let format = probed.format;
        let track = format
            .tracks()
            .iter()
            .find(|t| {
                t.codec_params.codec != CODEC_TYPE_NULL && t.codec_params.sample_rate.is_some()
            })
            .ok_or("No decodable audio track")?;
        let rate = track
            .codec_params
            .sample_rate
            .ok_or("Missing audio sample rate")?;
        if !(8000..=192000).contains(&rate) {
            return Err("Unsupported audio sample rate".into());
        }
        if track
            .codec_params
            .channels
            .is_some_and(|c| !(1..=2).contains(&c.count()))
        {
            return Err("Only mono and stereo audio supported".into());
        }
        let decoder = symphonia::default::get_codecs()
            .make(&track.codec_params, &DecoderOptions::default())
            .map_err(|e| e.to_string())?;
        let (id, time_base) = (track.id, track.codec_params.time_base);
        Ok(Self {
            format,
            decoder,
            id,
            rate,
            time_base,
            chunk: Vec::new(),
            cursor: 0,
        })
    }
    fn file(path: &Path) -> Result<Self, String> {
        let f = File::open(path).map_err(|e| e.to_string())?;
        let m = f.metadata().map_err(|e| e.to_string())?;
        if !m.is_file() || m.len() > MAX_MUSIC_FILE {
            return Err("BGM file exceeds supported size or is not regular".into());
        }
        let ext = path.extension().and_then(|s| s.to_str());
        Self::open(Box::new(f), ext)
    }
    fn next(&mut self) -> Result<Option<Stereo>, String> {
        if self.cursor < self.chunk.len() {
            let f = self.chunk[self.cursor];
            self.cursor += 1;
            return Ok(Some(f));
        }
        // A damaged file must not spin endlessly over corrupt packets.
        for _ in 0..128 {
            let packet = match self.format.next_packet() {
                Ok(p) => p,
                Err(DecodeError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                    return Ok(None);
                }
                Err(e) => return Err(e.to_string()),
            };
            if packet.track_id() != self.id {
                continue;
            }
            if packet.data.len() > MAX_CLIP_PAYLOAD {
                return Err("Audio packet exceeds budget".into());
            }
            let buf = match self.decoder.decode(&packet) {
                Ok(b) => b,
                Err(DecodeError::DecodeError(_)) => continue,
                Err(e) => return Err(e.to_string()),
            };
            let spec = *buf.spec();
            let channels = spec.channels.count();
            if spec.rate != self.rate
                || !(1..=2).contains(&channels)
                || buf.capacity() > MAX_PACKET_FRAMES
            {
                return Err("Unsupported changing audio format or oversized packet".into());
            }
            let mut samples = SampleBuffer::<f32>::new(buf.capacity() as u64, spec);
            samples.copy_interleaved_ref(buf);
            self.chunk.clear();
            self.chunk
                .extend(samples.samples().chunks_exact(channels).map(|c| {
                    let clean = |s: f32| if s.is_finite() { s.clamp(-1., 1.) } else { 0. };
                    [clean(c[0]), clean(c[channels - 1])]
                }));
            if !self.chunk.is_empty() {
                self.cursor = 1;
                return Ok(Some(self.chunk[0]));
            }
        }
        Err("No audio samples in 128 packets".into())
    }
    fn seek_frame(&mut self, frame: u64) -> Result<(), String> {
        let time = Time::new(
            frame / u64::from(self.rate),
            (frame % u64::from(self.rate)) as f64 / self.rate as f64,
        );
        let seek = self
            .format
            .seek(
                SeekMode::Accurate,
                SeekTo::Time {
                    time,
                    track_id: Some(self.id),
                },
            )
            .map_err(|e| e.to_string())?;
        if seek.actual_ts > seek.required_ts {
            return Err("Audio seek landed after loop point".into());
        }
        let diff = seek.required_ts - seek.actual_ts;
        let skip = if let Some(base) = self.time_base {
            let t = base.calc_time(diff);
            t.seconds
                .saturating_mul(self.rate as u64)
                .saturating_add((t.frac * self.rate as f64).round() as u64)
        } else {
            diff
        };
        if skip > self.rate as u64 * 5 {
            return Err("Audio seek requires too much preroll".into());
        }
        self.decoder.reset();
        self.chunk.clear();
        self.cursor = 0;
        for _ in 0..skip {
            if self.next()?.is_none() {
                return Err("Loop point outside audio".into());
            }
        }
        Ok(())
    }
}

/// Rational-phase linear interpolation. The current and next samples survive
/// decoder packet boundaries; output duration does not drift at 44.1 kHz.
#[derive(Default)]
struct Resampler {
    a: Option<Stereo>,
    b: Option<Stereo>,
    phase: u32,
    ready: bool,
}
impl Resampler {
    fn next(
        &mut self,
        rate: u32,
        mut pull: impl FnMut() -> Result<Option<Stereo>, String>,
    ) -> Result<Option<Stereo>, String> {
        if !self.ready {
            self.a = pull()?;
            self.b = if self.a.is_some() { pull()? } else { None };
            self.ready = true;
        }
        let Some(a) = self.a else {
            return Ok(None);
        };
        let b = self.b.unwrap_or(a);
        let t = self.phase as f32 / RATE as f32;
        let out = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
        self.phase += rate;
        while self.phase >= RATE {
            self.phase -= RATE;
            self.a = self.b.take();
            if self.a.is_none() {
                break;
            }
            self.b = pull()?;
        }
        Ok(Some(out))
    }
}
struct MusicSource {
    spec: MusicSpec,
    track: Track,
    pos: u64,
    loops: u64,
    done: bool,
}
impl MusicSource {
    fn next(&mut self) -> Result<Option<Stereo>, String> {
        if self.done {
            return Ok(None);
        }
        let at_end = self.spec.looping && self.spec.loop_end.is_some_and(|end| self.pos >= end);
        if !at_end && let Some(f) = self.track.next()? {
            self.pos += 1;
            return Ok(Some(f));
        }
        if !self.spec.looping {
            self.done = true;
            return Ok(None);
        }
        if self.pos <= self.spec.loop_start {
            return Err("Empty audio or loop point outside track".into());
        }
        if self.spec.loop_start == 0 {
            let reopened = Track::file(&self.spec.path)?;
            if reopened.rate != self.track.rate {
                return Err("Audio rate changed while looping".into());
            }
            self.track = reopened;
        } else {
            self.track.seek_frame(self.spec.loop_start)?;
        }
        self.loops += 1;
        self.pos = self.spec.loop_start;
        let f = self.track.next()?.ok_or("Empty music loop")?;
        self.pos += 1;
        Ok(Some(f))
    }
}
pub struct MusicStream {
    source: MusicSource,
    resample: Resampler,
    pub output_frames: u64,
}
impl MusicStream {
    pub fn open(spec: MusicSpec) -> Result<Self, String> {
        let track = Track::file(&spec.path)?;
        Ok(Self {
            source: MusicSource {
                spec,
                track,
                pos: 0,
                loops: 0,
                done: false,
            },
            resample: Resampler::default(),
            output_frames: 0,
        })
    }
    pub fn loops(&self) -> u64 {
        self.source.loops
    }
    pub fn rate(&self) -> u32 {
        self.source.track.rate
    }
    pub fn next_frame(&mut self) -> Result<Option<Stereo>, String> {
        let f = self
            .resample
            .next(self.source.track.rate, || self.source.next())?;
        if f.is_some() {
            self.output_frames += 1;
        }
        Ok(f)
    }
    pub fn mix(&mut self, out: &mut [Stereo], volume: u8) -> Result<bool, String> {
        let gain = self.source.spec.gain * (f32::from(volume.min(100)) / 100.);
        for f in out {
            let Some(s) = self.next_frame()? else {
                return Ok(false);
            };
            f[0] += s[0] * gain;
            f[1] += s[1] * gain;
        }
        Ok(true)
    }
}

/// Bounded individual SND cue conversion; callers keep an Arc to the decoded
/// stereo i16 frames, never to the whole SND archive.
pub fn decode_clip(bytes: Vec<u8>, mut cancel: impl FnMut() -> bool) -> Result<Clip, String> {
    if bytes.len() > MAX_CLIP_PAYLOAD {
        return Err("Sound payload exceeds budget".into());
    }
    let mut track = Track::open(Box::new(Cursor::new(bytes)), Some("wav"))?;
    let mut resample = Resampler::default();
    let mut frames = Vec::new();
    while let Some(f) = resample.next(track.rate, || track.next())? {
        if frames.len() >= MAX_CLIP_FRAMES {
            return Err("Sound clip exceeds 30 second budget".into());
        }
        if frames.len() % 4096 == 0 && cancel() {
            return Err("Cancelled".into());
        }
        frames.push([to_i16(f[0]), to_i16(f[1])]);
    }
    if frames.is_empty() {
        return Err("Empty sound clip".into());
    }
    Ok(frames.into())
}
pub fn to_i16(v: f32) -> i16 {
    (if v.is_finite() { v.clamp(-1., 1.) } else { 0. } * 32767.).round() as i16
}
struct CachedClip {
    clip: Clip,
    used: u64,
}
/// Shared per-battle cache; active channels pin their clips, so cache
/// eviction cannot allow untracked live sample allocations to grow.
pub struct SoundCache {
    archives: Vec<SoundArchive>,
    banks: [Option<usize>; 3],
    clips: BTreeMap<(usize, SoundId), CachedClip>,
    bytes: usize,
    clock: u64,
}
impl SoundCache {
    pub fn open(paths: &[Option<PathBuf>; 2], cancel: impl FnMut() -> bool) -> (Self, Vec<String>) {
        Self::open_with_common(paths, None, cancel)
    }
    pub fn open_with_common(
        paths: &[Option<PathBuf>; 2],
        common: Option<&Path>,
        mut cancel: impl FnMut() -> bool,
    ) -> (Self, Vec<String>) {
        let mut s = Self {
            archives: Vec::new(),
            banks: [None; 3],
            clips: BTreeMap::new(),
            bytes: 0,
            clock: 0,
        };
        let mut warnings = Vec::new();
        let paths = [paths[0].as_deref(), paths[1].as_deref(), common];
        for (owner, p) in paths.iter().enumerate() {
            if cancel() {
                break;
            }
            let Some(path) = p else {
                continue;
            };
            if let Some(prior) = paths[..owner].iter().position(|p| p == &Some(*path)) {
                s.banks[owner] = s.banks[prior];
                continue;
            }
            match SoundArchive::open(path, &mut cancel) {
                Ok(bank) => {
                    s.banks[owner] = Some(s.archives.len());
                    s.archives.push(bank);
                }
                Err(e) => warnings.push(if owner == 2 {
                    format!("Common SND: {e}")
                } else {
                    format!("P{} SND: {e}", owner + 1)
                }),
            }
        }
        (s, warnings)
    }
    pub fn bank_count(&self) -> usize {
        self.archives.len()
    }
    pub fn ids(&self, owner: usize) -> Vec<SoundId> {
        self.banks
            .get(owner)
            .copied()
            .flatten()
            .map_or_else(Vec::new, |i| self.archives[i].ids().collect())
    }
    pub fn bytes(&self) -> usize {
        self.bytes
    }
    pub fn entries(&self) -> usize {
        self.clips.len()
    }
    pub fn get(
        &mut self,
        owner: usize,
        id: SoundId,
        cancel: impl FnMut() -> bool,
    ) -> Result<Clip, String> {
        self.get_source(owner, false, id, cancel)
    }
    pub fn get_source(
        &mut self,
        owner: usize,
        common: bool,
        id: SoundId,
        cancel: impl FnMut() -> bool,
    ) -> Result<Clip, String> {
        if owner >= 2 {
            return Err("Invalid sound owner".into());
        }
        let bank = self
            .banks
            .get(if common { 2 } else { owner })
            .copied()
            .flatten()
            .ok_or("No character sound bank")?;
        let key = (bank, id);
        self.clock = self.clock.wrapping_add(1);
        if let Some(c) = self.clips.get_mut(&key) {
            c.used = self.clock;
            return Ok(Arc::clone(&c.clip));
        }
        let clip = decode_clip(self.archives[bank].payload(id)?, cancel)?;
        let bytes = clip.len() * 4;
        while self.bytes + bytes > SOUND_CACHE_BYTES || self.clips.len() >= MAX_CACHE_ENTRIES {
            let victim = self
                .clips
                .iter()
                .filter(|(_, c)| Arc::strong_count(&c.clip) == 1)
                .min_by_key(|(_, c)| c.used)
                .map(|(k, _)| *k)
                .ok_or("Sound cache full with active clips")?;
            self.bytes -= self.clips.remove(&victim).unwrap().clip.len() * 4;
        }
        self.bytes += bytes;
        self.clips.insert(
            key,
            CachedClip {
                clip: Arc::clone(&clip),
                used: self.clock,
            },
        );
        Ok(clip)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoundRef {
    pub common: bool,
    pub id: SoundId,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SoundEvent {
    Play(PlaySound),
    StopAll,
    Stop { owner: usize, channel: Option<u8> },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlaySound {
    pub owner: usize,   // root P1/P2: selects the shared SND bank
    pub emitter: usize, // root or stable Helper entity: channel identity
    pub id: SoundId,
    pub channel: Option<u8>, // None = automatic channel
    pub volume: u8,          // 0..100
    pub pan: i8,             // -100 left, +100 right
    pub looped: bool,
    pub common: bool,
    pub low_priority: bool,
    pub frequency: f32,
}
impl PlaySound {
    pub fn cue(owner: usize, sound: SoundRef) -> Self {
        Self {
            owner,
            emitter: owner,
            id: sound.id,
            common: sound.common,
            channel: None,
            volume: 100,
            pan: 0,
            looped: false,
            low_priority: false,
            frequency: 1.,
        }
    }
}
struct Voice {
    emitter: usize,
    channel: u8,
    automatic: bool,
    clip: Clip,
    frame: f64,
    frequency: f64,
    gain: Stereo,
    looped: bool,
    serial: u64,
}
#[derive(Default)]
pub struct SoundMixer {
    voices: Vec<Voice>,
    serial: u64,
}
impl SoundMixer {
    pub fn count(&self) -> usize {
        self.voices.len()
    }
    pub fn stop(&mut self, owner: usize, channel: Option<u8>) {
        self.voices.retain(|v| {
            v.emitter != owner || channel.is_some_and(|c| v.automatic || c != v.channel)
        });
    }
    pub fn has_channel(&self, owner: usize, channel: u8) -> bool {
        self.voices
            .iter()
            .any(|v| v.emitter == owner && !v.automatic && v.channel == channel)
    }
    pub fn clear(&mut self) {
        self.voices.clear();
    }
    pub fn play(&mut self, request: PlaySound, clip: Clip) -> Result<u8, String> {
        if request.owner >= 2 || clip.is_empty() {
            return Err("Invalid voice owner or empty sound".into());
        }
        let channel = if let Some(c) = request.channel {
            if c >= CHANNELS_PER_OWNER {
                return Err("Invalid sound channel".into());
            }
            c
        } else {
            (0..AUTO_CHANNELS_PER_OWNER)
                .find(|&c| {
                    !self
                        .voices
                        .iter()
                        .any(|v| v.emitter == request.emitter && v.automatic && v.channel == c)
                })
                .or_else(|| {
                    self.voices
                        .iter()
                        .filter(|v| v.emitter == request.emitter && v.automatic)
                        .min_by_key(|v| v.serial)
                        .map(|v| v.channel)
                })
                .ok_or("No sound channel")?
        };
        if request.low_priority
            && request.channel.is_some()
            && self.has_channel(request.emitter, channel)
        {
            return Ok(channel);
        }
        let automatic = request.channel.is_none();
        self.voices.retain(|v| {
            v.emitter != request.emitter || v.automatic != automatic || v.channel != channel
        });
        if self.voices.len() >= MAX_VOICES {
            // Do not allow a Helper storm to evict a root fighter's sounds.
            let victim = self
                .voices
                .iter()
                .enumerate()
                .filter(|(_, v)| v.emitter >= 2)
                .min_by_key(|(_, v)| v.serial)
                .map(|(i, _)| i)
                .ok_or("Match sound voice limit")?;
            self.voices.swap_remove(victim);
        }
        self.serial = self.serial.wrapping_add(1);
        let vol = f32::from(request.volume.min(100)) / 100.;
        let pan = f32::from(request.pan.clamp(-100, 100)) / 100.;
        self.voices.push(Voice {
            emitter: request.emitter,
            channel,
            automatic,
            clip,
            frame: 0.,
            frequency: if request.frequency.is_finite() && request.frequency > 0. {
                f64::from(request.frequency.clamp(0.01, 8.))
            } else {
                1.
            },
            gain: [vol * (1. - pan.max(0.)), vol * (1. + pan.min(0.))],
            looped: request.looped,
            serial: self.serial,
        });
        Ok(channel)
    }
    pub fn mix(&mut self, out: &mut [Stereo], effects: u8) {
        let vol = f32::from(effects.min(100)) / 100.;
        for voice in &mut self.voices {
            for f in &mut *out {
                if voice.frame >= voice.clip.len() as f64 {
                    if voice.looped {
                        voice.frame %= voice.clip.len() as f64;
                    } else {
                        break;
                    }
                }
                let s = voice.clip[voice.frame as usize];
                f[0] += f32::from(s[0]) / 32768. * voice.gain[0] * vol;
                f[1] += f32::from(s[1]) / 32768. * voice.gain[1] * vol;
                voice.frame += voice.frequency;
            }
        }
        self.voices
            .retain(|v| v.looped || v.frame < v.clip.len() as f64);
    }
}
