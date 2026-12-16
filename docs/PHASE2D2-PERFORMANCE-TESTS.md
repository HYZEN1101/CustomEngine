# Phase 2D.2 performance verification (0.2.5)

Apply over the formatted 0.2.4 source tree:

```powershell
cargo fmt --all
git apply --check "$HOME\Downloads\custom-engine-phase2d2-performance.patch"
git apply "$HOME\Downloads\custom-engine-phase2d2-performance.patch"
cargo fmt --all
cargo test --locked --target x86_64-pc-windows-msvc
$kofm = "C:\Users\Hp\Desktop\KOFM Selected Roster"
cargo run --locked --target x86_64-pc-windows-msvc -- --content-root "$kofm"
```

## Manual validation

1. Spend a few seconds selecting two fighters, then open stage selection.
   The first page should generally be ready from background warming.
2. Leave an animated stage highlighted for at least five seconds. Motion
   should be smooth; watch the log for `Stage stats` window FPS and mean
   render milliseconds. The target is about 60 delivered frames/second,
   subject to actual stage complexity, display/driver and machine speed.
3. Rapidly move up/down and select a different row with the mouse, then
   revisit the same stages. A warm stage should show its own image
   immediately. First-time large archives may still need loading.
4. Navigate across several pages, back to fighters, then into the stage
   screen again. Check portrait responsiveness and scene/snapshot memory.
5. Restart the engine and repeat to verify the persisted composed stills.
   The previous portrait disk cache remains unchanged.
6. Turn background animation off in Options and verify stage previews
   remain static; re-enable it to resume animation.
7. Confirm a stage and verify its match preview remains animated.

Optional compatibility/benchmark tests use the same local DEF/SFF pair as
Phase 2D.2. No third-party stage is shipped with this patch.

```powershell
$env:CE_STAGE_DEF = "$kofm\stages\MUGEN-Yellow-Shine-CarrierZoom.def"
$env:CE_STAGE_SFF = "$kofm\stages\MUGEN-Yellow-Shine-Carrier.sff"
cargo test --locked --target x86_64-pc-windows-msvc --test stage_scene local_stage_pair -- --ignored --nocapture
```

The optional dummy SDL menu pacing test uses two copies of the same local
animated DEF with its shared sprite archive; requires a working SDL dummy
driver. It measures actual delivered preview frames in the menu path and
tests two warm stage switches. The main game content is not modified.

Build the single executable when satisfied:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-release.ps1
```
