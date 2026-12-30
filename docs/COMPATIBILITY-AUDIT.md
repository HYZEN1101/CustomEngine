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

## 0.4.33 — Pause and SuperPause follow-up
Reviewed the same two local reference snapshots, without importing their source:
- Unleashed `gameloop.c:263–292`, `round.c:767–775,988–1035`, `playerstate.c:719–725,950–955,1731–1735`, `sctrl.c:1624–1688,4771–4876`: selected pause decrements first, super has priority, actor movement allowance is separate, last controller overwrites its kind, no-hit timer is independent, and target defence adjustment applies to existing non-guard-distance targets.
- Unleashed `explod.c:388–433,772–788`, `helper.c:215–227`, `char.c:205–248`, `camera.c:132–155`: independent Explod lifetime/allowance, nonnegative helper budget, original command-buffer tail, camera/stage gating. The config default is 1.0 when absent.
- Ikemen GO `char.go:9688–9785,2174–2200`, `bytecode.go:11313–11456`: confirms next-frame pause, independent mover/visual clocks, and super flash parameters. Ikemen chooses the longest/new owner pause in some cases and applies defence adjustment more broadly; retain legacy last-writer and existing-target behavior instead.
- Known gaps: exact native push and wall behavior during overlapping pauses, hit arbitration, custom-state offsets on super flashes, full palette-group/ownpal darkening, helper combat and projectile clocks, and exact frame-by-frame differential replay with the original executable. The brightness pass uses a 128/255 multiplier without copying or baking sprites. Local command buffer is a bounded approximation of the original command history matcher. The two-root target multiplier is reset on leaving hit reactions or entering standard recovery; full defence/fall multiplier stacking remains future work.

## 0.4.34 — Super presentation and root HitDef compatibility

Reviewed the same two source snapshots (Unleashed cc94cfe, Ikemen GO 0319e5b); independently implemented the behavior in Rust.
- Unleashed sctrl.c:3542 and cnsparse.c:448 parse projectile-class attributes on an ordinary HitDef independently of Projectile. Ikemen compiler.go:749–851 permits NP/SP/HP/AP and missing stance prefix. Actual Akuma state 2600 uses ,AP and authored AIR overlap; the previous direct-only mask blocked it before collision. The custom hit transition enters 2601/2610.
- Unleashed camera.c:132–155,246–350, playerstate.c:745,805,814–847 and Ikemen system.go:3180–3215 distinguish frozen BG clocks from camera tracking. Unleashed trigger.c:1683 / sctrl.c:2148–2164 and Ikemen bytecode.go:2688,6407–6428 establish camera-relative horizontal position queries and sets. Bound actors that opt out of camera tracking use the current screen limits; tracked actors still use the reachable stage bounds.
- Unleashed sctrl.c:1809–1827,2202–2209,2908–2934, camera.c:44–91,189–204, and round.c:971–982; Ikemen bytecode.go:12705–12826 and system.go:7388–7477: Zoom is rendered separately from gameplay camera, Offset only shifts artwork, EnvShake is a uniform screen projection displacement. Helpers contribute only when their movecamera flags are set. The original zoom lag, camera edge smoothing, redirected queries across different localcoords, and exact interpolated 3D/parallax behavior are not fully equivalent.
- Unleashed gameloop.c:209–230,277–359,421–540, sctrl.c:3155–3245, playerstate.c:2900–2959, palette.c:512–570 and Ikemen image.go:282–291,403–423: global BG/all FX tick independently, per-actor effects respect pause, negative multiply clamps after add/multiply in sprite palette conversion, and EnvColor can cover or replace stage layers. Legacy RGB coefficients, alpha preservation and bounded transforms are used. For rich palette effects, the CPU compositor renders at the existing bounded battle resolution (no permanent GPU fallback). Exact AllPalFX composition, shared Helper palette groups, default SuperPause darken factors, HitDef PalFX/shake payloads and effect-specific shader blending remain incomplete.
- Original executable differential replay is still required for camera/effect pixel parity. No asset or script modifications are necessary.

## 0.4.39 — Explod remappal

