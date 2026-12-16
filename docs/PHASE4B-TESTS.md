# Phase 4B acceptance — expression compiler and evaluator

## Windows
Apply the incremental patch to Phase 4A, then:

    cargo fmt --all
    cargo test --locked --target x86_64-pc-windows-msvc

Test the evaluator in the synthetic demo context (each invocation starts
with seed 42 and fresh variable memory; P1 time=12, enemy life=750).

    cargo run --locked --target x86_64-pc-windows-msvc -- --eval-expr "2 + 3 * 4"
    cargo run --locked --target x86_64-pc-windows-msvc -- --eval-expr "time = 12 && enemynear,life = 750"
    cargo run --locked --target x86_64-pc-windows-msvc -- --eval-expr "(var(0) := 5) && var(0) = 5"

Expected: 14, 1, 1. Division by zero, unknown demo queries and unavailable
helpers should fail explicitly rather than crashing or returning fake data.

    cargo run --locked --target x86_64-pc-windows-msvc -- --eval-expr "1 / 0"

Audit the installed roster; one character package/IR at a time:

    $kofm = "C:\Users\Hp\Desktop\KOFM Selected Roster"
    cargo run --locked --target x86_64-pc-windows-msvc -- --content-root "$kofm" --expression-audit | Tee-Object -FilePath .\expression-audit.txt

Report the summary and diagnostics (including excerpts). A syntax-compiled
trigger can still require a gameplay query adapter, so a high compile rate
does not certify exact original-game behavior. Controller parameters are not
included yet. The older --script-audit remains available; CMD atom diagnostics
now include the token excerpt. For an individual fighter:

    cargo run --locked --target x86_64-pc-windows-msvc -- --content-root "$kofm" --character-expressions "chars\Carlin.Blood-CKOFM\Carlin.Blood-CKOFM.def"

Enter a battle normally. F2 should show each fighter's state count and
compiled/total trigger rows, plus NOT RUN. Check latest.log for P1/P2
expressions. Mirror selections share compiled IR and script packages;
load failures do not prevent the visual workbench. Verify native rendering,
audio, step/reset and exit behave as before. Build the Windows single EXE
using the existing build-release.ps1 script.

## Automated
The standard suite tests precedence, types, intervals, assignment,
short-circuiting, eager/lazy conditionals, deterministic random,
command/animation/time/projectile/hit-attribute syntax, context redirection,
variable bounds, compilation errors, deduplication, grouped triggers,
controller-wide instruction fuel, constants, and read-only CLI behavior.

Optional authorized local fixtures:

    CE_SCRIPT_ROOT=/path/to/local/character-fixtures cargo test --locked --no-default-features --test expression_runtime local_character_trigger_compile -- --ignored --nocapture

    SDL_VIDEODRIVER=dummy cargo test --locked --features linux-console workbench_worker_window_pause_step_reset_and_cancel -- --ignored --nocapture

The sample test exercises structural compilation, not execution of real
fighter state controllers. No legacy content is embedded in this patch.
