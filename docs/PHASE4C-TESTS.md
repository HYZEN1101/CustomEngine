# Phase 4C Windows validation (0.4.2)

Apply after Phase 4B. No dependency changes. Use the normal Windows
MSVC target and build-release.ps1 for the standalone executable.

    cargo fmt --all
    cargo test --locked --target x86_64-pc-windows-msvc

## Roster audit

    $kofm = "C:\Users\Hp\Desktop\KOFM Selected Roster"
    cargo run --locked --target x86_64-pc-windows-msvc -- --content-root "$kofm" --command-audit | Tee-Object -FilePath .\command-audit.txt

Expect installed character counts to match earlier audits (178 at the time
of Phase 4A). Stale select.def rows are not changed. Report unsupported
atoms, timing values, mutually exclusive chords, remaps and source paths.
Ready means the definition compiled, NOT that legacy timing or moves/AI
were proven compatible.

Per-character options:

    cargo run --locked --target x86_64-pc-windows-msvc -- --content-root "$kofm" --character-commands "chars\Carlin.Blood-CKOFM\Carlin.Blood-CKOFM.def"
    cargo run --locked --target x86_64-pc-windows-msvc -- --content-root "$kofm" --command-trace "chars\Carlin.Blood-CKOFM\Carlin.Blood-CKOFM.def" "D*3,DF*2,F+a,N*5"

Use the actual installed DEF path if different. Trace output lists matches
as they happen. Not all characters author the same input sequences.

## In-game

    cargo run --locked --target x86_64-pc-windows-msvc -- --content-root "$kofm"

Select two fighters (prefer a mirror for one test) and a stage; enter
the battle workbench, press F8. Try:

1. P1 W/A/S/D and P2 arrows; relative F/B should mirror facing.
2. P1 Z/X/C and V/B/G; P2 1–6 on the numpad or number row.
   Press/hold/release and watch active names and persistent last match.
   Some characters use only a subset of inputs.
3. Facing right, P1 S, S+D, D+Z; facing left, S, S+A, A+Z.
   Release S when reaching forward. For authored ~D,F,a variants,
   try S then D+Z (or A+Z when facing left).
4. Double-forward, back charge then forward+button, and button chords.
   Names should reflect the selected character's definitions, not fixed
   move names. Press one side's buttons and confirm the other side is
   unaffected in a mirror match.
5. Space pauses; hold a button and N single-steps. Command buffer timing
   should only advance with simulation ticks. R clears buffers and resets
   the visual battle. F8 toggles the input overlay; F2 still shows script
   and performance metrics. F4 toggles renderer mode.
6. Lose and regain focus; disconnect/reconnect a gamepad. No stale charge
   or motion buffer should remain. P2 gamepad should not shift to P1
   on P1 disconnect. Gamepad East is b now; Back exits, Start pauses.
7. Confirm previous audio/zoom/camera/fullscreen behavior. Only horizontal
   workbench motion is implemented. Attacks, jumping and special moves
   do not execute yet; this phase is about input recognition.

When F8 is enabled, new recognized command names are logged:
    Get-Content "$env:LOCALAPPDATA\CustomEngine\logs\latest.log" -Tail 50 -Wait

## Automated validation

Platform-independent tests cover exact/relative directions, diagonal families,
charge, taps/releases, repeated taps, same-tick transitions, strict input,
chords, timing, case and duplicate names, independent mirror state, remaps,
zero timing, reset/rebase, deterministic replay, bounds, CLI and integration
with a synthetic expression context reading actual command buffers. The
dummy-video workbench fixture checks loading, command stepping, mirror
sharing/independence and reset. Optional local authorized character audits
use CE_SCRIPT_ROOT and do not publish assets.

Input policies are provisional; see README for exact choices and known
limits. They must be compared with representative real character behavior
when the live state machine is available.
