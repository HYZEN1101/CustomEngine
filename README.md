# Custom Engine — Phase 4H4 Scripted combat timing
Version 0.4.44. Original Rust engine foundation, not a playable or complete MUGEN replacement yet.

The goal is a single native Windows x64 executable that can eventually load the user's authorized legacy-format content. This build adds a read-only content studio for local authorized screenpack artwork and roster/stage manifests. The Phase 1 diagnostic remains available. It **does not yet run complete fights or render exact legacy menu layouts**. The battle workbench automatically executes a bounded subset of character scripts and direct combat and standalone projectile combat. Do not overwrite your original mugen.exe. No original engine code or copyrighted game assets are included.

See [the compatibility audit](docs/COMPATIBILITY-AUDIT.md) for verified legacy behavior and remaining gaps.

## Current battle controls (0.4.34)

Scripted attack, hit and guard sound cues are enabled automatically when audio is available.
Character-local Explod animations, including effect-specific lifetime, movement,
binding, facing, scale, blending and draw priority, now run automatically.
No new debug keys are required. The 128-effect match / 64-effect owner limits
are independent of the existing bounded artwork cache. Normal visual Helpers
now run their own StateDefs, variables, nested spawns, position binding and
sprite/effect playback. A maximum of 32 Helpers per root / 64 per match shares
the existing artwork and script programs; no additional controls are required.
Explod random offsets and legacy failed Helper read comparisons are supported.
Helpers now execute PlaySnd/StopSnd with separate entity channels and shared SND banks.
Normal sprites at equal priority draw the later submission first; HitDef sprite
priorities apply on contact, and ontop effects remain above stage foreground.
Automatic HitDef hit/guard sparks and F-prefixed Explods can use shared motif fightfx.
Intro and special-effect frames receive bounded startup and streaming lookahead;
math constants PI/E work for scripted particle rotations. Direct HitDef distance
limits and snap offsets use stage coordinates, preserving both fighters' local scales.
Scripted Pause/SuperPause now gate player, helper, Explod, round and stage
clocks independently. SuperPause supports flash/sound references, poweradd,
unhittable, target defence adjustment and a simple stage/opponent darkening pass.
F3 fills both power meters in the workbench for super-move testing.
Root HitDefs can use projectile-class attributes without creating a projectile.
Scripted Zoom, Offset, EnvShake, EnvColor, BGPalFX, AllPalFX and actor PalFX
are supported. Base camera following is independent of pausebg; authored zoom
and shake change presentation only. Pos X / PosSet X use the base camera center.
Palette effects requiring per-pixel transforms temporarily use the bounded CPU
battle surface, returning to native rendering as soon as the effect ends.
Full palette ownership/darkening groups, HitDef palette payloads, AfterImage,
helper combat, player-type Helpers, separate projectiles, screen-space effects
and 3D rotation remain deferred; exact collision, camera and pause sequencing is
not yet proven.

Opening a battle now starts authored round initialization and enables direct
combat automatically. **Enter** skips the unfinished intro sequence and
starts an immediate active fight; **R** performs a fresh round restart.

- P1: WASD + Z/X/C/V/B/G for movement and six attack buttons.
- P2: arrow keys + 1–6 (number row or numpad).
- F1: compact state, input, collision and performance debug panel.
- F2: visual AIR boxes (red attack, green hurt). Neither debug toggle changes
  the simulation or resets the fighters.
- F3: refill both power meters for testing supers (workbench only).
- Space: pause/resume. N: single tick while paused. R: reset.
- Esc: return to the menu. F11: fullscreen.

The old visual movement, script-only mode switches, audio auditions, manual
camera and manual CPU renderer shortcuts have been retired from the battle
screen. CPU fallback still works automatically; audio settings remain in the
menu. The debug panel's DEF field shows whether a direct HitDef is armed,
consumed (USED), or absent. TOUCH is geometric overlap only. Every actual
contact is written as a HIT or BLOCK log entry with damage, remaining life
and target state. H/B are successful hits/blocks, respectively. This is still experimental combat, not a completed fight engine.

Knockdown recovery now observes the character's declared lie-down time and
executes its own get-up state and animation. Fall velocity, recovery queries
and landing damage are supported for direct root hits. Hold away from the
opponent to guard; hold down-away to crouch guard. Air guard depends on the
attack's guardflag and character states. Guarding uses authored common states,
chip damage, guard hitpause, pushback, blockstun and power gain. Releasing
guard returns through the authored guard-end animation. Helpers, projectiles,
full KO/round results and multi-target combat remain deferred. Direct throws now support victim-only state destinations as well as paired states. Target updates follow the throw owner, and Width reserves edge/push space without tying movement to the camera.

Scalar StateDef velset parameters now update only X; missing optional common
state recovery constants use MUGEN-compatible defaults in character-local units.
Explicit CNS values remain authoritative.

The older phase sections below describe historical controls, which are
superseded by this table.

## Prerequisites (Windows)

