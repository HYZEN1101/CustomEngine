# Compatibility audit — 0.4.18 (Phase 4F3)

## Scope and standard

Baseline: the installed 0.4.17 guard/blockstun patch. This is a source-level
review and targeted regression pass, not a claim that a complete match behaves
identically to the original engine. The independent Rust implementation remains
the product. Both local reference snapshots were consulted:

- MUGEN Unleashed, `cc94cfe`, https://github.com/zxmarcos/mugen-unleashed:
  primary behavioral reference for legacy MUGEN semantics. The decompiled
  source is not a license to redistribute the original implementation.
- Ikemen GO, `0319e5b`, https://github.com/ikemen-engine/Ikemen-GO:
  independent cross-check; its extensions, intentional fixes and version
  differences are not automatically correct for a legacy character.
- User-authorized local Akuma HY files: regression inputs only. No character,
  motif, stage, music or original engine files are shipped in the patch.

Where the references disagree, prefer the legacy behavior for the legacy mode,
and record the distinction rather than silently mix the two engines. Keep the
new engine's bounded resource management, independent UI and single-executable
build design. Do not change authored scripts to work around runtime bugs.

## Corrected behavior

| Area | Prior Rust behavior | Corrected behavior for the supported subset | Reference locations |
|---|---|---|---|
| AIR timing | Infinite action reported a constant negative AnimTime | Held action reports elapsed action time + 1; finite action timing remains intact | Unleashed `anim.c` and `trigger.c:1663`; Ikemen `anim.go` |
| State controller persistence | Persistence used absolute simulation ticks, including paused ticks, and affected negative states | Positive-state repetition counts eligible visits, resets on state entry, zero fires once; negative passes do not use that counter | Unleashed `statedef.c:488–550`; Ikemen `compiler.go`, `bytecode.go:5177,5301` |
| Hitpause | Entry/interval counters could progress when the actor was frozen | Pending StateDef entry waits for hitpause; controllers explicitly ignoring hitpause can still run; nonzero ignorehitpause is accepted | Same scheduler locations |
| Command buffering | Completed commands expired on the ordinary clock in hitpause; held predicates could stay active after release | Buffer survives hitpause and remains usable on the first actionable tick; held predicates follow actual input | Unleashed `char.c:209–245`, `cmdinput.c`; Ikemen `char.go:14513–14540`, `input.go` |
| Body distance | Distance clamped overlap to zero and used the subject's rear edge for crossed-up opponents | Signed distance from subject's front to opponent's nearest facing side; use authored size and StateType, with localcoord conversion | Unleashed `playerrel.c:351`; Ikemen `char.go:9548` (notes intentional Width difference) |
| Hit flags | F substituted for A and some valid flags were rejected | Falling opponent needs F in addition to appropriate H/L/A/D posture; accept P without pretending projectile support exists | Unleashed `playerstate.c:2065`; Ikemen `char.go:11600` |
| HitBy/NotHitBy | Complemented the combined match, invented all attack categories for a posture-only attribute | Evaluate posture and attack-category filters separately; no fabricated attack category; root attack posture taken from current StateType; filter timers respect own hitpause | Unleashed `cnsparse.c:448`, `playerstate.c:647,1244,2113`; Ikemen `char.go:11639,12932` |
| Hit identity | HitDef IDs/chains/team restrictions ignored | Honor id, chainid, nochainid and affectteam for the two opposing roots; report incoming hit ID and clear it on leaving hit state | Unleashed `sctrl.c:3536,4023`, `playerstate.c:1216,1550,1840`; Ikemen `char.go:11542,12123,13230` |
| Hit reaction | Default forcestand false even when ground Y velocity launched the victim; incoming damage remained indefinitely; HitTime began decreasing a tick late after shake | Derive forcestand from nonzero ground Y unless authored; transient current damage expires after defender update; decrement HitTime on shake-ending tick | Unleashed `sctrl.c:4111`, `playerstate.c:377–393,707`; Ikemen `char.go:1023,13167,13254` |
| Guard posture | Low/high choice derived from held down direction even when authored StateType differed | Use actual standing/crouching/air StateType for guard matching | Unleashed `Player_Guard` in `playerstate.c`; Ikemen `char.go` hit/guard logic |

These fixes are intentionally narrow. HitDef identity is not a general target
ownership implementation. There are no helper/projectile hit relationships
yet. Persistence values outside the ordinary range are normalized for safety;
the patch does not emulate arbitrary malformed original scripts.

## Current implementation assessment

