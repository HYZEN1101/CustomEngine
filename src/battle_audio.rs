//! One independent audio worker per visual battle. SDL owns device conversion;
//! the worker queues bounded blocks of our 48k stereo mixer (no render stalls).
use custom_engine::{
    audio::{
        AudioPlan, AudioSettings, CHANNELS_PER_OWNER, Clip, MusicStream, PlaySound, RATE,
        SoundCache, SoundId, SoundMixer, to_i16,
    },
    diagnostics::Logger,
};
use sdl3::sys::audio::{
    SDL_AUDIO_S16LE, SDL_AudioDeviceID, SDL_AudioSpec, SDL_AudioStream, SDL_ClearAudioStream,
    SDL_DestroyAudioStream, SDL_GetAudioStreamQueued, SDL_OpenAudioDeviceStream,
    SDL_PauseAudioStreamDevice, SDL_PutAudioStreamData, SDL_ResumeAudioStreamDevice,
};
use std::{
    ptr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const BLOCK: usize = 480; // 10 ms
const QUEUE_BYTES: usize = BLOCK * 4 * 6; // at most 60 ms in SDL's input queue
const COMMANDS: usize = 64;

#[derive(Clone, Copy, Debug)]
pub enum Command {
    Pause(bool),
    Reset,
    #[allow(dead_code)] // audio subsystem tests; settings are selected in the menu
    Settings(AudioSettings),
    #[allow(dead_code)] // test-only diagnostic audition
    Audition(usize),
    // CNS controllers issue typed requests without blocking the render thread.
    Play(PlaySound),
    StopAll,
    Stop {
        owner: usize,
        channel: Option<u8>,
    },
}
enum Event {
    Status(String),
    Log(String),
}

struct Device(*mut SDL_AudioStream);
impl Device {
    fn open() -> Result<Self, String> {
        let spec = SDL_AudioSpec {
            format: SDL_AUDIO_S16LE,
            channels: 2,
            freq: RATE as i32,
        };
        // SAFETY: source spec is valid; SDL copies it, and no callback is
        // registered. Device/stream ownership stays entirely on this worker.
        let stream = unsafe {
            SDL_OpenAudioDeviceStream(
                SDL_AudioDeviceID::DEFAULT_PLAYBACK,
                &spec,
                None,
                ptr::null_mut(),
            )
        };
        if stream.is_null() {
            Err(sdl3::get_error().to_string())
        } else {
            Ok(Self(stream))
        }
    }
    fn queued(&self) -> Result<usize, String> {
        let n = unsafe { SDL_GetAudioStreamQueued(self.0) };
        if n < 0 {
            Err(sdl3::get_error().to_string())
        } else {
            Ok(n as usize)
        }
    }
    fn pause(&self) -> Result<(), String> {
        if unsafe { SDL_PauseAudioStreamDevice(self.0) } {
            Ok(())
        } else {
            Err(sdl3::get_error().to_string())
        }
    }
    fn resume(&self) -> Result<(), String> {
        if unsafe { SDL_ResumeAudioStreamDevice(self.0) } {
            Ok(())
        } else {
            Err(sdl3::get_error().to_string())
        }
    }
    fn clear(&self) -> Result<(), String> {
        if unsafe { SDL_ClearAudioStream(self.0) } {
            Ok(())
        } else {
            Err(sdl3::get_error().to_string())
        }
    }
    fn put(&self, bytes: &[u8]) -> Result<(), String> {
        // SAFETY: SDL copies the supplied block before returning.
        if unsafe { SDL_PutAudioStreamData(self.0, bytes.as_ptr().cast(), bytes.len() as i32) } {
            Ok(())
        } else {
            Err(sdl3::get_error().to_string())
        }
    }
}
impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: uniquely owned, non-null stream and its device; no callback.
        unsafe {
            SDL_DestroyAudioStream(self.0);
        }
    }
}
fn status(events: &SyncSender<Event>, s: impl Into<String>) {
    let _ = events.try_send(Event::Status(s.into()));
}
fn log(events: &SyncSender<Event>, s: impl Into<String>) {
    let _ = events.try_send(Event::Log(s.into()));
}
fn music_open(plan: &AudioPlan, events: &SyncSender<Event>) -> Option<MusicStream> {
    let Some(spec) = &plan.music else {
        status(events, "No stage BGM");
        return None;
    };
    match MusicStream::open(spec.clone()) {
        Ok(m) => {
            let name = spec.path.file_name().unwrap_or_default().to_string_lossy();
            status(events, format!("BGM: {name}"));
            log(
                events,
                format!(
                    "BGM stream opened: {} ({} Hz, loop={}, start={}, end={:?})",
                    spec.path.display(),
                    m.rate(),
                    spec.looping,
                    spec.loop_start,
                    spec.loop_end
                ),
            );
            Some(m)
        }
        Err(e) => {
            status(events, "BGM unavailable (see log)");
            log(events, format!("BGM error {}: {e}", spec.path.display()));
            None
        }
    }
}
// Keep lazy archive reads/decodes off the real-time music feeder. Bounded
// jobs/replies and cache pinning also bound outstanding decoded samples.
#[derive(Clone, Copy)]
struct Job {
    sound: PlaySound,
    serial: u64,
    audition: bool,
}
enum Loaded {
    Banks([Vec<SoundId>; 2], usize, usize),
    Cue(Job, Result<Clip, String>, usize, usize),
}
struct Loader {
    jobs: SyncSender<Job>,
    results: Option<Receiver<Loaded>>,
    cancel: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}