Compared Unleashed cc94cfe (sctrl.c Explod defaults and explod.c creation)
with Ikemen GO f8e28b2 (char.go Explod setup and forceRemapPal).
For character artwork ownpal defaults off. Only private effects take an
explicit destination; group -1 retains the selected palette. Shared fight
effects do not look up the fighter's palette. A destination identifies an
SFF palette, not a selectable costume. Keep each table alive with its
fighter asset; texture keys include palette identity. Missing valid-range
IDs log once per side/ID up to 32 per workbench when a pose is drawn.
Negative or out-of-range pairs do not wrap. Palette depth compatibility,
arbitrary source mappings and inheritance of subsequent standalone
RemapPal changes remain unverified or deferred. Test PAL-01 with the
matching character before claiming visual parity.

## 0.4.40 — Standalone RemapPal and Trans

Behavioral references: Unleashed cc94cfe (sctrl.c, palette.c, helper.c,
explod.c, sprite.c) and Ikemen GO f8e28b2 (char.go helper/Explod ownership
and remapPal). A source is a palette ID, not a sprite ID, slot ordinal or
decoded color comparison. Keep overlays independent of the source archive.
Repeated sources replace the previous destination. Source group -1 clears
the table before applying a wildcard; identity and disabled entries remove
the mapping. Shared children follow updates and private children keep a copy.

King's intro AIR 194 uses sprites in group 7400 backed by palette 7100,0;
state -2 selects 7100,PalNo. The supplied archive has variants 1–7, not
all 12. MYTH's projectile helpers 1001 and 1002 use AIR 1001, whose 7038
artwork uses palette 0,68. The destination is 11111,0 and Trans overrides
AIR addition with subtraction. Separate Projectile controllers are not
implemented. Do not substitute the helper's whole sprite for a hitbox.

Limits: the base costume selection remains separate from the script map.
Helper remappal parameters use the creator's expression context. Palette
depth differences, uncommon linked-source aliases, Trans edge cases, and
full shared PalFX ownership need additional tests. No extension to hit
sparks or projectile entities here. A missing destination keeps the
existing colors. Retain the 0.4.39 preload bounds.


## 0.4.41 — Projectile visuals (partial)

Unleashed cc94cfe, sctrl.c Projectile_Fire and playerstate.c Projectiles_UpdateDraw: default shared projectile remap/PalFX belong to the root that owns the projectile list, even when a helper emits it. Private palette snapshots come from the emitter or explicit destination. Projectile drawing uses its own AIR, velocity and sprite priority; it does not copy helper Trans. Ikemen-GO f8e28b2 compiler_functions.go also models Projectile separately from Explod and Helper. This Rust implementation follows the legacy root palette rule rather than assuming both references have identical semantics.

The supplied MYTH DEF uses AI/Oswald_XI.air. specialNEW.cns state 1001 spawns action 1001 every four ticks with lifetime two and priority ten. The helper uses private white destination 11111,0 and subtraction, while the projectile uses original red palette 0,68 and additive AIR. State 1002 fires action 1005, which contains a blank frame: this is not a missing texture. No character-specific logic or sprite substitution was introduced.

Current limits: visual lifecycle only, bounded pool and conservative stage/height bounds; no hit/guard/clash resolution, hit animations, contact history or NumProj* integration. Full parity requires those next, along with pause, bounds, coordinate and scale validation. Windows visual comparison remains necessary.

## 0.4.42 — Standalone projectile contacts

References checked: Unleashed cc94cfe playerstate.c Projectiles_HitPlayer, Projectiles_ApplyHits, Projectiles_Collide, Projectiles_Update, Projectiles_CountId and trigger.c projectile contact cases; Ikemen-GO f8e28b2 char.go projectile contact/guard routines and compiler.go legacy ProjHit conversion. Implemented independently in Rust. The root owns projectile count, power, target links and last contact, while the projectile owns hitpause, remaining contacts and velocity. Clsn1 vs fighter Clsn2 is damage; opposing projectile Clsn2 vs Clsn2 is a priority clash. Use the projectile's authored attr, rather than replacing its stance with the root's later stance. Throw-class projectile contacts may still be guarded when their guardflag permits it (unlike direct grabs). MYTH uses that distinction with custom victim states 1012 and 1013.

The legacy time form compares last-contact time, then negates the entire result for =0, including when no matching contact exists. No timed contact gives -1; no suffix or suffix 0 is a wildcard for event queries, whereas NumProjID(0) counts exactly ID 0. Use a single root event (last contact), not a fabricated history for every projectile.

