# Phase 4A acceptance — character script import

This phase is deliberately read-only. Battle visuals and audio should be
unchanged, and controller/expression execution is still pending.

## Windows checks

From the engine source tree, after applying the patch:

    cargo fmt --all -- --check
    cargo test --locked --target x86_64-pc-windows-msvc

Set your content root:

    $kofm = "C:\Users\Hp\Desktop\KOFM Selected Roster"

Audit all installed entries and optionally capture the report:

    cargo run --locked --target x86_64-pc-windows-msvc -- --content-root "$kofm" --script-audit

    cargo run --locked --target x86_64-pc-windows-msvc -- --content-root "$kofm" --script-audit | Tee-Object -FilePath .\script-audit.txt

The report file is created in the engine source tree, not the content root.
Stale/unresolved roster slots and repeated characters are counted separately.
An audit with missing script dependencies reports them without failing the
entire scan. Nonzero diagnostics do not necessarily indicate a broken
character; review recovered headers and malformed/unknown command syntax
before using its scripts in the future runtime.

Inspect a particular fighter by relative DEF path (use its actual folder):

    cargo run --locked --target x86_64-pc-windows-msvc -- --content-root "$kofm" --character-scripts "chars\Carlin.Blood-CKOFM\Carlin.Blood-CKOFM.def"

The detailed report shows file roles, encodings, special-state counts,
controller types, and up to 64 diagnostics with source paths/line numbers.
It preserves explicit zero command timing and duplicate states without
guessing runtime precedence.

Enter the normal battle workbench and verify:
- P1 and P2 script summaries appear in latest.log on match entry.
- Same-fighter mirror match reports mirror shared=true.
- Missing or malformed scripts do not crash the visual battle.
- Idle animations, native stage renderer, BGM and F5/F6 sound audition work.
- Escape returns to review; another battle loads different script packages.
- Build the standalone EXE again with scripts/build-release.ps1 and copy
  only dist/CustomEngine.exe beside the existing engine.

## Local automated tests

The standard suite uses synthetic scripts covering source order, aliases,
command case, release timing, hold/chords, zero/default timing, trigger
groups, comments and quotes, legacy encoding, malformed headers, explicit
common-file lookup, path traversal, oversized/binary files, cancellation,
and headless CLI behavior. No character content is embedded in the patch.

Optional real-file parser check:

    CE_SCRIPT_ROOT=/path/to/local/character-fixtures cargo test --locked --no-default-features --test script_import local_characters -- --ignored --nocapture

The local fixture directory should contain authorized character DEFs with
scripts; the check assumes each imported package has state 0, controllers
and commands. This is a structural check, not a completeness or gameplay
compatibility test.

Optional same-window regression for shared mirror script packages:

    SDL_VIDEODRIVER=dummy cargo test --locked --features linux-console workbench_worker_window_pause_step_reset_and_cancel -- --ignored --nocapture

Actual Windows performance and roster audit remain end-user acceptance.
