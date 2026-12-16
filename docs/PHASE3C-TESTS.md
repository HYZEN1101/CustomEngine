# Phase 3C acceptance

Use the same local installation and existing release script. The content
directory is read-only; do not overwrite the original game executable.

## Windows hands-on
- Launch match review and enter the battle workbench on an arena with a
  valid [Music] bgmusic entry. Music should begin and loop continuously as
  actors/camera move at 60 Hz. Test MP3, OGG Vorbis and WAV if available.
- F5/F6 cycle actual character SND IDs (voices, hits, effects or silence
  depending on the bank). Status reports the ID/channel. Repeat a few
  times; test mirror matches and unusually large SND archives.
- Rapidly request sounds while music plays. Music should continue; an
  overloaded bounded loader can report busy rather than block the renderer.
  F7 cancels queued cues and stops active channels (already queued device
  samples may finish playing briefly).
- Adjust music with -/=; effects with comma/period. Verify levels are
  independent. Check Options music/effects settings before/after a battle.
  Levels persist within the session only.
- Space pauses audio alongside animation; resume continues. R restarts music
  and clears cues. N steps visuals without unpausing audio.
- Escape returns to match review and stops battle audio. Start another
  match, including a stage with no music or a missing file; verify graceful
  behavior and no leftover BGM or growing audio memory.
- F2 and latest.log show status, active channel count, decoded cache,
  music loops, submitted frames, maximum queued input and empty-queue
  observations every five seconds. The last is a diagnostic, not a hardware
  underrun count. Check Windows audio device and output latency by ear.
- Build dist/CustomEngine.exe with scripts/build-release.ps1; verify its
  import audit and run it from the content folder.

## Automated
cargo test --locked --target x86_64-pc-windows-msvc

Audio fixtures are generated entirely in tests. Optional local codec tests
can use a one-second synthetic 44.1 kHz stereo tone saved as tone.wav,
tone.ogg, tone.mp3 and tone.flac under CE_CODEC_FIXTURES:

cargo test --locked --features linux-console --test audio_foundation local_audio_files -- --ignored --nocapture

Optional CE_AUDIO_ROOT is a local authorized installation containing the
Carlin and Gustab SND paths listed in the test. The test exercises each
indexed cue and mirror cache sharing without distributing any assets.

SDL_AUDIODRIVER=dummy cargo test --locked --features linux-console streams_and_releases_device -- --ignored --nocapture

The dummy-device test needs CE_CODEC_FIXTURES/tone.wav and checks independent
workers, cue loading, pause/reset, and device teardown/reopen. It cannot
validate actual Windows output or perceptual loop seams/sync.