Remaining differences: legacy reference applies hits/clashes in separate passes; this build resolves clashes before standalone contacts after the helper pass and resolves individual contacts sequentially. Exact simultaneous contact order, victim/owner scale and stage/edge/height rules, pause scheduling, HitOverride, juggle, attack-vs-projectile interactions and full round cleanup remain open. No visual substitution or character-specific exceptions were added.

## 0.4.43 — Facing and short projectile contact

MUGEN Unleashed cc94cfe playerstate.c (Player_Hit, HitDef_Apply, Projectiles_Update), round.c and gameloop.c establish post-turn hit direction, movement before collision and projectile-before-Explod submission. Ikemen GO f8e28b2 char.go independently confirms the hit-direction rules. King uses opposite throw directions and a two-tick blank projectile emitted by a visible helper; its impact Explod is explicitly ontop. Synthetic fixtures exercise both player slots. Full Windows visual and Ash matchup verification remain pending.

Local King diagnosis: missing AIR 999 in the impact helper StateDef 10011 previously aborted entry, skipping its time=0 action 1020 Explod. Both reference engines retain the previous animation on an invalid action. State entry now warns and continues.

0.4.43 regression: 82 state-runtime and 12 expression-runtime tests passed on Linux; the optional King grounded/airborne contact and impact-Explod trace and MYTH projectile trace also passed using the supplied local files. No Windows build or Ash matchup was run here.

## 0.4.44 — Projectile priorities and nonexistent AIR elements

MUGEN Unleashed cc94cfe: Windows integer parsing in expr.c clamps oversized decimal literals using strtol; sctrl.c consumes projectile priority and explod.c consumes supermove. trigger.c handles absent elements via bottom_zero before the shorthand's internal comparison. Explicit AnimElemTime's numeric comparisons retain the legacy zero payload (expr.c). Ikemen GO f8e28b2: compiler.go clamps overflowing integer constants; the legacy AnimElem compilation emits a jump past the comparison on undefined, checked by bytecode.go, and char.go returns undefined for missing elements. Adapted these behaviors independently in Rust.

Regression: actual supplied Good-Man scripts (local only) cover five projectile variants, including helper-emitted invisible collision and custom victim states; synthetic defender lacks later common get-up actions. No assertion of visual parity or full reaction recovery.

## 0.4.45 — Exile orb movement and kick PalFX

MUGEN Unleashed cc94cfe: sctrl.c VarRandom uses inclusive bounds and swaps reversed limits; playerstate.c Player_ScreenBound clamps the axis and applies edge widths; accepted unguarded HitDef copies the configured PalFX to the struck actor. Ikemen GO f8e28b2: compiler_functions.go and bytecode.go implement VarRandom bounds; char.go applies HitDef PalFX on hit (not guard). Rust preserves its deterministic per-entity RNG, bounds inclusive arithmetic across signed 32-bit ranges, clamps only explicitly screen-bound helpers, and stores an optional evaluated palette payload on the independent Hit.

Local Exile Haiaosi test: state 1900 spawns 1901 with horizontal speed, reverses at the screen edge, enters 1902 and damages the synthetic defender; mirror state 250 makes two contacts and applies the second HitDef's PalFX. States 1500/1600 also hit. Character data remains local only. ReversalDef, full helper combat, and exact rendered slash/rotation parity remain unverified.


## 0.4.46 — Helper contacts and corner recoil

Compared MUGEN Unleashed cc94cfe playerstate.c (Player_CanHit, Player_Hit and Player_CornerPush), playerrel.c (Player_AtScreenEdge) and sctrl.c (cornerpush defaults) against Ikemen GO f8e28b2 char.go (hitDetectionPlayer, legacy cornerpush defaults). Independent Rust implementation now permits helper HitDefs against opposing roots, preserving helper-specific hitpause, target and contact state. Helper geometry uses its own authored size, not a second multiplication by root size. HitDef corner recoil is a separate signed displacement that decays at 0.7, stopping below one world unit, gated by edge proximity. Helper defender combat, full arbitration, exact pause rules, and stage/game coordinate thresholds still require further audit.

Local Good-Man 1200, 1300, 1700 exercise the authored helpers and custom victim states with a synthetic defender (later common recovery states omitted). The Exile recording uses P2 and Tamamo; the exact move number and visual parity remain unconfirmed. Exile's kick scripts explicitly set several corner recoil values, which were ignored before this update. No character assets or authored script text are shipped.
