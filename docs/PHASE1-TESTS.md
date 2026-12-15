# Phase 1 verification sheet

The user should test the optimized build copied beside the original executable. Never overwrite the original. This version is intentionally a diagnostic, not a playable MUGEN replacement.

| Check | Expected |
| --- | --- |
| Build release | dist/CustomEngine.exe produced only after script verifies Windows x64, imports and smoke test; no required engine DLL in dist |
| Launch from KOFM root | Diagnostic window, "Legacy layout detected", reports number of expected paths present (not an actual asset compatibility test) |
| Run with unrelated working directory | EXE-relative content detection still works |
| Run from empty folder | Diagnostic starts, explains missing paths instead of crashing |
| Resize | 4:3 logical area letterboxes, marker remains correctly positioned |
| Mouse | Left click inside arena moves marker on next tick; black bars and margins don't move it |
| Fullscreen | F11 toggles; clicks cannot move marker during fullscreen; cursor returns to windowed mode |
| Keyboard | Arrow keys move, Space pauses, N while paused steps exactly one tick, R resets, Esc exits |
| Gamepad | Connect/disconnect controller, D-pad/stick moves, Start pauses, South steps while paused, Back resets |
| Focus | Focus loss clears pending mouse input and stops taking active movement input; refocus restores it |
| Stats | Measured FPS/frame update times and tick count; private bytes/working set shown on Windows if API succeeds; no VRAM estimate pretending to be measured |
| Repeatability | `--headless-ticks 600` yields identical `ticks=600 x=604 y=279 fingerprint=cb71815b6aaa20e1` twice |
| CLI | --version, --help, --licenses and --inspect work without rendering |
| Content safety | No changed original files, no executable or DLL/plugin from content launched; engine log separate under LOCALAPPDATA |
| Clean machine | Copy only EXE to a compatible Windows 10/11 x64 machine without Rust/CMake/MSVC/SDL installed; run original diagnostic and repeat above checks |
| Stability | Let diagnostic run at least a few minutes, resize/toggle modes and verify memory does not grow unexpectedly; close/reopen |

Before claiming Phase 1 complete, confirm the full Windows release workflow, real display/GPU, input hardware and clean-machine tests. Headless/dummy-driver execution alone is not sufficient. Return exact errors, console/latest.log output or screenshots if anything fails.

Future benchmark plan: compare old/new under the same user-owned local content, game speed and display settings; measure cold/warm load time, private bytes, working set, GPU allocation and p95/p99 frame work. Full roster and decoded resource profiling start in later phases. No performance or compatibility percentages are promised at this stage.