1. Git for Windows and VS Code.
2. Visual Studio 2022 Build Tools: **Desktop development with C++**, MSVC x64/x86 tools, Windows 10 or 11 SDK, and C++ CMake tools (or standalone CMake 3.31+ on PATH). Full Visual Studio IDE is not necessary.
3. Rust via [rustup](https://rust-lang.org/tools/install/) using the x64 MSVC toolchain. The project pins Rust 1.93.0. Rustup downloads the pinned compiler when entering the project.
4. Restart VS Code after installing tools. Accept the recommended rust-analyzer and Microsoft C/C++ extensions for editing and native Windows debugging. Open the new project folder, not the KOFM content folder or reconstructed reference repo.

In a fresh PowerShell terminal:

    git --version
    rustc --version
    cargo --version
    cmake --version
    rustup target add x86_64-pc-windows-msvc

If CMake isn't on PATH, install standalone CMake and enable its PATH option, or use a Developer PowerShell for VS 2022. The first Cargo build compiles SDL3 from bundled source. It downloads dependencies once and may take several minutes.

## Start developing

    cargo test --locked --target x86_64-pc-windows-msvc
    cargo run --locked --target x86_64-pc-windows-msvc

Pass a local content root explicitly while debugging, including quotes if spaces:

    cargo run --locked --target x86_64-pc-windows-msvc -- --content-root "C:\Your\KOFM Selected Roster"

The first run defaults to the EXE's own directory (which is the Cargo target directory during development). Missing content is expected and safe. The same diagnostic runs with no usable content. With a valid motif and select manifest, the match hub opens automatically. Use --studio to open the content studio. To force diagnostics, pass --diagnostic.

VS Code: Ctrl+Shift+B builds the debug executable; F5 offers two launch configurations (plain diagnostic or local content folder); Terminal > Run Task includes tests, lint, format, and verified release packaging.

Controls: arrow keys or D-pad/left stick move the original marker. Space/Start pauses, N or gamepad South steps one tick when paused, R/Back resets. F11 switches borderless fullscreen; left clicks move the marker inside the arena only in windowed mode. Esc closes. Use --software if the default renderer has problems. All demo input updates simulation only at a discrete tick.

## Release one Windows EXE

From the repo root, run:

    powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-release.ps1

The process-scoped execution policy applies to this invocation only. The script builds the pinned Windows target and checks PE architecture, audits static/native import dependencies with MSVC dumpbin, copies the engine into an empty temporary fixture, runs headless + software dummy video smoke tests, then writes **dist/CustomEngine.exe**. It prints its SHA-256 hash. A successful script is a prerequisite for a usable release.

Copy only that EXE into your existing KOFM root next to mugen.exe; nothing else needs to be distributed for this phase if the release gate passes. Do not overwrite the original executable. Launch it by double-clicking or:

    .\CustomEngine.exe

The output window opens the match hub when the motif can be loaded; otherwise it shows diagnostics. It is not a finished title menu or fighter runtime. The console is intentionally retained for troubleshooting this development build. Actual GPU rendering, fullscreen switching, input, memory statistics and portable Windows execution still require testing on Windows without SDKs installed. No claim of clean-machine portability is made until verified there.

Read-only inspection / other useful commands:

    .\CustomEngine.exe --inspect
    .\CustomEngine.exe --headless-ticks 600
    .\CustomEngine.exe --software
    .\CustomEngine.exe --version
    .\CustomEngine.exe --licenses

Logs: %LOCALAPPDATA%\CustomEngine\logs\latest.log; Linux fallback uses XDG_STATE_HOME or ~/.local/state. The default log records lifecycle/errors, not every frame; latest.log is replaced each desktop run. The engine does not modify the legacy game directory. --inspect and --headless-ticks create no engine files.

## Quality checks

    cargo fmt --all -- --check
    cargo clippy --locked --all-targets --target x86_64-pc-windows-msvc -- -D warnings
    cargo test --locked --target x86_64-pc-windows-msvc

A GitHub Actions workflow builds this release on Windows, tests it and publishes the single EXE inside the build artifact (GitHub may wrap artifacts in ZIP files). It runs only after committing/pushing to a repository; no repository is created or pushed by the supplied patch.

Linux headless/test environments with C compiler and CMake can use:
`cargo test --locked --no-default-features` or `cargo test --locked --features linux-console`. The latter builds SDL without requiring X11/Wayland development packages. Windows remains the intended release platform. Developer-only headless builds are not distributable desktop releases.

See docs/PHASE2A-TESTS.md, docs/PHASE1-TESTS.md and docs/third-party-notices.txt. Phase 2A implements the first content indexing and preview slice; the remaining importers and release validation are pending.

## Phase 2A — Content studio

Run with the actual KOFM directory containing data/mugen.cfg, not the source
repository. This reads your locally authorized files; never copy game assets
into the engine repository or distribute them with the engine.

    cargo run --locked --target x86_64-pc-windows-msvc -- --content-root "D:\Your KOFM folder" --inventory
    cargo run --locked --target x86_64-pc-windows-msvc -- --content-root "D:\Your KOFM folder"

The inventory lists the motif, count of named/empty/unlisted roster cells,
resolved/unresolved character/stage definitions and screenpack sprite count.
The studio (pass --studio) shows actual imported SFF 2.00/2.01 previews (indexed 8-bit PNG,
raw and RLE8; linked records and palettes). Use Tab to switch artwork/roster/
stage tabs, Up/Down to navigate, Page Up/Down to scroll, and F11 for fullscreen.
Click tabs or rows in windowed mode only. Gamepad D-pad and right shoulder
also browse. The unrelated Phase 1 diagnostic is available using --diagnostic.

Memory: text files capped at 4 MiB each; sprite archive at 32 MiB; max sprite
8192 per side and 4 Mi pixels, with one decoded preview and one GPU texture.
Only manifest paths are checked; character/stage sprite and sound archives
are not opened. Legacy PNG decoding uses SDL 3.4 for trusted local assets
with header, dimensions and chunk bounds/allowlist checks, not a hardened
sandbox for malicious third-party files. Unsupported assets are reported.
Full cache/async worker, SFF v1, LZ5/RLE5, AIR, fonts, audio, actual menu
composition, fights and stage backgrounds are pending.


## Phase 2B — Original match hub (v0.2.1)

    cargo run --locked --target x86_64-pc-windows-msvc -- --content-root "D:\Your KOFM folder"
    cargo run --locked --target x86_64-pc-windows-msvc -- --content-root "D:\Your KOFM folder" --studio
    cargo run --locked --target x86_64-pc-windows-msvc -- --content-root "D:\Your KOFM folder" --title --software --smoke-frames 8

A distinct game frontend reads local TitleBG layer definitions and AIR actions,
then draws the engine's own interface over the background. Basic normal and
animation layers, tile scrolling, sprite axes, alpha/additive approximation,
looping, held/blank frames and flips are implemented. Parallax is temporarily
rendered as flat scrolling. There is no BG controller evaluation or precise
legacy blend/transparency emulation. Only Phase 2A SFF preview formats work;
the title layers in the supplied motif reference these formats.

Match Setup selects two available character definitions, then an available
stage, then displays a non-playable matchup preview. The original roster slot
order is preserved, including explicit empty, stale/unresolved, and unlisted
cells. No game files are removed or edited. The engine does not load fighter
sprites, portraits or evaluate fighter/stage scripts in this mode. Asset
Studio returns to the hub when closed. Options toggle background animation
and menu cues for the current session. Keyboard arrows, Enter, Escape,
gamepad D-pad/South/East and windowed mouse clicks are supported.

The title caches up to 32 MiB of RGBA textures (and 96 entries), evicts least
recently used previews before upload, and bounds each scene to 1024 sprite
copies per frame. The original bounded encoded archive and temporary CPU
decode buffers are additional memory; this is not a process-wide RAM limit.
Menu SND cues support bounded mono/stereo PCM 8/16-bit WAV, independently
resampled to stereo 48 kHz, with a single non-overlapping playback stream.
No music streaming or legacy FNT support yet: the interface uses original
bitmap headings and SDL debug labels. No SFF1/RLE5/LZ5, character previews,
full stage rendering, team order selection, or playable combat yet.

See docs/PHASE2B-TESTS.md for the new validation checklist. --smoke-frames
without --title continues to test the Phase 2A studio for backwards compatibility.


## Phase 2C — Lazy artwork and display names (v0.2.2)

The roster and match review now request actual small/large portrait sprites
(9000,0 and 9000,1, falling back to the other portrait or a static idle frame).
A stage panel shows a representative local background sprite, not a complete
composited stage. Display names come from each selected definition's Info
section. Stale, empty and unlisted slots remain disabled. No character
script is evaluated and no roster entry is altered.

The seekable sprite reader supports SFF V1 indexed PCX, linked images and
shared 256-color palettes, plus SFF V2 indexed raw/RLE8/RLE5/LZ5, indexed
PNG and RGB/RGBA raw or PNG. Indexed RLE5/LZ5 also extend the existing
SFF V2 Asset Studio. RLE5 and truecolor need real-world compatibility
validation beyond original fixtures. The V1 reader is used by the preview
path, not yet the complete screenpack renderer. Palette selections and
external ACT overrides are not implemented yet.

Preview work is isolated in one background worker, with at most six pending
jobs and two main-thread uploads per rendered frame. It seeks into only the
requested file's directory, chosen sprite payload and palette; an entire
character sprite archive is never copied into RAM. The texture cache for
these previews is separately capped at 8 MiB and 256 entries, additional to
the existing 32 MiB title cache. Temporary encoded/decoded memory and native
renderer overhead are separate. The 8192-pixel per-side limit still keeps
the 4 Mi-pixel area cap. A selected unavailable image produces a placeholder
and a log message; it does not prevent a present character definition from
being confirmed.

Legacy FNT, exact parallax/blends, animated fighter portraits, full stage
composition, BGM, team lineup/order and combat remain pending. See
docs/PHASE2C-TESTS.md.

## Phase 2D.1 — Preview loading performance (v0.2.3)

The original selection UI is unchanged. Preview loading now uses a bounded
priority scheduler, a small configurable worker pool, shared SFF indexes,
direct indexed-pixel thumbnail sampling and a disposable, versioned disk
cache. The title warms the first roster page in the background by default.
Selected fighters and the highlighted character/stage take priority over
visible thumbnails and one adjacent roster page. Obsolete queued requests
are dropped; in-flight work is cooperatively cancelled between loading
steps and stale results are discarded. A decoder already running is not
forcibly interrupted.

The engine writes only into its own state directory, e.g.
`%LOCALAPPDATA%\CustomEngine\cache\previews-v1` on Windows. Entries are
keyed by sprite type/size and manifest, archive and optional AIR paths,
sizes and modification times; a change preserving both size and timestamp
can require clearing the cache. The disk allowance is 128 MiB per cache
directory (best-effort pruning), archive-index estimate is 16 MiB, and the
previous 8 MiB/256-entry preview GPU cap remains separate from the title's
32 MiB cap. Worker count and bounded completion queue limit concurrent
decodes, not total process RAM. Neither original content files nor the
single-EXE packaging requirements change.

Optional PowerShell environment settings for tuning or comparison:

```powershell
$env:CUSTOM_ENGINE_PREVIEW_WORKERS = "4"    # 1–4, default 1–2 based on CPU
$env:CUSTOM_ENGINE_PREVIEW_CACHE = "off"   # skip disk reads/writes
$env:CUSTOM_ENGINE_PREVIEW_WARMUP = "off"  # skip title-screen warming
```

Unset each variable to restore defaults. Logs emit cumulative completed,
failed, cancelled, disk/index hits, queue and active counts, average
milliseconds per job and estimated cache usage. Windows process private
bytes and working set are sampled separately. A real-roster benchmark on
the user's machine remains necessary. Full stage composition is Phase
2D.2; this build still displays representative stage artwork.

## Phase 2D.2 — Live stage composition (v0.2.4)

Stage selection and match review now load and compose the selected stage's
background and foreground layers, using actual sprite axes, the initial
camera, local coordinates, tiling, masking, AIR loop/hold frames, velocity,
sinusoidal motion, common blend modes, basic parallax and common BG
controllers. The renderer is independent of SDL; decoding and initial
composition run in the preview worker pool. A dedicated one-frame-in-flight
worker updates animated scenes (60 Hz stage ticks, up to 15 preview frames
per second), while the existing main thread uploads the small RGBA output.
The Background Animation option pauses further animation requests.

Only the highlighted/confirmed stage retains its decoded images; moving to
another stage or screen releases that scene. Decoded stage pixel/palette
data has a 16 MiB per-scene limit, with 128 layers, 256 distinct sprites,
8,192 retained AIR frames and 256 controllers. Stage outputs fit 256x192
pixels and preserve the stage aspect ratio. Active worker jobs, one
in-flight animation, decoder temporaries and native textures can
temporarily use additional memory. Portraits retain the previous disk and
GPU cache strategy. Stages bypass the old single-sprite disk cache.

Missing or unsupported sprites/layers, exceeded budgets and unsupported
controller types are logged and label the scene as partial. If no scene
can be made, a representative sprite is used only as an explicitly labelled
fallback. SFF1 directory reading uses fixed 32-byte subheaders rather than
trusting the advisory subheader-size field, with existing offset/count
validation retained. Both SFF versions preserve the selected sprite axis,
including linked sprites.

The preview compositor is not a complete match renderer: legacy hires,
camera/zoom/parallax projection, position linking, clipping, overlapping
tiles and controller timing are approximations. Advanced extensions,
stage music, combat camera tracking, shadows, reflections and characters
in stages remain future work. No original roster assets are modified or
distributed by the patch. See docs/PHASE2D2-TESTS.md.

## Phase 2D.2 performance follow-up (v0.2.5)

Stage preview animation now targets the menu's 60 Hz frame loop. The
animation worker has one frame in flight and advances the 60 Hz stage clock
using elapsed time when a frame is late. Static leading layers are
flattened once at the fixed preview camera (only if unaffected by
motion/controllers/inherited motion); flat layer horizontal source indices
are reused across scanlines. Animated previews use streaming SDL textures.
The default development build optimizes the engine's hot paths while
retaining debug information.

A dedicated stage I/O/decoding worker warms the first ten stages and two
wraparound neighbors during title/fighter selection. While browsing, the
highlighted stage is highest priority, followed by up to six neighbors in
each direction and the visible page. An urgent uncached stage cooperatively
preempts ongoing neighbor prefetch. The portrait worker pool is independent.

Stage memory is bounded separately from portraits:
- 48 MiB of retained decoded stage image/palette and cached-base data,
  including only animated scenes; static stages retain their texture only.
- 32 stage snapshot entries / 8 MiB of estimated GPU snapshot pixels.
- 64 MiB best-effort disk cache of complete, versioned first frames in
  `CustomEngine/cache/stage-stills-v1`. Metadata of the stage DEF and SFF
  participates in its key. Old single-sprite cache files are never used.
- Scene LRU eviction preserves the stage snapshot; revisiting that stage
  shows the snapshot while decoding the live scene again.
- One stage loader, a two-result stage channel and one animation frame in
  flight bound queued work. Temporary decoders and outstanding scene
  references can exceed the retained-cache estimates.

The existing portrait cache limits and the single-EXE packaging remain
unchanged. `CUSTOM_ENGINE_PREVIEW_CACHE=off` disables both disk caches.
`CUSTOM_ENGINE_PREVIEW_WARMUP=off` disables title-screen warming (fighter
selection and stage browsing still prefetch). The selected stage shows a
loading label only if no usable image is available after 125 ms. Genuine
cold loads and unusually expensive stages may still take longer.

Stage statistics show selection hits/misses, disk stills, cache evictions,
retained CPU/GPU/disk estimates, delivered animation frames per reporting
window and mean worker render time. Window FPS is averaged over the
reporting window, including any time spent on a static/other screen, so use
a stationary animated stage for comparison. This remains a CPU preview
compositor, not the future full-resolution battle renderer.

See docs/PHASE2D2-PERFORMANCE-TESTS.md.

## Phase 2D.3 — Animated character previews (v0.2.6)

The character selection detail panel and the two fighter panels in match
review can now animate a character's AIR action. The default is idle
action 0, independent from combat scripts. The existing 9000,0 grid
thumbnails and 9000,1 large portraits stay in place while a live
preview loads or if the animation is unsupported. The engine does not
try to animate the entire roster grid.

Optional character-local metadata (only edit a DEF yourself if you want
to override the default; the engine remains read-only):

```ini
[CustomEngine Preview]
action = 0
```

Use another existing AIR action number for a dedicated presentation
animation, or `action = -1` to display only the authored static portrait.
The character's AIR offsets, sprite axes, H/V flips, loop point, frame
durations, held and blank frames are honored. The stable bounds across
the complete action prevent automatic zoom/position changes when frames
change. Indexed transparency is preserved, and ordinary additive and
source-alpha AIR blending is approximated with the existing SDL blend
modes. Custom palette/ACT overrides, runtime helpers, explods,
interpolated AIR transforms, CNS/ZSS scripts and combat AI are not yet
executed. A character may therefore appear simpler than its in-match idle
state, or use its static portrait if the requested AIR action is absent,
unsupported or exceeds the preview budget.

Performance:
- The existing 60 Hz menu loop drives each visible animation's AIR
  timeline. A frame's authored duration may be several ticks; a texture
  is updated only when its visual changes, not 60 uploads/sec regardless
  of content.
- One background animation loader reads only the referenced action and
  sprite payloads; it uses the already shared SFF directory cache.
  It prioritizes the highlighted fighter, then selected fighters and
  adjacent valid slots. Confirmed fighters are warmed during stage select.
- At most 6 desired animations, 128 distinct visual frames and 1,024
  timeline frames per animation. Raw decoded sprite data per job is
  limited to 16 MiB. Complete normalized frame pixels are limited to
  4 MiB per animation (max 240x200 canvas; longer animations are
  downscaled automatically) and 24 MiB retained across all characters.
  64 result entries includes static/failed fallbacks. Two result slots,
  one decoder, and decoder temporaries can briefly add memory.
- At most two streaming textures, one per visible character, are active.
  The tiny original static thumbnails and separate stage caches keep
  their earlier budgets. Animated frames are not persisted to disk.
- The Options toggle is now labelled "Menu Animation"; disabling it
  returns fighter previews to static portraits and pauses background
  and stage animation.

See docs/PHASE2D3-TESTS.md for validation.

## Phase 2E — Character palette selection (v0.2.7)

Highlighted fighter stances now honor available legacy ACT and named SFF2
character palettes, and use the first valid pal.defaults slot (or first
available slot). Q/E, gamepad West/North, or the windowed palette buttons
cycle valid slots. A player's choice persists through stage selection and
match review, including independent colors for mirror selections. The
ordinary roster portraits stay authored; the remap is local to the stance
worker. No new dependencies or content files are needed. The complete
legacy combat palette runtime and arbitrary palette effects remain pending.
See docs/PHASE2E-TESTS.md for scope and verification steps.


## Phase 2E performance follow-up (v0.2.8)

One animation per roster slot now serves all palette selections; the indexed
visuals remain one byte per pixel when remappable, and only the current visible
frame is expanded for SDL. Palette switches retain the playback clock and
do not start a new archive job. Mirror matches use separate visible textures.

The 24 MiB retained frame/color budget remains, with up to 256 result entries.
A new 8 MiB / 512-entry reserve stores a small actual idle pose after eviction.
During unfinished loads a warm pose is used when available; otherwise the
preview is empty and marked loading. Authored static portrait fallback is used
only for unavailable/disabled stances. Initial valid slots warm on the title;
neighboring jobs finish if still useful. No added dependencies or asset edits.
Neither a cold load nor a specific Windows refresh rate is guaranteed.

See docs/PHASE2E-PERFORMANCE-TESTS.md for checks and remaining scope.


## Phase 2E palette ownership follow-up (v0.2.9)

Legacy SFF1 archives may put an independently paletted roster portrait before
the fighter's stance. The palette remap now prefers the owner of sprite
(0,0), or the first available group 0 sprite. Linked sprites inherit their
palette owner; unrelated owners stay unchanged. Archives without group 0
retain their earlier first-record fallback. Duplicate color slots from the
DEF stay selectable and are not deduplicated. The v0.2.8 cache and playback
behavior are preserved.

## Phase 3A — Battle renderer workbench (v0.3.0, historical)

From Match Preview, press Enter (or select the confirmation button) to launch
the selected fighters and arena in the same window. This is a live visual
workbench, not a match: idle AIR playback, original sprite axes, stage spawn
positions, local coordinate and literal size scales, selected palettes and
stage foreground ordering are implemented. No CNS/CMD controller execution,
collision, life, attacks, AI, shadows, reflections, HUD, or battle BGM yet.

A/D and left/right move the two visual anchors (or use the D-pad on up to two
controllers). J/L and I/K pan the camera within the configured bounds. Space
pauses, N steps one tick, R resets, F2 shows axes and diagnostics, F11 toggles
fullscreen, and Esc returns to the same match review. Windowed mouse Back and
controller East/Back also return; controller Start pauses.

The first battle reference compositor uses a maximum 320x240 aspect-preserving
framebuffer and nearest-neighbor SDL presentation. Native sprite pixels remain
in memory without portrait downsampling; a GPU sprite path and higher battle
resolution are future subphases. Battle loading and composition run on a single
cancellable worker, avoiding input/render-thread stalls. A complete warmed
stage scene is shared; otherwise a match stage has a 32 MiB decoded-pixel
budget. Each distinct idle asset has a 16 MiB decoded-pixel budget plus palette
tables. Mirror selections share one asset; only playback state and color
choices differ. Camera movement invalidates only the cached static background.
Foreground layers always compose after actors. Asset files remain read only.
See docs/PHASE3A-TESTS.md.


## Phase 3B — Native SDL rendering and automatic camera (v0.3.1)

Battle scenes now submit source-resolution textures and clipped sprite geometry
directly to the SDL renderer. On an accelerated driver (e.g. Direct3D), the
driver draws into the physical presentation surface, rather than first
flattening the stage into 320x240. Stage and actor axes, AIR timing and layer
projection are shared with the CPU reference. The GPU path supports normal,
additive, arbitrary AS and subtractive blending, tiling, clipping and
row-strip parallax. Backend rounding can differ slightly from the reference.

A 96 MiB estimated RGBA texture cache / 1024 entry limit and a 16,384-quad
per-frame limit bound this path. Indexed sprites expand only when creating the
native texture; subsequent draws reuse it. Selected palette, source bitmap,
mask and blend define cache identity. Assets and textures are released on exit.
An unsupported driver's blend operation, upload or geometry budget falls back
to the CPU reference for that battle, with the reason logged. F4 toggles the
render paths (and can retry native). No new dependencies or DLLs.

The auto camera tracks both horizontal axes within authored camera bounds and
screen margins; movement is restricted to a reachable shared view. Zoom uses
authored zoomin/zoomout limits (fixed at startzoom when absent). F3 toggles
manual diagnostic pan; J/L and I/K pan only in manual mode. PageUp/Down request
more/less zoom. Downward pan is limited to the initial authored floor; auto
camera Y stays at the start value. Manual mode can deliberately move fighters
out of frame. This is not the full MUGEN camera/physics/zoom implementation.
The test-scene viewport now leaves space for the header/footer instead of
obscuring the stage floor.

The worker loads assets once and hands ownership to the UI. The same UI
thread advances a fixed 60 Hz simulation clock and submits the draw commands.
Battle frame pacing uses SDL's precise delay; F2 and latest.log report draw
rate, dropped simulation ticks and CPU submission time, not measured GPU
execution time. Real Windows hardware and large-stage frame rates still need
testing. See docs/PHASE3B-TESTS.md.


## Phase 3C — Battle audio (v0.3.2)

The workbench now streams the selected stage's [Music] bgmusic (MP3, OGG
Vorbis, WAV/PCM/ADPCM, FLAC; mono or stereo), including stage volume and
loop settings. It resolves paths within the installation only, including
safe relative paths such as ../sound/music.mp3. Missing/unsupported files
are logged without stopping the visual scene. Audio uses the native device
via SDL's conversion stream; the mixer runs at 48 kHz stereo on a dedicated
worker with a 60 ms input queue limit. The separate SND loader reads only
headers until a cue is requested. A 24 MiB/256-entry decoded clip cache
shares mirror-match data and pins live samples; up to 32 explicit plus 16 automatic channels per side,
30 seconds per clip. Music is packet-decoded rather than loaded as a whole.
The SND loader and mixer are torn down on leaving the workbench.

