# Phase 2D.2 verification

From the formatted Phase 2D.1 (0.2.3) source tree:

```powershell
cargo fmt --all
git apply --check "$HOME\Downloads\custom-engine-phase2d2.patch"
git apply "$HOME\Downloads\custom-engine-phase2d2.patch"
cargo fmt --all
cargo test --locked --target x86_64-pc-windows-msvc
$kofm = "C:\Users\Hp\Desktop\KOFM Selected Roster"
cargo run --locked --target x86_64-pc-windows-msvc -- --content-root "$kofm"
```

## Manual tests

- Select two available characters and highlight the Yellow Shine carrier
  stage (the zoom variant if present). The preview should include the sky,
  mountains, sea and deck, with moving light particles, not just sky.
- Navigate quickly among stages, including animated and wide-aspect
  stages. The menu should remain responsive, no prior stage should appear
  after a new selection, and a loading or unavailable status is valid.
- Scroll back to a previously selected arena. Its scene is loaded again;
  the shared archive index may be reused. Portrait disk caching is unchanged.
- Confirm a stage. The match preview should display the composed scene.
- Return to Options and turn Background Animation off. Reenter stage
  selection. The initial composition should stay visible without updates.
- Test fullscreen, windowed click navigation, back to roster and exit.
- Try the previously failing stages (SFF1 directory errors). The fixed
  subheader length may correct these; actual archive samples are needed
  for confirmation. A partial scene/fallback is not a fatal error.
- Inspect the log: layer/sprite counts, scene byte estimate, partial
  warnings and cumulative animation frames; compare process memory to 2D.1.

The optional indexed SFF local compatibility test is ignored by default.
Use your own DEF and SFF pair and run it explicitly for an animated stage
which should load all of its assets:

```powershell
$env:CE_STAGE_DEF = "$kofm\stages\MUGEN-Yellow-Shine-CarrierZoom.def"
$env:CE_STAGE_SFF = "$kofm\stages\MUGEN-Yellow-Shine-Carrier.sff"
cargo test --locked --target x86_64-pc-windows-msvc --test stage_scene local_stage_pair -- --ignored --nocapture
```

For a release artifact, keep the existing single-EXE verification:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-release.ps1
```

Copy only `dist\CustomEngine.exe` into the local content root. No external
runtime DLLs or bundled stage assets are added by Phase 2D.2.
