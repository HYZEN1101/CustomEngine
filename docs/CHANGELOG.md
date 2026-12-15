# Changelog

## 0.2.1 — Phase 2B: original animated match hub
- Local title scene layer and AIR frame import with bounded animation timing, flat parallax fallback, tiling, palette previews and GPU cache.
- Original title menu, two-fighter/stage selection and static match review; stale/empty/unlisted slots preserved and disabled.
- Local SND PCM menu cues, session options, and retained content studio/diagnostic modes.
- No new dependencies. Rust/Windows validation still pending for this increment; no playable combat or exact screenpack rendering.

## 0.2.0 — Phase 2A: first content import
- Read-only CFG/DEF and ordered roster/stage index, relative root-constrained lookup, missing entries retained.
- SFF 2.00/2.01 metadata, palette/sprite links and indexed raw/RLE8/PNG preview.
- Distinct content studio with one preview texture, inventory CLI and preserved diagnostic fallback.
- Original fixture tests; no additional dependency or runtime DLL. Native Rust/Windows validation remains pending.

## 0.1.0 — Phase 1 diagnostic foundation
- Independent Rust workspace with pinned toolchain and dependency lock.
- SDL3 static-link prototype and original pixel-marker diagnostic.
- EXE-relative content path discovery, inspect CLI, bounded fixed-step simulation and headless fingerprint.
- Keyboard/gamepad/windowed mouse input, debug pause/step/reset, viewport mapping, fullscreen toggle.
- Diagnostics and Windows process memory sampling with engine-owned log.
- VS Code tasks, native Windows release build, dependency audit, smoke-test workflow.
- Not implemented: legacy data parsing, playable fights, game modes, previews, gameplay scripting, audio mixer or release acceptance on the user's PC.
