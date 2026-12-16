# Phase 3A — battle renderer workbench

Apply after 0.2.9. Verify:
- cargo fmt --all
- cargo test --locked --target x86_64-pc-windows-msvc
- cargo run --locked --target x86_64-pc-windows-msvc -- --content-root "$kofm"

## Automated

Platform-independent battle tests verify original sprite dimensions, AIR
blanks and held actions, shared native sprites, world axes/facing/coordinate
conversion, per-instance palette/factors, cached background invalidation,
foreground drawing after actors, bounded ticks and movement, and reset.

Optional dummy SDL regression on Windows:
```powershell
$env:SDL_VIDEODRIVER = "dummy"
$env:SDL_AUDIODRIVER = "dummy"
cargo test --locked --target x86_64-pc-windows-msvc --bin custom-engine workbench_worker_window_pause_step_reset_and_cancel -- --ignored --nocapture
Remove-Item Env:SDL_VIDEODRIVER, Env:SDL_AUDIODRIVER
```
This uses original generated tiny sprites, verifies one shared mirror asset
with two palettes, ignores UI-only portrait opt-out in the battle workbench,
checks texture presentation, pause, single step, reset and early cancellation.
Optional `local_battle_assets_and_frame` uses CE_BATTLE_ROOT, CE_BATTLE_P1,
CE_BATTLE_P2 and CE_BATTLE_STAGE (absolute paths to local DEFs under the root)
and composes 120 frames. Carlin/Gustab and Yellow Shine Carrier (Zoom) passed
on Linux; Windows GPU/window and full-roster stage timings remain unmeasured.

## Manual checks

1. Choose fighters and palettes, select a stage, press Enter from Match
   Review. Expect a live scene with two native idle sprites at stage spawn
   coordinates, not preview boxes. No attacks or battle HUD yet.
2. F2 shows world-foot-axis crosshairs and measured frame/composition timings.
   A/D and left/right move anchors. J/L and I/K test camera pan, bounded by
   the stage camera configuration. No auto camera follow, collision or physics.
3. Pause via Space, single-step N, reset R, toggle F11, return Esc. Verify
   previously selected fighters/stage/palettes remain on Match Review. Try
   windowed Back, controller Start and controller Back/East.
4. Verify foreground scenery overlaps fighters correctly, and mirror
   selections use different colors. Test high-resolution and animated stages;
   unsupported layers/partial stage imports are logged and labelled.
5. Try a missing/malformed idle or stage; the workbench reports a failure
   rather than executing character scripts or showing a false fight.
6. Close or cancel while loading, repeat launch 10 times; check latest.log
   for frame times and dropped ticks and the OS process working set.
7. Build release single EXE using scripts/build-release.ps1.

Next: GPU sprite pipeline and higher fidelity output; battle sound/BGM;
then playable state and input runtime. The CPU reference compositor targets
60 Hz, but does not promise that rate for every large stage/hardware.