| Subsystem | Current support and evidence | Known gaps / confidence limits |
|---|---|---|
| Content import | DEF, CNS, CMD and AIR ingestion, repeated sections/file roles, bounded diagnostics, root-constrained paths. Original-format inputs and the prior 178-character parse audit are useful evidence. | Parsing successfully is not executing successfully. WinMUGEN text quirks, duplicates, unusual command atoms and all loading precedence combinations need corpus comparison. |
| SFF / ACT / SND | Seekable SFF1/SFF2 directories, linked sprites, PCX/RLE/LZ5/PNG decode, palette selection, bounded sound-bank cue lookup. Synthetic sprite and audio tests cover selected layouts, shared colors, truncation and lazy decoding. Reference structure: Unleashed `sff.c`, `spritecodec.c`, `sound.c`; Ikemen `image.go` SFF/palette decoders and `sound.go` SND loader. | Not a sprite-by-sprite comparison of all archives or legacy error recovery; mixer channel priorities, ownership, resampling and sound-controller behavior are not equivalent yet. |
| AIR / collision | Normal frame order, loop, blank/held frames, alignment, flips, per-frame/default collision boxes. Unleashed `anim.c`, `clsn.c`; Ikemen `anim.go`. | Interpolation, malformed actions, exact boundary/rounding cases, AnimElemNo negative offsets (references differ), and all version variants are not proven. Caps and cancellation intentionally differ. |
| Stage / camera / renderer | Layered scrolling scene, velocity, tiling, partial BGCtrl, blending, foreground, authored spawn and camera follow, local coordinates; tests cover geometry and CPU/native draw order. Compare Unleashed `camera.c`, stage update code; Ikemen `stage.go`, `camera.go`. | Exact hi-res/zoom/parallax/clipping/shadows and camera timing are not proven. Concrete discrepancy: legacy `Pos X` subtracts camera offset (`trigger.c:1683`, Ikemen `bytecode.go:2688`); Rust currently returns actor world X. PosSet and ScreenPos likewise need a coherent camera/coordinate contract, including redirected localcoord queries. Do this with dedicated motion tests, not a rendering-only patch. |
| Expressions / state machine | Two-root compiled runtime, numeric/string expressions, redirects to enemy/root, state entry, negative controllers, variables, authored movement, physics, transitions and bounded scheduler. The earlier compatibility document records the original state-flow study. | Unsupported controllers, entity redirects and trigger families remain; exact bottom/invalid semantics, evaluation side effects, version-specific defaults and same-tick cross-actor ordering need differential tests. Not all authored variables or AI branches are reachable. |
| Command input | Charge, release, holds, motion, remaps, buffers, alternatives and deterministic traces; corrected hitpause/held behavior here. | Original history matcher and Ikemen matcher are not identical. Need controlled tests for direction reversal, charge double taps, overlapping timing, facing flips, WinMUGEN behavior and all roster CMD patterns. AI-only commands must not accidentally fire from human inputs. |
| Locomotion and contact | Authored common states, gravity/friction, bounds, airjump, direct AIR box hit/guard and hit reactions; synthetic and local Akuma normal/recovery tests. | No general priority resolution, HitOverride/ReversalDef, custom throw states, projectile clashes, multi-target/target commands, juggle limits, or exact corner push. Current simultaneous trade resolution snapshots both contacts; full original ordering is not established. Applying life immediately on contact also differs from the original's queued damage during defender update. |
| Round and AI | First-round initialization/intro/control wait and manual skip, HP/power and direct combat. Compare Unleashed `round.c:113,717`; Ikemen `system.go`. | No complete KO, timeout, winner, round reset, or match/team lifecycle. No real AI; AILevel returns neutral. Helpers/Explods/projectiles and Pause/SuperPause are required for many complex characters, including helper-driven configuration, attacks and effects. |
| Menus / caching | Custom menu flow, stage previews, animated portraits, palette selection, background loaders, native renderer and memory budgets. User has validated multiple iterations on Windows. | These are deliberately new UI/resource implementations, not reproductions of legacy frontend or memory behavior. Preserve original content via format compatibility. All user roster stages and sprites have not been checked in this audit. |

## Required next steps, in order

1. Build a reproducible differential harness: run the same initial state,
   palette, opponent, stage, RNG seed and tick-by-tick inputs on the actual
   legacy runtime and Rust engine. Log state number/time, control, animation,
   element/time, position, velocity, facing, variables, active commands,
   hitpause, life/power and emitted effects. Compare first divergent tick.
   Ikemen is a second oracle, not a substitute for the original binary.
2. Resolve coordinate/trigger semantics and execution ordering (including
   redirection, exact invalid/bottom behavior, hit/damage scheduling and version
   differences). Re-run locomotion, camera and guard regressions.
3. Finish root combat: priority, hit overrides/reversal, custom-state ownership,
   target tracking, juggles and no-hit edge cases before adding new move systems.
4. Introduce entity lifetime and execution for Helpers, Explods and projectiles;
   then script-owned sound/effect dispatch, global pause and superpause.
5. Complete KO, rounds, AI, team modes and roster-wide automated replay. Keep
   render/audio/cache work decoupled from the deterministic simulation.

## Tests and interpretation

The automated suite uses small original fixtures, including state persistence,
HitDef masks, command buffering and signed distance. Optional Akuma HY tests
exercise real authored normals, crouching attacks, block/release, knockdown
and recovery, without distributing the character; SDL dummy workbench tests
exercise the game loop and combat transition. A Windows build and the original
binary differential trace are still required. No full-roster behavioral
equivalence or exact render/audio comparison has been demonstrated.

Windows verification:
```powershell
cargo test --locked --target x86_64-pc-windows-msvc
$kofm = "C:\Users\Hp\Desktop\KOFM Selected Roster"
cargo run --locked --target x86_64-pc-windows-msvc -- --content-root "$kofm"
```

Test a held/infinite idle, motion input during hitpause, repeated hits,
standing/crouching guard and cross-up/overlap. F1 shows live state and combat
data, F2 shows collision boxes. Controls are unchanged. No content edits needed.
