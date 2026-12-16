# Phase 2D.3 — Animated fighter previews

Apply over the formatted Phase 2D.2 performance (0.2.5) source:

```powershell
cd D:\CustomEngine
cargo fmt --all
git apply --check "$HOME\Downloads\custom-engine-phase2d3.patch"
git apply "$HOME\Downloads\custom-engine-phase2d3.patch"
cargo fmt --all
cargo test --locked --target x86_64-pc-windows-msvc
$kofm = "C:\Users\Hp\Desktop\KOFM Selected Roster"
cargo run --locked --target x86_64-pc-windows-msvc -- --content-root "$kofm"
```

## Check the following in the actual roster

1. Highlight an available fighter with an ordinary animated idle AIR
   action 0. The selected fighter's detail panel should start with the
   regular large portrait and transition to a live preview when ready.
   Grid thumbnails should remain static and responsive.
2. Move the cursor swiftly through several rows, then move back.
   A previous character's animation must never appear on another slot.
3. Try fighters with large archives, missing AIR files, one-frame idles
   or broken sprite references. Their existing portrait remains usable.
4. Select two fighters. During arena selection their animations are
   warmed; after confirming the stage, both fighter panels and the
   stage preview can animate concurrently.
5. Under Options, switch Menu Animation off. Fighter previews return
   to static large portraits. Re-enable it and retest.
6. Test the optional `[CustomEngine Preview]` section in a character DEF,
   if desired. Set `action = 9000` only if that AIR action exists.
   Set `action = -1` to disable the individual animated preview.
   Restart the engine after changing a DEF or AIR file.
7. Inspect the new "Animated portrait stats:" log lines for completed,
   static-only, failed, cancelled, retained MiB and visual uploads.
   Compare the existing stage FPS stats after visiting the match review.

The automated fixtures use original small synthetic sprites. The SDL dummy
driver pacing test and Yellow Shine regression tests are optional:

```powershell
$env:SDL_VIDEO_DRIVER = "dummy"
cargo test --locked --target x86_64-pc-windows-msvc --bin custom-engine animated_portrait_menu_pacing -- --ignored --nocapture
Remove-Item Env:SDL_VIDEO_DRIVER
```

The fixture animation changes every tick, whereas real AIR animations
often hold a pose across multiple ticks, so their visible frame-change
count can naturally be lower than 60 even when the timing is correct.

The actual character archives are not bundled with the patch. If a
fighter does not animate or shows incorrect colors, provide its DEF,
AIR and SFF (and the default ACT palette if it uses one) for a targeted
compatibility test.

When satisfied, build the single executable as usual:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-release.ps1
```