Historical Phase 3C diagnostic controls (removed from the current battle UI): F5/F6 audition the next actual cue in each
fighter's SND bank; F7 stops both sides' channels; -/= adjusts battle music,
comma/period adjusts battle effects. F2 shows current audio status. Space
pauses/resumes audio and visual ticks; R resets cues and restarts BGM.
Options provides independent session-only battle music/effects volume;
menu cues are unchanged. Music and sound volumes are not persisted yet.

As of 0.4.23 the battle runtime also sends authored PlaySnd, StopSnd, and HitDef hit/guard cues to this mixer, with the selected fight.def common.snd. Stage DEF music only;
select.def music overrides and menu BGM remain future work. Compressed loop
seek accuracy depends on codec; driver and hardware output latency vary.
Symphonia is a statically linked Rust dependency; no codec DLLs needed.
See docs/PHASE3C-TESTS.md and --licenses.


## Phase 4A — Read-only character script front end (v0.4.0)

The battle asset worker now reads the selected fighters' [Files] cns, cmd,
st, stN and stcommon dependencies, even when the plain text is named .zip,
.bmp, .gif or has no extension. Files are resolved within the installation
(character folder, root, data fallback), using exact/case-insensitive lookup
and root-contained relative paths. An explicitly listed common-state file
can reside in data/. Unlisted common defaults are not automatically injected.
A duplicate physical path referenced by multiple roles is parsed once.
A mirror match shares one immutable script package.

