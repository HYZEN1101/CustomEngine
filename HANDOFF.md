# Custom Engine — maintainer handoff

**Snapshot: 2026-12-30 · Custom Engine 0.4.46 · Windows x64 MSVC · experimental battle workbench.** Start with [TODO.md](TODO.md). King colors and MYTH projectile visuals confirmed by user. Verify Exile orb/standing B, Good-Man projectile variants and King throw/air contact/layering on Windows, then extend helper combat to helper defenders. Good-Man 1200/1300/1700 now have local scripted contact coverage; Exile corner recoil implemented, precise recorded move parity still open.

## Recover the right code first

[Repository](https://github.com/HYZEN1101/CustomEngine). The owner pushed 0.4.38 including both Markdown files at 2e43a6e. Apply 0.4.39 to that baseline before the incremental 0.4.40, 0.4.41, 0.4.42, 0.4.43, 0.4.44, 0.4.45 and 0.4.46 patches; these are not remote pushes. Check git status, git log -1, Cargo.toml and docs/CHANGELOG.md before applying. Back up local work, do not force rejected hunks or stack the historical 0.4.31 recovery patch on this checkout. Do not distribute character files or private audit results.

## Build and run

Windows + VS Code, Git, Rustup with Rust 1.93.0 (see rust-toolchain.toml), CMake, MSVC x64 C++ Build Tools and Windows SDK including UCRT. Prefer an x64 Developer PowerShell. The owner's Build Tools were installed on D: and SDK separately on C:; they need not share a drive. VS Code alone does not provide link.exe. If linking fails, restart the terminal, check where.exe link, the SDK's Lib/version/um/x64/kernel32.lib and ucrt/x64/libucrt.lib and the developer shell's LIB. Do not delete Build Tools to fix an SDK path.

Run in PowerShell. Set the content path again in every new session; an empty variable causes “--content-root requires a path”.

~~~powershell
Set-Location D:\CustomEngine
$kofm = Join-Path $HOME 'Desktop\KOFM Selected Roster'
if (!(Test-Path -LiteralPath "$kofm\data\system.def")) { throw 'Set $kofm to the actual game root' }
$target = 'x86_64-pc-windows-msvc'
git status --short
git log -1 --oneline
rustup target add $target
cargo fmt --all -- --check
if ($LASTEXITCODE) { throw 'Formatting check failed' }
cargo test --locked --target $target
if ($LASTEXITCODE) { throw 'Tests failed' }
cargo run --locked --target $target -- --content-root "$kofm" --inventory
cargo run --locked --target $target -- --content-root "$kofm"
~~~

Open Match Setup, select fighters and stage, then enter the workbench. Keep data, font, chars, stages and sound external. Read logs before relaunch: each desktop run replaces latest.log.

~~~powershell
Get-Content "$env:LOCALAPPDATA\CustomEngine\logs\latest.log" -Tail 80 -Wait
~~~

In a second terminal, use Ctrl+C to stop following. Search for P1/P2 scripts, controller diagnostics, HIT/BLOCK, renderer, uploads, evictions and dropped ticks. A parsed controller count does not prove execution. F1 TOUCH means geometric overlap, not accepted damage.

| Battle input | Action |
|---|---|
| P1 WASD; Z X C V B G | Move; six buttons |
| P2 arrows; 1–6 | Move; six buttons |
| F1 / F2 / F3 | Debug panel / collision boxes / refill meters |
| Space / N / R | Pause / step one paused tick / reset round |
| Enter / Esc / F11 | Skip intro / return / fullscreen |

Do not skip the intro when checking intro effects. Older README sections describe retired workbench controls. Keep debug controls simple; do not restore forced movement.

## What works and where to look

All module names below are under src/. Shared immutable definitions and per-instance state are intentional. Keep simulation deterministic at 60 ticks/s, independent of rendering, decode work and audio. Never delay simulated contact until a sprite arrives.

| Area | Entry points | Current boundary |
|---|---|---|
| Boot and content | main.rs, cli.rs, content.rs, catalog.rs, diagnostics.rs | Root detection, read-only inventory and diagnostics. Missing slots are disabled, not compacted. |
| Menus and previews | menu.rs, title_ui.rs, preview_jobs.rs, preview_disk.rs, idle_preview.rs, portrait_ui.rs, stage_scene.rs | Animated backgrounds, portraits, palette selection, layered stage previews and match setup. Not the final team/order/VS flow. |
| Formats | sprite_file.rs, sprite_decode.rs, sff.rs, palette.rs, scene.rs, snd.rs | SFF/ACT, AIR timing, sprite axes and audio. Character selection slots are not arbitrary SFF palette IDs. |
| Scripts and input | script.rs, expression_import.rs, expression.rs, command.rs | DEF/CNS/CMD imports, compiled expressions and input history. Unsupported syntax and duplicate state definitions still need triage. |
| Simulation | round_runtime.rs, state_runtime.rs, collision.rs, combat.rs | Scripted entry, motion, direct hits/guards, knockdown/get-up, throws, custom states, pause/superpause and some helpers. Not full fight or AI parity. |
| Drawing | battle_ui.rs, battle.rs, stage_scene.rs, battle_gpu.rs, battle_stream.rs | World poses, camera, streamed sprites, CPU/native composition. BGPalFX and actor PalFX can render natively; AllPalFX/EnvColor may use CPU. |
| Sound | audio.rs, battle_audio.rs, snd.rs | Lazy banks, music streaming, scripted cues and helper channels. Check actual output as well as queue counters. |

### Recent fixes worth protecting

- 0.4.32–35: intro and shared fight effects, follow-up positioning, pause clocks, camera and NEOMAX contact. A projectile-class AP attribute on a direct HitDef does **not** mean the Projectile controller exists.
- 0.4.36–37: long helper pause values, redirected zoom expressions, cinematic push separation requiring hurt-box overlap, native palette effects for clearer intro text.
- 0.4.38: vertical mirroring no longer reverses the flame sweep. Visible artwork has priority. Each archive has one worker, 32 queued IDs, up to eight outstanding results, a 4 MiB decode watermark and an 8 MiB individual sprite limit. The 24 MiB/256-sprite supplemental cache is not a total RAM limit. One result can cross the watermark. A pending effect can reuse a resident sample up to six ticks back without crossing an intentional blank or known missing frame. Do not apply this to collision or simulation.
- Current effect/helper pool limits: 64 Explods per owner, 128 per match; 32 helpers per root, 64 per match; 64 projectiles per root, 128 per match. Preserve bounded work, cancellation and shared archive identity for mirror matches.

## Open defects and next investigation

**PAL-01 and FX-02:** Supplied King-HY and MYTH scripts use standalone RemapPal. Version 0.4.40 adds source-aware color selection and actor Trans. See docs/COMPATIBILITY-AUDIT.md for the exact destinations. The first 1,024 SFF2 records per archive are eligible. Inspect sprite_file.rs → preview_ui::sprite_bitmap → stage_scene::Bitmap.palette_source → state_runtime::PaletteMap → battle_ui.rs. Do not mutate shared palette buffers: native texture keys rely on stable palette identity.

For the local trace, extract the two character directories directly under the authorized content root’s chars directory. Set CE_COMPAT_ROOT to that root and run `cargo test --locked --test state_runtime local_king_myth_palette_traces -- --ignored --nocapture`. Recheck both intro colors, then MYTH's two projectile speeds. The moving effect is a helper. The authored two-tick Projectile instances are separate; 0.4.41 adds their artwork in an independent bounded pool; 0.4.42 adds hit/guard/cancel events, damage, hit limits, contact queries and F2 projectile collision boxes. Exact bounds and advanced timing remain pending. The fast move uses a deliberately blank AIR action. Do not substitute an arbitrary colored sprite.

**Other limitations:** AILevel and MoveReversed currently return zero in the runtime dispatch. NumProj and InGuardDist now account for standalone projectiles. Helpers can hit root fighters, but are not yet full combatants. Full KO/results, Helper contacts, advanced projectile interactions, 3D rotation and some palette ownership, stage-edge and timing behavior remain incomplete. Preview budgets can truncate large stages; cold archive indexing may still delay initial art. A prior cold pillar diagnostic missed the first ten ticks; the prefetched test does not guarantee cold playback. Treat historical performance figures as observations, not guarantees.

## Evidence and regression plan

- Historical local inventory: 248 named slots, 178 available, 70 unresolved; 24 empty and 16 unlisted grid positions. 226 stages listed, 219 available. Deleted characters intentionally leave stale select.def entries. Re-run before reporting current counts.
- Historical 0.4.0 audit: 178 parsed, no failed or incomplete dependencies, 826 diagnostics. This was read-only parsing. Do not assume later script compatibility from that number.
- 0.4.40: the optional King/MYTH palette trace passed using both supplied archives. The separate local_king_normals_hit_and_hard_kick_stops test fails at the first hit-count assertion on both 0.4.39 and 0.4.40 with this King archive. Do not count this as a visual palette failure.
- Last recorded 0.4.39 Linux suite: 227 passed, 36 ignored by default. Eight optional Akuma gameplay tests passed separately. A prefetched local archive replay sampled four pillar actions over 90 ticks without missing or bridged samples. The owner confirmed the visible fixes on their setup. No independent Windows release certification is implied.
- 0.4.42: new tests cover the blank projectile AIR collision path, guard chip, separate projectile hit confirmation/time, priority clashes, multihits, and lifetime removal. Optional local_myth_projectile_hits_custom_victim_state tests actual MYTH scripts against a synthetic defender. Windows validation pending.
- Local character tests require exact relative paths. The King normals test checks combat, **not** PAL-01. Do not blindly enable every ignored test: some require SDL dummy drivers, codecs, other fighters or stage fixtures.

~~~powershell
# Reuse $target and $kofm from setup.
cargo run --locked --target $target -- --content-root "$kofm" --script-audit
cargo run --locked --target $target -- --content-root "$kofm" --character-scripts 'chars/King-HY/King-HY.def'
$env:CE_COMPAT_ROOT = $kofm
$env:CE_COMPAT_DEF = 'chars/AkumaHY/AkumaHY.def'
cargo test --locked --target $target --test state_runtime local_akuma -- --ignored
cargo test --locked --target $target --bin custom-engine local_akuma_pillar_stream -- --ignored --nocapture
cargo test --locked --target $target --test state_runtime local_king_normals -- --ignored
~~~

Linux headless development: run `cargo test --locked --features linux-console --no-fail-fast`. Do not use that feature for Windows release. For manual tests record build, DEF, palette, stage, controller input, facing, state/action, tick, camera and renderer; compare aligned frames rather than wall-clock video times.

| Regression | What to check |
|---|---|
| King HY / Happy Balrog | 210 and 240 connect, limited slide, get-up after knockdown; track white effects separately. |
| Akuma HY | Grab binding, chop and DP flame, follow-up contact, super zoom release, transformed hand arc and continuous pillar both facings. |
| Infernox | Intro author text and breathing audio; state 500 contact, damage and recovery. |
| Other roster | Carlin stance, Gustab alternative idle, single-frame Bio Element/Clone 30, Orochi HY return, Testament dodge, Momoko jump arc. |
| Performance | Rapid portrait/stage navigation, mirror palettes, repeated round resets and exits. Compare cold/warm frame times, memory and audio. |

## Reference and delivery rules

Use [MUGEN Unleashed](https://github.com/zxmarcos/mugen-unleashed) for legacy behavior and [Ikemen GO](https://github.com/ikemen-engine/Ikemen-GO) as an independent cross-check. For palette work inspect explod.c creation/ownpal handling and char.go Explod initialization and remap routines. Capture actual revisions consulted. Prefer observed legacy behavior for the requested version; document conflicts. Implement independently; do not import engine source or ship third-party game assets. Keep authorized content read-only.

Read [requirements](docs/PROJECT-REQUIREMENTS.md), [changelog](docs/CHANGELOG.md), [compatibility audit](docs/COMPATIBILITY-AUDIT.md), [compatibility notes](docs/COMPATIBILITY.md) and [README](README.md). Older phase documents are historical; verify against current code and tests.

Deliver a downloadable patch checked against the exact previous snapshot, not just a commit description. Use git diff --binary --output=PATH against a reviewed baseline; include new files explicitly. Avoid PowerShell redirection that can change patch encoding. For an incoming patch, set $patch to its downloaded path, then:

~~~powershell
git apply --check "$patch"
if ($LASTEXITCODE) { throw 'Wrong patch base; stop and inspect' }
git apply "$patch"
if ($LASTEXITCODE) { throw 'Patch not applied' }
git diff --check
~~~

Run tests again. On Windows run `powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-release.ps1`. The release gate checks architecture/imports and smoke tests, then reports the hash of **dist/CustomEngine.exe**. Copy only that EXE alongside the original mugen.exe in the content root; never replace the original. Verify real GPU, input, fullscreen, sound and a clean Windows machine separately. Keep logs/caches outside the game folder. Update this handoff with the tested baseline, known failures, exact next action and unverified work before transferring ownership.
