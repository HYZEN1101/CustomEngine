# Phase 2B local validation (v0.2.1)

This update starts the original title frontend and match-setup flow. It does not
implement the full legacy screenpack or fight simulation. Keep the previous
working Git commit and release EXE.

1. Apply the incremental patch to the formatted and tested 2A project, after
   the four SDL Error.to_string conversions from the previous fix.
2. Run cargo fmt --all, cargo test --locked --target x86_64-pc-windows-msvc.
3. Run the same inventory command as before. Existing counts should remain
   unchanged, because we do not edit select.def. 70 stale/unresolved character
   entries and 7 unresolved stages may simply be old deleted downloads.
4. Launch using --content-root with the complete local installation. Expect
   scrolling/animated imported title layers behind the original interface.
   Parallax, alpha factors and certain controller/mask details are approximate.
5. Choose Match Setup. Test available, stale, explicit empty and unlisted cells.
   Unavailable cells can be inspected but cannot be confirmed. Use two available
   entries, then select an available stage. The review displays selections only.
6. Back out through the sequence; test gamepad, mouse clicks in windowed mode,
   F11 resize and Escape. Confirm fullscreen mouse clicks are ignored.
7. Open Options and toggle cues and animation. Confirm title cues play as
   you move and confirm (when local SND file contains valid PCM). Sounds are
   not queued indefinitely; a new cue replaces the previous one.
8. Open Asset Studio from the title; Escape returns to the hub. Also run
   standalone --studio, --diagnostic, --inventory and --title --software
   --smoke-frames 8. Existing --smoke-frames defaults to the studio.
9. Run the existing release script. Copy only dist/CustomEngine.exe next to
   authorized local assets once verified; keep the 2A executable as backup.

Verification: the prior 2A version passed 17 automated tests and the user's
native release build. The authoring workspace still lacks Rust/Cargo/rustfmt.
The new Rust source and Windows integration must be checked locally. Tests
include original path/selection fixture, AIR timing, layers, SND bounds/PCM,
and a dummy title renderer which verifies texture upload and audio stream
initialization. No copyrighted assets are included in the patch.

Independent read-only probe of the supplied fixture: 11 title layers, 9
referenced actions, 7 distinct nonblank sprite IDs, all indexed PNG format 10.
All three configured SND cues are short stereo PCM: two 8-bit and one 16-bit
at 22,050 Hz. A C probe against the already-built SDL3 library also opened,
queued original synthetic PCM to, and closed the dummy audio playback
stream. These are not a substitute for compiling the Rust integration.