impl Loader {
    fn start(plan: &AudioPlan, cancel: Arc<AtomicBool>, events: SyncSender<Event>) -> Self {
        let paths = plan.banks.clone();
        let common = plan.common_bank.clone();
        let (jobs, requests) = mpsc::sync_channel::<Job>(16);
        let (reply, results) = mpsc::sync_channel(4);
        let token = Arc::clone(&cancel);
        let join = thread::spawn(move || {
            let (mut cache, warnings) =
                SoundCache::open_with_common(&paths, common.as_deref(), || {
                    token.load(Ordering::Acquire)
                });
            for w in warnings {
                log(&events, w);
            }
            let ids = std::array::from_fn(|i| cache.ids(i));
            if reply
                .send(Loaded::Banks(ids, cache.bank_count(), cache.ids(2).len()))
                .is_err()
            {
                return;
            }
            while !token.load(Ordering::Acquire) {
                let job = match requests.recv_timeout(Duration::from_millis(5)) {
                    Ok(job) => job,
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => break,
                };
                let clip =
                    cache.get_source(job.sound.owner, job.sound.common, job.sound.id, || {
                        token.load(Ordering::Acquire)
                    });
                if reply
                    .send(Loaded::Cue(job, clip, cache.entries(), cache.bytes()))
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            jobs,
            results: Some(results),
            cancel,
            join: Some(join),
        }
    }
}
impl Drop for Loader {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        // Release a producer blocked on a bounded result queue.
        drop(self.results.take());
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}
/// Outstanding decode requests only; never retain a tombstone per destroyed Helper.
#[derive(Default)]
struct PendingSounds {
    jobs: Vec<Job>,
}
impl PendingSounds {
    fn has_channel(&self, emitter: usize, channel: u8) -> bool {
        self.jobs
            .iter()
            .any(|j| j.sound.emitter == emitter && j.sound.channel == Some(channel))
    }
    fn insert(&mut self, job: Job) {
        if let Some(ch) = job.sound.channel {
            self.stop(job.sound.emitter, Some(ch));
        }
        self.jobs.push(job);
    }
    fn stop(&mut self, emitter: usize, channel: Option<u8>) {
        self.jobs.retain(|j| {
            j.sound.emitter != emitter || channel.is_some_and(|ch| j.sound.channel != Some(ch))
        });
    }
    fn complete(&mut self, serial: u64) -> bool {
        if let Some(i) = self.jobs.iter().position(|j| j.serial == serial) {
            self.jobs.swap_remove(i);
            true
        } else {
            false
        }
    }
}
struct Engine {
    music: Option<MusicStream>,
    loader: Loader,
    mixer: SoundMixer,
    ids: [Vec<SoundId>; 2],
    indexed: bool,
    next: [usize; 2],
    settings: AudioSettings,
    paused: bool,
    serial: u64,
    pending: PendingSounds,
    played: u64,
    failed: u64,
    cached_entries: usize,
    cached_bytes: usize,
}
impl Engine {
    fn play(&mut self, sound: PlaySound, audition: bool, events: &SyncSender<Event>) {
        if sound.owner >= 2 || sound.channel.is_some_and(|ch| ch >= CHANNELS_PER_OWNER) {
            return;
        }
        if sound.low_priority
            && let Some(ch) = sound.channel
            && (self.pending.has_channel(sound.emitter, ch)
                || self.mixer.has_channel(sound.emitter, ch))
        {
            return;
        }
        self.serial += 1;
        let job = Job {
            sound,
            serial: self.serial,
            audition,
        };
        if self.loader.jobs.try_send(job).is_err() {
            status(events, "Sound loader busy");
            return;
        }
        self.pending.insert(job);
    }
    fn stop(&mut self, owner: usize, channel: Option<u8>) {
        self.pending.stop(owner, channel);
        self.mixer.stop(owner, channel);
    }
    fn stop_all(&mut self) {
        self.pending.jobs.clear();
        self.mixer.clear();
    }
    fn collect(&mut self, events: &SyncSender<Event>) {
        for _ in 0..4 {
            let Some(result) = self.loader.results.as_ref().and_then(|r| r.try_recv().ok()) else {
                break;
            };
            match result {
                Loaded::Banks(ids, banks, common) => {
                    self.ids = ids;
                    self.indexed = true;
                    log(
                        events,
                        format!(
                            "Battle sound banks: {banks} unique, P1 {} cues, P2 {} cues, common {common} cues (payloads lazy)",
                            self.ids[0].len(),
                            self.ids[1].len()
                        ),
                    );
                }
                Loaded::Cue(job, clip, entries, bytes) => {
                    self.cached_entries = entries;
                    self.cached_bytes = bytes;
                    let s = job.sound;
                    if !self.pending.complete(job.serial) {
                        continue;
                    }
                    match clip.and_then(|clip| self.mixer.play(s, clip)) {
                        Ok(ch) if job.audition => {
                            self.played += 1;
                            status(
                                events,
                                format!("P{} SND {},{} ch {}", s.owner + 1, s.id.0, s.id.1, ch),
                            );
                            log(
                                events,
                                format!(
                                    "Audition P{} sound {},{} on channel {ch}",
                                    s.owner + 1,
                                    s.id.0,
                                    s.id.1
                                ),
                            );
                        }
                        Ok(_) => {
                            self.played += 1;
                        }
                        Err(e) => {
                            self.failed += 1;
                            if job.audition {
                                status(
                                    events,
                                    format!(
                                        "P{} SND {},{} unavailable",
                                        s.owner + 1,
                                        s.id.0,
                                        s.id.1
                                    ),
                                );
                            }
                            if self.failed <= 16 || job.audition {
                                log(
                                    events,
                                    format!(
                                        "PlaySound P{} entity {} {} {:?}: {e}",
                                        s.owner + 1,
                                        s.emitter,
                                        if s.common { "common" } else { "character" },
                                        s.id
                                    ),
                                );
                            }
                        }
                    }
                }
            }
        }
    }
    fn command(
        &mut self,
        c: Command,
        device: &Device,
        plan: &AudioPlan,
        events: &SyncSender<Event>,
    ) -> Result<(), String> {
        match c {
            Command::Pause(p) => {
                self.paused = p;
                if p {
                    device.pause()?;
                }
                // Resume after the worker has filled the bounded queue.
            }
            Command::Settings(s) => self.settings = s,
            Command::Reset => {
                device.pause()?;
                device.clear()?;
                self.stop_all();
                self.music = music_open(plan, events);
                self.next = [0; 2];
            }
            Command::Play(s) => self.play(s, false, events),
            Command::StopAll => {
                self.stop_all();
            }
            Command::Stop { owner, channel } => self.stop(owner, channel),
            Command::Audition(owner) => {
                if owner >= 2 {
                    return Ok(());
                }
                if !self.indexed {
                    status(events, "Indexing character SND banks...");
                    return Ok(());
                }
                let n = self.ids[owner].len();
                if n == 0 {
                    status(events, format!("P{}: no SND cues", owner + 1));
                    return Ok(());
                }
                // Try one actual group/number per press. Unusual or malformed
                // cues are logged rather than stalling while scanning all IDs.
                let i = self.next[owner] % n;
                self.next[owner] = (i + 1) % n;
                let id = self.ids[owner][i];
                let request = PlaySound {
                    owner,
                    emitter: owner,
                    id,
                    channel: None,
                    volume: 100,
                    pan: 0,
                    looped: false,
                    common: false,
                    frequency: 1.,
                    low_priority: false,
                };
                self.play(request, true, events);
            }
        }
        Ok(())
    }
}
fn worker(
    plan: AudioPlan,
    settings: AudioSettings,
    paused: bool,
    cancel: Arc<AtomicBool>,
    commands: Receiver<Command>,
    events: SyncSender<Event>,
) -> Result<(), String> {
    let device = Device::open()?;
    let loader = Loader::start(&plan, Arc::clone(&cancel), events.clone());
    let mut e = Engine {
        music: music_open(&plan, &events),
        loader,
        mixer: SoundMixer::default(),
        ids: [Vec::new(), Vec::new()],
        indexed: false,
        next: [0; 2],
        settings,
        paused,
        serial: 0,
        pending: PendingSounds::default(),
        played: 0,
        failed: 0,
        cached_entries: 0,
        cached_bytes: 0,
    };
    let mut running = false;
    let mut mixed = [[0.; 2]; BLOCK];
    let mut bytes = [0u8; BLOCK * 4];
    let mut last_report = Instant::now();
    let mut submitted = 0u64;
    let mut misses = 0u64;
    let mut max_queued = 0usize;
    // One pending command is taken by the timeout wait, all others are
    // drained up to the queue bound each iteration.
    let mut pending = None;
    while !cancel.load(Ordering::Acquire) {
        for _ in 0..COMMANDS {
            let Some(c) = pending.take().or_else(|| commands.try_recv().ok()) else {
                break;
            };
            if matches!(c, Command::Reset | Command::Pause(true)) {
                running = false;
            }
            e.command(c, &device, &plan, &events)?;
            if cancel.load(Ordering::Acquire) {
                return Ok(());
            }
        }
        e.collect(&events);
        if !e.paused {
            let mut queued = device.queued()?;
            if running && queued == 0 {
                misses += 1;
            }
            while queued + bytes.len() <= QUEUE_BYTES && !cancel.load(Ordering::Acquire) {
                mixed.fill([0.; 2]);
                if let Some(m) = &mut e.music {
                    match m.mix(&mut mixed, e.settings.music) {
                        Ok(true) => {}
                        Ok(false) => {
                            e.music = None;
                            status(&events, "BGM finished");
                        }
                        Err(err) => {
                            e.music = None;
                            status(&events, "BGM stopped (see log)");
                            log(&events, format!("Music decode: {err}"));
                        }
                    }
                }
                e.mixer.mix(&mut mixed, e.settings.effects);
                for (sample, b) in mixed.iter().zip(bytes.chunks_exact_mut(4)) {
                    b[..2].copy_from_slice(&to_i16(sample[0]).to_le_bytes());
                    b[2..].copy_from_slice(&to_i16(sample[1]).to_le_bytes());
                }
                device.put(&bytes)?;
                submitted += BLOCK as u64;
                queued = device.queued()?;
                // Device is asynchronous: if it consumes while we refill,
                // cap this iteration at six blocks even on a starving device.
                if submitted % (BLOCK as u64 * 6) == 0 {
                    break;
                }
            }
            max_queued = max_queued.max(queued);
            if !running {
                device.resume()?;
                running = true;
            }
        }
        if last_report.elapsed() >= Duration::from_secs(5) {
            log(
                &events,
                format!(
                    "Battle audio: {} active channels, {} accepted cues, {} unavailable cues, {} cached clips {:.2} MiB, {} music loops, {} output frames, max queue {} KiB, empty queue observations {}",
                    e.mixer.count(),
                    e.played,
                    e.failed,
                    e.cached_entries,
                    e.cached_bytes as f64 / 1048576.,
                    e.music.as_ref().map_or(0, MusicStream::loops),
                    submitted,
                    max_queued / 1024,
                    misses
                ),
            );
            last_report = Instant::now();
        }
        match commands.recv_timeout(Duration::from_millis(if e.paused { 10 } else { 3 })) {
            Ok(c) => pending = Some(c),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    log(
        &events,
        format!(
            "Battle audio closed: {} frames, {} clips, max queue {} bytes",
            submitted, e.cached_entries, max_queued
        ),
    );
    Ok(())
}

pub struct BattleAudio {
    send: SyncSender<Command>,
    events: Receiver<Event>,
    cancel: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    pub status: String,
}
impl BattleAudio {
    pub fn start(plan: AudioPlan, settings: AudioSettings, paused: bool) -> Self {
        let (send, commands) = mpsc::sync_channel(COMMANDS);
        let (event_send, events) = mpsc::sync_channel(32);
        let cancel = Arc::new(AtomicBool::new(false));
        let token = Arc::clone(&cancel);
        let worker = thread::spawn(move || {
            if let Err(e) = worker(plan, settings, paused, token, commands, event_send.clone()) {
                status(&event_send, "Audio unavailable (see log)");
                log(&event_send, format!("Battle audio device: {e}"));
            }
        });
        Self {
            send,
            events,
            cancel,
            worker: Some(worker),
            status: "Preparing battle audio...".into(),
        }
    }
    pub fn send(&mut self, c: Command) {
        if self.send.try_send(c).is_err() {
            self.status = "Audio command unavailable or queue full".into();
        }
    }
    pub fn poll(&mut self, logger: &mut Logger) {
        while let Ok(e) = self.events.try_recv() {
            match e {
                Event::Status(s) => self.status = s,
                Event::Log(s) => logger.info(s),
            }
        }
    }
}
impl Drop for BattleAudio {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use custom_engine::audio::MusicSpec;
    use std::{fs, path::PathBuf};

    #[test]
    fn pending_helper_channels_are_isolated_and_stale_replies_are_discarded() {
        use custom_engine::audio::SoundRef;
        let mut pending = PendingSounds::default();
        let mut cue = PlaySound::cue(
            0,
            SoundRef {
                common: false,
                id: (0, 1),
            },
        );
        cue.channel = Some(3);
        let job = |sound, serial| Job {
            sound,
            serial,
            audition: false,
        };
        pending.insert(job(cue, 1));
        cue.emitter = 42;
        pending.insert(job(cue, 2));
        pending.insert(job(cue, 3));
        assert!(pending.has_channel(0, 3));
        assert!(pending.has_channel(42, 3));
        assert!(!pending.complete(2));
        pending.stop(42, Some(3));
        assert!(!pending.complete(3));
        assert!(pending.complete(1));
        cue.channel = None;
        pending.insert(job(cue, 4));
        pending.insert(job(cue, 5));
        assert!(pending.complete(4) && pending.complete(5));
        assert!(pending.jobs.is_empty());
    }

    fn wait_for(a: &BattleAudio, predicate: impl Fn(&str) -> bool) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            match a.events.recv_timeout(Duration::from_millis(20)) {
                Ok(Event::Status(s) | Event::Log(s)) if predicate(&s) => return,
                Ok(_) | Err(RecvTimeoutError::Timeout) => {}
                Err(e) => panic!("Audio worker disconnected: {e}"),
            }
        }
        panic!("Expected audio event did not arrive");
    }

    #[test]
    #[ignore = "requires SDL_AUDIODRIVER=dummy and CE_CODEC_FIXTURES"]
    fn streams_and_releases_device() {
        let root = PathBuf::from(std::env::var_os("CE_CODEC_FIXTURES").unwrap());
        let music = root.join("tone.wav");
        let bank = root.join(format!("worker-{}.snd", std::process::id()));
        let payload = fs::read(&music).unwrap();
        let mut bytes = vec![0; 512];
        bytes[..12].copy_from_slice(b"ElecbyteSnd\0");
        bytes[15] = 1;
        bytes[16..20].copy_from_slice(&1u32.to_le_bytes());
        bytes[20..24].copy_from_slice(&512u32.to_le_bytes());
        for n in [0u32, payload.len() as u32, 0, 0] {
            bytes.extend(n.to_le_bytes());
        }
        bytes.extend(payload);
        fs::write(&bank, bytes).unwrap();
        let sdl = sdl3::init().unwrap();
        let _audio = sdl.audio().unwrap();
        let plan = AudioPlan {
            music: Some(MusicSpec {
                path: music,
                gain: 1.,
                looping: true,
                loop_start: 0,
                loop_end: None,
            }),
            banks: [Some(bank.clone()), Some(bank.clone())],
            common_bank: Some(bank.clone()),
            warnings: vec![],
        };
        for _ in 0..2 {
            let mut a = BattleAudio::start(plan.clone(), AudioSettings::default(), false);
            // Asynchronous indexing and music open can finish in either order.
            let start = Instant::now();
            let mut indexed = false;
            let mut playing = false;
            while !(indexed && playing) && start.elapsed() < Duration::from_secs(5) {
                if let Ok(Event::Log(s)) = a.events.recv_timeout(Duration::from_millis(20)) {
                    indexed |= s.contains("1 unique");
                    playing |= s.contains("BGM stream opened");
                }
            }
            assert!(indexed && playing);
            a.send(Command::Audition(0));
            wait_for(&a, |s| s.contains("Audition P1"));
            a.send(Command::Audition(1));
            wait_for(&a, |s| s.contains("Audition P2"));
            a.send(Command::Stop {
                owner: 0,
                channel: None,
            });
            a.send(Command::Pause(true));
            a.send(Command::Settings(AudioSettings {
                music: 0,
                effects: 50,
            }));
            a.send(Command::Reset);
            wait_for(&a, |s| s.contains("BGM stream opened"));
            a.send(Command::Pause(false));
            thread::sleep(Duration::from_millis(80));
            drop(a);
        }
        fs::remove_file(bank).unwrap();
    }
}