A compact source-backed representation retains section and property order,
case-sensitive values, repeated keys and trigger groups, signed state IDs,
duplicate state blocks, source line numbers, command defaults/remaps,
raw expressions, and unsupported properties. The number in a [State ...]
controller label is not treated as the owning Statedef ID. Duplicate state
resolution and special-state execution precedence are **not** decided yet.
Command syntax recognizes directions/buttons, simultaneous chords and the
common hold/release/strict/directional modifiers, including authored zero
timing; it does not match input history or run AI. Non-UTF-8 files retain
distinct byte values rather than guessing a codepage. UTF-8, BOM UTF-16 and
legacy text are accepted; real binary archives are rejected. Irregular
recognizable state headers may be recovered with a diagnostic and a recovery
flag. Unknown sections/lines remain inspectable, not executable.

Limits: 8 MiB raw per script file, 24 MiB retained decoded script text and
300,000 section/line records per distinct character; up to 128 unique
script files and 512 declared roles considered. Metadata and transient
decode allocations are additional; these are not total process memory caps.
Only selected fighters load at battle entry, on the existing cancellable
loader. Scripts are released with battle assets. Missing references or
malformed script files are logged but do not prevent the visual workbench
from running. No new dependencies, DLLs, or changes to installed content.

Read-only CLI audit of unique installed roster characters (stale slots
skipped; one character package at a time):

    cargo run --locked --target x86_64-pc-windows-msvc -- --content-root "D:\Your KOFM folder" --script-audit

