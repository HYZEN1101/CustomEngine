use custom_engine::{
    audio::{
        AUTO_CHANNELS_PER_OWNER, AudioSettings, MusicSpec, MusicStream, PlaySound, RATE,
        SOUND_CACHE_BYTES, SoundArchive, SoundCache, SoundMixer, decode_clip,
    },
    catalog::Def,
};
use std::{
    fs::{self, File},
    io::{Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
static SERIAL: AtomicU64 = AtomicU64::new(0);
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "ce-audio-{}-{}",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn wav(rate: u32, samples: &[i16]) -> Vec<u8> {
    let size = (samples.len() * 2) as u32;
    let mut out = b"RIFF".to_vec();
    out.extend((36 + size).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(rate.to_le_bytes());
    out.extend((rate * 2).to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend(size.to_le_bytes());
    for s in samples {
        out.extend(s.to_le_bytes());
    }
    out
}
fn snd(path: &Path, second: u32, payload: &[u8]) {
    let mut f = File::create(path).unwrap();
    let mut h = [0u8; 24];
    h[..12].copy_from_slice(b"ElecbyteSnd\0");
    h[15] = 1;
    h[16..20].copy_from_slice(&2u32.to_le_bytes());
    h[20..24].copy_from_slice(&512u32.to_le_bytes());
    f.write_all(&h).unwrap();
    for (offset, next, number) in [(512, second, 1u32), (second, 0, 2)] {
        f.seek(SeekFrom::Start(offset as u64)).unwrap();
        for v in [next, payload.len() as u32, 100, number] {
            f.write_all(&v.to_le_bytes()).unwrap();
        }
        f.write_all(payload).unwrap();
    }
}
fn spec(path: PathBuf, looping: bool) -> MusicSpec {
    MusicSpec {
        path,
        looping,
        loop_start: 0,
        loop_end: None,
        gain: 1.,
    }
}
#[test]
fn pcm_resampling_duration_and_mono_stereo() {
    let clip = decode_clip(wav(44_100, &vec![8192; 4410]), || false).unwrap();
    assert_eq!(clip.len(), RATE as usize / 10);
    assert!(
        clip.iter()
            .all(|s| s[0] == s[1] && (8190..=8193).contains(&s[0]))
    );
    let clip = decode_clip(wav(24_000, &[0, 16384, 0]), || false).unwrap();
    assert_eq!(clip.len(), 6);
    assert!((8190..=8193).contains(&clip[1][0]));
    assert!(decode_clip(wav(48_000, &[0; 16]), || true).is_err());
}
#[test]
fn seekable_large_snd_and_shared_cache() {
    let t = Temp::new();
    let path = t.0.join("large.snd");
    let payload = wav(48_000, &[4096; 480]);
    snd(&path, 32 * 1024 * 1024, &payload);
    assert!(fs::metadata(&path).unwrap().len() > 32 * 1024 * 1024);
    // Alternate version byte ordering found in legacy authoring tools.
    let mut file = File::options().write(true).open(&path).unwrap();
    file.seek(SeekFrom::Start(12)).unwrap();
    file.write_all(&[1, 0, 1, 0]).unwrap();
    drop(file);
    let mut archive = SoundArchive::open(&path, || false).unwrap();
    assert_eq!(archive.ids().collect::<Vec<_>>(), [(100, 1), (100, 2)]);
    assert_eq!(archive.payload((100, 2)).unwrap(), payload);
    assert!(archive.payload((9, 9)).is_err());
    assert!(SoundArchive::open(&path, || true).is_err());
    let (mut cache, warnings) = SoundCache::open(&[Some(path.clone()), Some(path)], || false);
    assert!(warnings.is_empty());
    assert_eq!(cache.bank_count(), 1);
    assert_eq!(cache.bytes(), 0);
    let a = cache.get(0, (100, 1), || false).unwrap();
    let b = cache.get(1, (100, 1), || false).unwrap();
    assert!(Arc::ptr_eq(&a, &b));
    assert_eq!(cache.entries(), 1);
    assert_eq!(cache.bytes(), 480 * 4);
    assert!(cache.bytes() <= SOUND_CACHE_BYTES);
}
#[test]
fn corrupt_snd_rejected() {
    let t = Temp::new();
    let path = t.0.join("bad.snd");
    snd(&path, 520, &wav(48_000, &[0; 16]));
    assert!(SoundArchive::open(&path, || false).is_err());
    snd(&path, 2048, &wav(48_000, &[0; 16]));
    File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(2050)
        .unwrap();
    assert!(SoundArchive::open(&path, || false).is_err());
}
#[test]
fn stage_music_paths_and_volume() {
    let t = Temp::new();
    let stages = t.0.join("stages");
    let sound = t.0.join("sound");
    fs::create_dir_all(&stages).unwrap();
    fs::create_dir_all(&sound).unwrap();
    fs::write(sound.join("Tone.WAV"), wav(48_000, &[2000; 16])).unwrap();
    let stage = stages.join("arena.def");
    let d = Def::parse(
        "[Music]\nbgmusic=../sound/tone.wav\nbgmvolume=43\nbgmloop=1\nbgmloopstart=2\nbgmloopend=8",
    );
    let m = MusicSpec::from_stage(&t.0, &stage, &d).unwrap().unwrap();
    assert_eq!(m.path.file_name().unwrap(), "Tone.WAV");
    assert!((m.gain - 0.43).abs() < 0.001);
    assert_eq!(m.loop_start, 2);
    assert_eq!(m.loop_end, Some(8));
    assert!(m.looping);
    let d = Def::parse("[Music]\nbgmusic=Tone.WAV\nbgvolume=255");
    assert!(MusicSpec::from_stage(&t.0, &stage, &d).unwrap().is_some());
    let d = Def::parse("[Music]\nbgmusic=../../outside.wav");
    assert!(MusicSpec::from_stage(&t.0, &stage, &d).is_err());
    assert!(
        MusicSpec::from_stage(&t.0, &stage, &Def::parse("[Music]\nbgmusic="))
            .unwrap()
            .is_none()
    );
}
#[test]
fn stream_loops_native_sample_points_and_finishes() {
    let t = Temp::new();
    let path = t.0.join("tone.wav");
    fs::write(&path, wav(48_000, &[0, 8192, 16384, 24576, -8192])).unwrap();
    let mut music = MusicStream::open(spec(path.clone(), false)).unwrap();
    let mut frames = Vec::new();
    while let Some(f) = music.next_frame().unwrap() {
        frames.push(f);
    }
    assert_eq!(frames.len(), 5);
    assert!((frames[3][0] - 0.75).abs() < 0.001);
    let mut m = spec(path, true);
    m.loop_start = 1;
    m.loop_end = Some(4);
    let mut music = MusicStream::open(m).unwrap();
    for expected in [0., 0.25, 0.5, 0.75, 0.25, 0.5, 0.75, 0.25] {
        assert!((music.next_frame().unwrap().unwrap()[0] - expected).abs() < 0.001);
    }
    assert!(music.loops() >= 2);
    let mut muted = [[0.; 2]; 10];
    assert!(music.mix(&mut muted, 0).unwrap());
    assert_eq!(muted, [[0.; 2]; 10]);
}
#[test]
fn channels_bounded_and_independent() {
    let clip: Arc<[[i16; 2]]> = Arc::from([[16384, 16384]; 2]);
    let mut mixer = SoundMixer::default();
    let mut p = PlaySound {
        owner: 0,
        emitter: 0,
        id: (1, 1),
        channel: Some(0),
        volume: 100,
        pan: -100,
        looped: true,
        common: false,
        low_priority: false,
        frequency: 1.,
    };
    mixer.play(p, clip.clone()).unwrap();
    let mut out = [[0.; 2]; 5];
    mixer.mix(&mut out, 50);
    assert_eq!(out, [[0.25, 0.]; 5]);
    mixer.play(p, clip.clone()).unwrap();
    assert_eq!(mixer.count(), 1);
    p.channel = None;
    for owner in 0..2 {
        p.owner = owner;
        p.emitter = owner;
        for _ in 0..40 {
            mixer.play(p, clip.clone()).unwrap();
        }
    }
    assert_eq!(mixer.count(), 1 + 2 * AUTO_CHANNELS_PER_OWNER as usize);
    mixer.stop(0, Some(0));
    assert_eq!(mixer.count(), 2 * AUTO_CHANNELS_PER_OWNER as usize);
    mixer.stop(0, None);
    assert_eq!(mixer.count(), AUTO_CHANNELS_PER_OWNER as usize);
    mixer.clear();
    p.looped = false;
    mixer.play(p, clip).unwrap();
    mixer.mix(&mut out, 0);
    assert_eq!(mixer.count(), 0);
    let mut settings = AudioSettings::default();
    settings.adjust(true, 200);
    settings.adjust(false, -200);
    assert_eq!(
        settings,
        AudioSettings {
            music: 100,
            effects: 0
        }
    );
}
#[test]
#[ignore = "requires local synthetic codec fixtures and optional installed character assets"]
fn local_audio_files() {
    let dir = PathBuf::from(std::env::var_os("CE_CODEC_FIXTURES").unwrap());
    for ext in ["wav", "ogg", "mp3", "flac"] {
        let path = dir.join(format!("tone.{ext}"));
        let mut m = MusicStream::open(spec(path.clone(), false)).unwrap();
        let mut frames = 0;
        let mut peak = 0f32;
        while let Some(f) = m.next_frame().unwrap() {
            frames += 1;
            peak = peak.max(f[0].abs());
            assert!(frames < 52_000);
        }
        assert!(frames >= 46_000 && peak > 0.01, "{ext}: {frames} {peak}");
        let mut m = MusicStream::open(spec(path, true)).unwrap();
        for _ in 0..100_000 {
            assert!(m.next_frame().unwrap().is_some());
        }
        assert!(m.loops() >= 2);
        eprintln!("{ext}: {frames} output frames, peak {peak}, looping OK");
    }
    if let Some(root) = std::env::var_os("CE_AUDIO_ROOT") {
        for path in [
            "chars/Carlin.Blood-CKOFM/sc/Carlin.Blood.snd",
            "chars/Gustab-CKOFM/Sys/Gustab.snd",
        ] {
            let path = PathBuf::from(&root).join(path);
            let (mut cache, warnings) =
                SoundCache::open(&[Some(path.clone()), Some(path.clone())], || false);
            assert!(warnings.is_empty(), "{warnings:?}");
            let ids = cache.ids(0);
            assert!(ids.len() > 100);
            let mut decoded = 0;
            for id in &ids {
                match cache.get(0, *id, || false) {
                    Ok(a) => {
                        assert!(!a.is_empty());
                        let b = cache.get(1, *id, || false).unwrap();
                        assert!(Arc::ptr_eq(&a, &b));
                        decoded += 1;
                    }
                    Err(e) => eprintln!("{path:?} {id:?}: {e}"),
                }
                assert!(cache.bytes() <= SOUND_CACHE_BYTES);
            }
            eprintln!(
                "{path:?}: {decoded}/{} cues decoded, {} cache bytes",
                ids.len(),
                cache.bytes()
            );
            assert!(decoded > 100);
        }
    }
}

#[test]
fn common_sound_bank_shares_cache_and_frequencies_and_priority_are_bounded() {
    use custom_engine::audio::SoundRef;
    let t = Temp::new();
    let path = t.0.join("common.snd");
    snd(&path, 4096, &wav(48_000, &[8192; 8]));
    let fight = t.0.join("fight.def");
    fs::write(&fight, "[Files]\ncommon.snd=common.snd").unwrap();
    let mut plan = custom_engine::audio::AudioPlan::default();
    plan.load_common(&t.0, &fight);
    assert_eq!(
        plan.common_bank.as_deref(),
        Some(path.canonicalize().unwrap().as_path())
    );
    let (mut cache, warnings) =
        SoundCache::open_with_common(&[Some(path.clone()), None], Some(&path), || false);
    assert!(warnings.is_empty());
    assert_eq!(cache.bank_count(), 1);
    let common = cache.get_source(1, true, (100, 1), || false).unwrap();
    assert!(Arc::ptr_eq(
        &common,
        &cache.get(0, (100, 1), || false).unwrap()
    ));
    assert!(cache.get(1, (100, 1), || false).is_err());
    let mut cue = PlaySound::cue(
        0,
        SoundRef {
            common: true,
            id: (100, 1),
        },
    );
    cue.channel = Some(31);
    cue.frequency = 2.;
    let mut mixer = SoundMixer::default();
    mixer.play(cue, common.clone()).unwrap();
    cue.low_priority = true;
    cue.volume = 0;
    mixer.play(cue, common.clone()).unwrap();
    let mut out = [[0.; 2]; 4];
    mixer.mix(&mut out, 100);
    assert!(out.iter().all(|s| s[0] > 0.24));
    assert_eq!(mixer.count(), 0);
}

#[test]
fn helper_sound_channels_use_entity_identity_and_bounded_voices() {
    use custom_engine::audio::{MAX_VOICES, SoundRef};
    let clip: Arc<[[i16; 2]]> = Arc::from([[16384, 16384]; 2]);
    let mut mixer = SoundMixer::default();
    let mut root = PlaySound::cue(
        0,
        SoundRef {
            common: false,
            id: (0, 1),
        },
    );
    root.channel = Some(3);
    root.looped = true;
    let mut helper = root;
    helper.emitter = 42;
    mixer.play(root, clip.clone()).unwrap();
    mixer.play(helper, clip.clone()).unwrap();
    assert_eq!(mixer.count(), 2);
    assert!(mixer.has_channel(0, 3) && mixer.has_channel(42, 3));
    mixer.stop(42, Some(3));
    assert!(mixer.has_channel(0, 3) && !mixer.has_channel(42, 3));
    helper.channel = None;
    for id in 2..(MAX_VOICES * 3) {
        helper.emitter = id;
        mixer.play(helper, clip.clone()).unwrap();
        assert!(mixer.count() <= MAX_VOICES);
    }
    assert_eq!(mixer.count(), MAX_VOICES);
    assert!(mixer.has_channel(0, 3));
    mixer.clear();
    helper.looped = false;
    mixer.play(helper, clip).unwrap();
    mixer.mix(&mut [[0.; 2]; 4], 100);
    assert_eq!(mixer.count(), 0);
}
