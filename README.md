# Custom Engine — Phase 1
Version 0.1.0. Original Rust engine foundation, not a playable or complete MUGEN replacement yet.

The goal is a single native Windows x64 executable that can eventually load the user's authorized legacy-format content. This build shows a diagnostic window, checks the content root without modifying files, demonstrates a 60 Hz tick-driven marker sprite, keyboard/gamepad input and windowed mouse input, and logs frame/memory information. It **does not parse or play existing characters, stages or scripts yet**. Do not overwrite your original mugen.exe. No original engine code or copyrighted game assets are included.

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

The first run defaults to the EXE's own directory (which is the Cargo target directory during development). Missing content is expected and safe. The same diagnostic runs with no content.

VS Code: Ctrl+Shift+B builds the debug executable; F5 offers two launch configurations (plain diagnostic or local content folder); Terminal > Run Task includes tests, lint, format, and verified release packaging.

Controls: arrow keys or D-pad/left stick move the original marker. Space/Start pauses, N or gamepad South steps one tick when paused, R/Back resets. F11 switches borderless fullscreen; left clicks move the marker inside the arena only in windowed mode. Esc closes. Use --software if the default renderer has problems. All demo input updates simulation only at a discrete tick.

## Release one Windows EXE

From the repo root, run:

    powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-release.ps1

The process-scoped execution policy applies to this invocation only. The script builds the pinned Windows target and checks PE architecture, audits static/native import dependencies with MSVC dumpbin, copies the engine into an empty temporary fixture, runs headless + software dummy video smoke tests, then writes **dist/CustomEngine.exe**. It prints its SHA-256 hash. A successful script is a prerequisite for a usable release.

Copy only that EXE into your existing KOFM root next to mugen.exe; nothing else needs to be distributed for this phase if the release gate passes. Do not overwrite the original executable. Launch it by double-clicking or:

    .\CustomEngine.exe

The output window has diagnostics, not the original menu or fighters. The console is intentionally retained for troubleshooting this development build. Actual GPU rendering, fullscreen switching, input, memory statistics and portable Windows execution still require testing on Windows without SDKs installed. No claim of clean-machine portability is made until verified there.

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

See docs/PHASE1-TESTS.md and docs/third-party-notices.txt. Phase 2 is intentionally not implemented here.