Detailed inspection of one character, pass the DEF path relative to the
content root (including chars/):

    cargo run --locked --target x86_64-pc-windows-msvc -- --content-root "D:\Your KOFM folder" --character-scripts "chars\Your Character\Your Character.def"

Audit output counts files, states, controllers, duplicate definitions,
commands, syntax issues and diagnostics; it does not certify gameplay
compatibility. Normal match-entry logs include script summaries. See
docs/PHASE4A-TESTS.md.


## Phase 4B — Compiled trigger expressions (v0.4.1)

The selected character's controller trigger rows compile once on the battle
asset worker into a bounded expression node arena. Exact duplicate trigger
text shares one program per character; mirrors share the immutable package
and IR. Triggerall rows, repeated numbered rows and numeric group order are
retained. Compilation is tolerant of missing gameplay query adapters, but
malformed syntax is diagnosed with a source path, line, byte position and
excerpt. A controller with any uncompiled trigger is blocked by the test
evaluator. The full roster is compiled only by an explicit, read-only audit
(one character at a time).

Supported expression syntax includes integer/float/string literals, operator
precedence, arithmetic, comparisons, open/closed intervals, logical and
bitwise operators, variable assignment, math calls, conditionals, animation
time and time-modulo tests, command comparisons, hit attributes, projectile
ID/time forms, and nested entity redirections. Runtime-dependent queries
are dispatched through a typed Context interface; an unavailable query or
entity is an explicit failure, not an invented value. The variable bank has
60 integer, 40 float, five integer-system and five float-system slots per
entity. Constant metadata is read from numeric cns rows (including vector
components); no defaults or scaling are invented. Random uses an explicit
replayable seed and returns 0..999.

Evaluation policies in this development slice: i32 wrapping arithmetic and
integer division, f64 for floats, exact string equality, short-circuit AND/OR,
eager IfElse and lazy Cond, assignment above logical operators, triggerall
AND / numbered groups AND / groups OR in numeric order. Interval syntax is
limited to equality and inequality comparisons. Legacy engine-specific
numeric rounding, missing-entity behavior, query results, timing, group
gaps and precedence edge cases still require compatibility validation.
Controller parameters are not yet compiled by their controller-specific
schemas; no state controllers, AI or real battle-side script execution.
The provided console evaluator uses a synthetic two-entity context, not
actual fighter state.

