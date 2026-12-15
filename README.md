# Custom Engine — Phase 2B
Version 0.2.1. Original Rust engine foundation, not a playable or complete MUGEN replacement yet.

The goal is a single native Windows x64 executable that can eventually load the user's authorized legacy-format content. This build adds a read-only content studio for local authorized screenpack artwork and roster/stage manifests. The Phase 1 diagnostic remains available. It **does not yet run fights, render legacy menu layouts, or execute character/stage scripts**. Do not overwrite your original mugen.exe. No original engine code or copyrighted game assets are included.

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
4096 per side and 4 Mi pixels, with one decoded preview and one GPU texture.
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
