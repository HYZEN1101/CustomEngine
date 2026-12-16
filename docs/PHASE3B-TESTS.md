# Phase 3B — native battle renderer and automatic camera

Apply after 0.3.0. Run cargo fmt, cargo test with the Windows target, and load
the local content as in Phase 3A. Open a match preview and confirm to enter the
battle test. No content files should change.

## Manual validation (Windows)
- Test Rainfall Valley (the Phase 3A recording) with Carlin and Gustab.
  Note the backend displayed in the top bar, e.g. direct3d11. It should NOT
  say CPU REFERENCE unless the renderer falls back; see latest.log for reason.
- Toggle F4 while paused and compare native and reference visuals. Native
  texture detail should be better on high-res stages. Minor rounding and
  nearest-sampling differences are acceptable; missing/flipped sprites,
  wrong palettes, gaps or wrong layers are not.
- Test animated rain and other stage effects, especially AS/add/sub blend,
  clipping, tiled scenery and parallax. Check that fighters remain between
  stage background and foreground. Test mirror matches with different
  palettes, larger characters, and large stages.
- Hold A/D or arrows, individually and together; automatic camera should
  keep both fighter axes inside the reachable view (oversize sprite art can
  still reach the edge; no collision or sprite-width physics yet).
- F3 enables manual mode. Use J/L and I/K. Downward pan cannot cross the
  initial authored floor. Press F3 again for auto framing.
- PageUp/Down request zoom in/out, only if the authored stage allows it.
  Test Yellow Shine Carrier Zoom. Auto zoom can reduce requested zoom as
  fighters separate. Missing zoom limits mean fixed zoom.
- Pause, N step, R reset, F11 toggle fullscreen; return via Esc or windowed
  Back and verify match choices remain. Reset restores auto mode/initial zoom.
- F2 shows draw rate, CPU submission ms, dropped ticks and zoom. Read the
  log for backend, uploads, evictions and texture bytes. Target 60 ticks/s
  and 60 draws/s, not a guarantee on every PC or stage.
- Launch/exit at least ten matches and compare process working set and texture
  statistics. Uploads may briefly hitch on the first use of a large sprite;
  native texture cache is per match, 96 MiB nominal RGBA + driver overhead.

## Automated tests
The normal suite covers camera bounds/zoom/follow, shape/UV equivalence
against the CPU reference, geometry budget fallback and blend upload math.
Two opt-in SDL dummy tests use synthetic content; run serially:
```powershell
$env:SDL_VIDEODRIVER = "dummy"
$env:SDL_AUDIODRIVER = "dummy"
cargo test --locked --target x86_64-pc-windows-msvc --bin custom-engine native_texture_pixels_and_cache -- --ignored --nocapture
cargo test --locked --target x86_64-pc-windows-msvc --bin custom-engine workbench_worker_window_pause_step_reset_and_cancel -- --ignored --nocapture
Remove-Item Env:SDL_VIDEODRIVER, Env:SDL_AUDIODRIVER
```
First validates actual SDL readback for clipped/transparent/flipped palette
textures and detail, second covers native and reference switching, reset,
pause, step, geometry failure fallback and cancel. The software backend is
used in these tests; it is not proof of Windows GPU performance.

Optional local_battle_assets_and_frame (Phase 3A environment variables)
compares CPU framebuffer time and native command-preparation time over 120
frames. Command timing excludes GPU upload, draw and present. Build the single
release EXE using scripts/build-release.ps1.

## Deferred
Full vertical follow/jump camera, camera physics, special BG features beyond
Phase 3A, shadows/reflections, battle audio, character state and combat.