Memory limits: 16 KiB expression source, 2,048 tokens/nodes, 96 nested
levels, 16 call arguments, up to 40,000 unique raw-trigger entries,
320,000 retained nodes, 24 MiB estimated IR allocations and 4,096 numeric
constant keys per character. Source text, controller indexing and temporary
allocations are additional, not total process caps. Evaluation has a per-
expression step limit and shared per-controller group step budget. Unknown
command atoms from Phase 4A now show their exact token excerpt in logs.

F2 shows each side's state and compiled/total trigger counts and NOT RUN.
The expression log reports syntax, budget and absent-group diagnostics. The
detailed audit also lists runtime adapter names for prioritizing Phase 4C.

    cargo run --locked --target x86_64-pc-windows-msvc -- --expression-audit --content-root "D:\Your KOFM folder"

    cargo run --locked --target x86_64-pc-windows-msvc -- --character-expressions "chars\Your Character\Your Character.def" --content-root "D:\Your KOFM folder"

    cargo run --locked --target x86_64-pc-windows-msvc -- --eval-expr "time = 12 && enemynear,life = 750"

No new dependencies, DLLs or changes to the user's content. See
docs/PHASE4B-TESTS.md.

## Phase 4C — Tick-based CMD recognition (v0.4.2)

The battle loader compiles authored command definitions once into a bounded
command bank. Each player has independent press/hold/release and charge
tracking, motion prefixes and per-name command buffers; mirrors share
definitions, not mutable state. Duplicate names are alternate definitions,
case-sensitive, and extend a common buffer. Fixed simulation ticks consume
physical input before advancing the visual workbench. No state controllers
or AI execute yet.

Temporary workbench bindings (physical keys):

| Logical input | P1 | P2 (numpad or number row) | Gamepad |
|---|---|---|---|
| Directions | WASD | Arrows | D-pad / left stick |
| a / b / c | Z / X / C | 1 / 2 / 3 | South / East / RB |
| x / y / z | V / B / G | 4 / 5 / 6 | West / North / LB |
| s | F | 0 | Left stick click |
| d / w / m | T / Y / H | 7 / 8 / 9 | LT / RT / right stick click |

F8 toggles live CMD debugging, showing each player's relative direction,
buttons, active names and last recognized names (plus tick-stamped log
entries). F2 remains the script/render overlay; all prior keyboard camera,
pause, frame-step, reset, audio and renderer controls remain. Controller
Back leaves the workbench; Start pauses; East is now an attack button in
the workbench only. Input bindings are provisional: authored mugen.cfg
bindings and binding customization are not imported yet.

Stable first-two attached gamepad slots, opposite keyboard direction
cancellation, analog dead zone, short digital attack-button press latching,
and focus/disconnect buffer reset are implemented. Input is sampled at
simulation ticks, not high-resolution within-tick raw-event replay.
Very short direction movements can be missed between samples; multiple
digital taps between ticks collapse to one pending press. Paused stepping
uses currently held inputs. Changes on facing reversal do not synthesize
direction tap/release edges; pending motion prefixes clear on crossing.

Recognized CMD constructs: exact and family directions, taps, / holds,
~ releases/charge durations, + chords, > strict successor, authored
defaults and overrides, and supported per-file button remapping. Examples:
D,DF,F,a; ~D,F,a; ~30$B,F,a; /F,x; a+b. A direction-release-to-direction
or direction-to-button transition can complete in one tick; a repeated
tap cannot reuse its edge. Chords require all held/pressed members down
with at least one of the pressed members newly pressed. A strict successor
rejects intervening input changes. Timing convention is inclusive elapsed
ticks from first matching step to last; defaults 15/1, zero time allows
same-tick sequences only, zero buffer is normalized to one current tick.
A hold-only final step refreshes its buffer while held. The recognizer
retains the latest eligible prefix per step, not an exhaustive history
search. These rules are development policies, not yet verified for every
legacy MUGEN timing/overlap/charge/strict/remap edge case. Unsupported and
contradictory definitions are diagnosed instead of treated as matching.

Limits: 4,096 patterns, 32,768 total steps, at most 256 steps and 16 atoms
per chord (parser limits), 512 bytes per name, 64 retained diagnostics.
No per-tick heap allocation within command matching; debug text and log
formatting are separate. Durations and expiry counters do not allocate
history proportional to authored command time.

Read-only reports and deterministic traces:

    cargo run --locked --target x86_64-pc-windows-msvc -- --content-root "D:\Your KOFM folder" --command-audit

    cargo run --locked --target x86_64-pc-windows-msvc -- --content-root "D:\Your KOFM folder" --character-commands "chars\Your Character\Your Character.def"

    cargo run --locked --target x86_64-pc-windows-msvc -- --content-root "D:\Your KOFM folder" --command-trace "chars\Your Character\Your Character.def" "D*3,DF*2,F+a,N*10"

Trace inputs use right-facing relative directions (N for neutral), optional
tick counts, and + chords. They are synthetic command inputs, not moves.
No dependencies or external runtime DLLs added. See docs/PHASE4C-TESTS.md.


### Phase 4C compatibility correction (v0.4.3)

Recognize a valid single-letter button remap followed by whitespace and a
lone trailing dash, such as `s = s                         -`. This narrow
recovery addresses malformed legacy separators found in supplied CMD files.
Other invalid values remain unsupported and block only definitions referencing
that authored button in the same file. Later assignments override earlier
ones. Recovery/invalid row counts are separate from failed command definition
counts. No source files are modified. Re-run the command audit to check
coverage; contradictory AI-only sequences still require separate compatibility
work.

## Phase 4D — Opt-in live state lab (v0.4.4, historical; see 4E1 below)

The visual workbench still starts in its previous idle/manual-motion mode.
Enter Match Preview, press Enter to open the workbench, then **F9** to reset
and enable the live, 60 Hz state lab. F9 again restores the visual workbench;
R resets the selected mode. F8 enables the command overlay and transition
logging; F2 shows diagnostic information. Space pauses and N steps one tick.
Release attack keys and sample neutral input after each reset. Try Z/X/C
or V/B/G for P1, and 1–6 for P2, along with the existing movement controls.

- Both players have independent live state numbers, previous state, state
  time, control, authored animation/time, type/movetype/physics, variables,
  position, velocity and deterministic random streams. Mirror matches
  share immutable trigger/parameter/action plans and sprite artwork.
- Initial entry is StateDef 0 (stand-in for the unimplemented round/intro
  logic). Supported entry fields: type, movetype, physics, anim, ctrl,
  velset. Positive duplicate IDs choose the first physical definition
  in importer order (CNS, CMD, ST, numbered ST, common); this provisional
  precedence needs compatibility testing. Negative blocks -3/-2/-1 run
  in that order, source order within a block; a negative state transition
  ends the remaining negative passes. The resulting positive state can
  run that tick. A positive transition ends the old controller list;
  its new state begins executing on the following tick.
- Supported controllers: ChangeState (value, ctrl, anim), ChangeAnim
  (value, elem), CtrlSet, VarSet/VarAdd (v/fv or explicit variable bank),
  VelSet/VelAdd, PosSet/PosAdd, StateTypeSet, Null. Trigger assignments
  on supported controllers work. Persistent=0 runs once per positive
  state entry (negative blocks once per lab reset); persistent=N is a
  tick cooldown. Malformed parameters, unavailable queries, unknown
  state/action targets and unsupported controller types do not invent
  results. Unsupported controller types are skipped before evaluating
  their triggers.
- Command queries read the independent Phase 4C command buffers; variables,
  constants, time, AIR element timing, axis positions, opponent axis
  distance and selected two-root entity queries use live data. RoundState=2,
  RoundNo=1 and AILevel=0 are deliberate lab values. Missing entities and
  hit results are empty; no AI autocommand injection. Other context queries
  fail closed. AIR loops/holds and element timing are provisional.
- Artwork for common and authored literal actions is loaded on the
  cancellable battle loader; a shared indexed sprite can be reused across
  actions. Up to 96 attempted actions / 512 decode attempts and 16 MiB
  extra decoded pixels per unique fighter, 100,000 metadata frames,
  and 8 MiB compiled controller parameter budget. Unsupported/missing or
  over-budget action artwork displays an explicit IDLE FALLBACK notice;
  intentional blank AIR frames stay blank. No disk writes to roster.
- Bounds: 2,048 controller visits and 65,536 expression-node visits per
  player per tick, 32 retained runtime warnings per match. A budget
  limit is logged, not silently interpreted as complete execution.
  F8/F2 logs transitions, first errors and periodic STATE counters.
  All positions and velocities are bounded. PosAdd x and Vel x are
  facing-relative; motion is axis-only, with stage horizontal constraints.

This is not a full fight. No attack hit detection, collision boxes, damage,
hit pause, projectile/helper/Explod execution, gameplay sound controllers,
intro/round handling, gravity/landing, player push, full state ownership,
or AI yet. Physics is stored as state metadata, not simulated; actual
movement comes only from supported controllers. Characters that rely on
unsupported triggers/controllers or custom initialization may not move or
may get stuck. Do not modify installed characters to accommodate this lab.
Phase 4E will build on it rather than treating this subset as compatibility
certification.


## Phase 4E — Movement and AIR collision geometry (v0.4.5, historical; see 4E1 below)

Enter a battle workbench and press F9 to enable the live state lab. Use WASD
(P1) and the arrow keys (P2); the characters' own CMD and CNS determine which
states actually run. F8 logs commands and state transitions. F10 toggles an
AIR collision overlay (red Clsn1 attack, green Clsn2 hurt); it reports box
counts and whether each attack geometry touches opposing hurt geometry.
Neither overlap nor a visible red rectangle applies a hit or damage.
Space pauses, N steps, R resets, F3 toggles manual camera, F4 toggles the CPU
reference renderer; F9 returns to the idle-only visual workbench.

- Physics S/C integrates authored velocity and then applies the matching
  Movement friction and threshold; physics A integrates velocity and then
  applies Movement yaccel. A descending crossing of the floor (Y=0) in
  physics A enters the authored StateDef 52 once; that state's controllers
  run on the next tick. A missing/invalid landing state logs a warning and
  stops automatic gravity instead of fabricating a state. Physics N leaves
  motion to the scripts, including custom landing/gravity behavior.
  Missing numeric constants have bounded provisional defaults. S/C does
  not forcibly erase a scripted Y offset.
- VelMul, Gravity, Turn and PlayerPush are supported. Gravity explicitly
  adds yaccel even in physics A. Turn preserves world horizontal momentum.
  Controllable idle grounded fighters automatically face their opposing
  axis at the end of the tick unless explicitly turned. PlayerPush defaults
  to enabled each tick. Both grounded root fighters use authored Size
  ground.front/ground.back widths, converted to stage units; push is
  symmetric and redistributes separation at stage/camera bounds. They may
  cross while airborne. This is not complete MUGEN push behavior: no air
  push, Width controller, NoAutoTurn flag, helper push, or full camera rules.
  P2BodyDist X uses the two directional widths and signed nonnegative
  separation (zero inside); P2BodyDist Y uses the axis separation.
- AIR Clsn1Default/Clsn2Default carry forward; Clsn1/Clsn2 override one
  frame, including explicit zero. Rectangles are normalized, relative to
  the actor axis (not sprite offset), transformed by facing, frame H/V
  flips, localcoord and visual size scale. This is provisional geometry
  rather than a verified match to every legacy collision convention.
  Default lists are shared without copying per frame. At most 64
  rectangles per kind declaration and 131,072 declared slots per AIR
  parse; malformed or over-budget declarations do not invent geometry.
- Focus loss clears commands and charges; a missing or inactive buffer
  now acts as neutral input instead of generating repeated evaluation
  errors. No non-human commands are injected and AILevel remains zero.
- F9 still opts into script execution. Other controllers and queries
  remain unsupported, including HitDef, damage, guard/hitstun, hitpause,
  helpers, gameplay sound, projectiles, round state management and AI.
  The existing bounded action artwork cache can still show IDLE FALLBACK
  on uncached actions; F10 shows the actual AIR boxes regardless. Vertical
  camera-follow and complete stage/character physics parity are pending.

The next milestone is concrete combat contact and hit reactions, not
claiming compatibility based on the presence of collision boxes.

## Phase 4E1 — Native movement and state scheduling compatibility (v0.4.6)

The live workbench still starts in the visual mode; press F9 to opt in. F2
or F8 shows live state diagnostics; both overlays are hidden by default.
F10 remains geometry-only. The engine selects authored common states 20
(walk), 40 (jump), 45 (air jump), 10 (crouch), 12 (stand), and 0 (brake)
when the actor permits them; the character defines velocity and animation.
No forced movement fallback if a state is absent. Supported movement
AssertSpecial flags can disable these native actions. No fake AI inputs.

All three negative blocks run independently in order. A ChangeState ends
that block's remaining controllers, but not later blocks. The destination
StateDef is initialized before executing that positive state's controllers.
Positive transitions chain in the same tick, up to 64 script transitions
within the existing per-tick work budget. Landing in automatic A physics
executes StateDef 52 on the crossing tick; custom physics N and state 105
remain script-owned. The rendered AIR frame and collision geometry use the
same evaluated tick. Added selected scalar/vector velocity aliases,
AnimElemNo, entry facep2/poweradd and two-root identity/team queries.

Cadio and Infernox local movement regression: walk forward and backward,
crouch/release, jump and return to ground. Infernox's idle restoration
depends on an intro-created helper (not implemented); movement may leave
its previous animation visible on returning to StateDef 0. No changes
to authored scripts. F9 remains a diagnostic, not a functional match.

See [compatibility notes](docs/COMPATIBILITY.md) for both references, test
scope and remaining barriers. The next priority is round/intro execution,
helper lifecycle and state ownership; hit resolution follows after this
foundation is stable.

## Phase 4E2 — Palette-conditioned idle restoration (v0.4.7)

The F9 lab now performs one bounded, time-zero pass through authored
StateDef 5900/5901 initialization before entering StateDef 0. It retains
configuration variables (including VarRangeSet), uses the selected PalNo,
and stops at the exit to intro or another state. This is **not** a full
round, intro or helper runtime. A configuration chain that does not exit
within the pass is diagnosed. R resets the same selected palette.

StateDef defaults now match legacy standing/idle/no-physics rules when
type/movetype/physics are omitted; explicit U still retains the old field.
The AIR reader retains a valid numeric duration when a duplicate action
header has accidentally been appended to that frame's duration, as in
the supplied Orochi-HY AIR. The source remains unchanged.

If a StateDef 0 ChangeAnim condition refers to variables, the background
preview worker may run a narrow metadata-only configuration probe with
the DEF's default palette. The result is a stance hint, not full gameplay.
Explicit preview actions still win, and uncertain probes fall back to
existing hints. Menu portraits currently share one stance per fighter;
only the F9 live match resolves animation separately for each selected
palette.

Local regression: Orochi-HY uses action 1 on palettes 1–6 and action 0
on palettes 7–12, as authored in 06_Config.txt. Tests cover palettes 1,
4, 7 and 12, movement, normal attack entry and return, and decoding
all frames of the corrected action 1. Combat/effects are still incomplete.


## Phase 4E3 — AIR loop boundary timing (v0.4.8)

The live script clock reports the finite action end once per cycle
before wrapping. AnimElem and AnimElemTime now agree with AnimTime
at that boundary; rendering still wraps to the authored LoopStart
sprite on schedule. This prevents time-zero launch controllers on
the loop-start element from executing repeatedly and trapping
fighters in scripted movement such as backdashes.

The Orochi-HY local regression now enters StateDef 105 through the
actual double-back CMD input on both mirrored fighters, waits for
authored StateDef 106 landing and checks return to the selected
palette's idle with neutral vertical position and control restored.
No character-specific override, automatic forced landing, or content
edit is used. The full round and combat runtime remains pending.

## Phase 4F1 — Scripted first-round start (v0.4.9)

F12 opens the first-round lab (or starts it again); R resets the current
lab mode and F9 returns to the existing immediate-movement lab. F2 shows
the round state, phase clock, state number, animation and Ctrl for both
roots. Space pauses; N steps exactly one simulation tick.

The loader reads the active motif's [Files] fight definition and its
[Round] start.waittime, intro.time and ctrl.time, with bounded defaults
30/70/30 if unavailable. The round runs StateDef 5900 and authored follow-up
states over real ticks, rather than performing the immediate-mode
time-zero configuration probe. Both players' reasserted intro flags hold
the shared announcement clock. The stage spawn positions/facings are
restored at the fight call; RoundState becomes 2 before control release
after ctrl.time (MUGEN rather than IKEMEN's delayed RoundState 2).
No new asset budget or library dependency.

This is a first-round lifecycle diagnostic, not a rendered fight.def
announcement, full round simulator, or helper/effect runtime. There is
no KO, timer expiry, later-round or team progression. Native movement
waits for ACTIVE; authored scripts still have their own Ctrl/command
semantics. If an intro depends on helpers or other unsupported
controllers it may remain in INTRO. A long hold is diagnosed rather than
silently skipping it. Use F9 for movement testing in that case.


## Phase 4F1 hotfix — Camera and helper-dependent idle (v0.4.10)

- Camera follows projected world axes, never writes into live positions.
  Authored horizontal tension creates a dead zone; floor tension and
  vertical follow control upward framing. The live physics stage reach
  and maximum screen gap are independent of F3 manual camera and zoom.
  At maximum separation, only outward displacement is trimmed.
- Root ScreenBound and independent movecamera X/Y are evaluated each tick
  (omitted values default false inside the controller). Screen-bound
  constraints use stage axes and static screen reach at maximum zoom-out;
  per-character Width edge extents and version-specific offstage rules
  remain pending. Advanced vertical tension, zoom delay and helper-driven
  camera targets remain unimplemented.
- When a root returns to state 0 without an explicit animation, and its
  idle ChangeAnim fails specifically because a helper is unavailable,
  recover the already selected stance once. Explicit ChangeAnim and
  StateDef anim (including -1) retain priority. This is a workbench
  compatibility fallback, not execution of helper state or variables;
  unresolved helper diagnostics remain visible.
- Test F9 and F12 with Infernox and Orochi-HY. Walk apart, stop, jump,
  backdash, toggle F3 and return to automatic view. The idle opponent's
  world axis should stay fixed unless a legitimate push/script moves it;
  Infernox should restore its idle animation after intro and locomotion.


## Phase 4F1 artwork hotfix (v0.4.11)

Preload authored StateDef anim, ChangeAnim and ChangeState anim alternatives from compiled value expressions, including conditional result branches. Common attacks and their variants receive priority without increasing the startup budget. For actions not preloaded, request current AIR sprites and up to 12 upcoming ticks from a cancellable background worker, with replaceable 32-ID queue, 24 MiB/256-sprite LRU per unique fighter, and stable bitmap texture identities. Mirror matches share the raw artwork. The current frame can render independently of whether every frame was preloaded; authored blanks remain blank. F2 reports ART LOADING or ART MISSING if artwork is unavailable. Initial frames of cold, dynamically resolved actions may still be missed while decoding; the simulation never waits for art.

## Phase 4F1 dodge and short-hop compatibility (v0.4.12)

First-occurrence CNS/CMD scalar parameters and immediate held-command release
restore directional dodges and short hops without altering character scripts.
Normal attack/motion buffering is unchanged. Test with the real directional
dodge and a one-tick Up tap versus a held Up input; use F2/F8 to inspect state,
velocity, and held commands. Hit immunity and Explod/AfterImage effects are
not yet simulated.

## Phase 4F2 — Direct combat foundation (v0.4.13)

Press **F1** in the battle workbench to reset into the opt-in combat test.
F1 again returns to the script-only lab, F9 cycles the lab/visual mode,
and F12 continues to test the scripted first-round startup without combat.
The combat diagnostic shows HP, power, cumulative landed contacts and pause.
F2 inspects state and animation; F10 overlays AIR collision geometry.
Space pauses, N advances a tick, and R resets the current mode.

- Direct root attacks execute authored HitDef expressions, use the current
  Clsn1 versus opponent Clsn2 in stage coordinates, respect basic hit flags
  and two HitBy/NotHitBy slots, and resolve both candidates before applying
  damage. Each armed HitDef consumes one successful contact per opponent
  root, until re-armed or cleared by state entry.
- Damage, attack/defence constants, kill, power, independent hitpause,
  MoveHit/MoveContact, state-entry persistence, HitVelSet, basic GetHitVar
  and authored common reactions 5000/5010/5020 are connected.
- Root-only experiment: no guard, priority contest, reversal, throw,
  projectile, helper, hit override, custom state ownership, juggle system,
  complete falling/KO/round end, sparks, or authored hit sound playback.
  Direct custom opponent states are now supported (0.4.22); attacker-state, throw and projectile attacks remain unsupported.
  Simultaneous supported contacts trade. The reaction state's entry executes
  on the following tick. Some existing scripts will require additional
  controllers and fields before their moves can behave correctly.
- No new dependencies, no writes to character or stage files, and no
  reference engine source or artwork is included.
