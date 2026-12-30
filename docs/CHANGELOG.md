# Changelog

## 0.4.46 — Helper contacts and corner recoil

- Helpers can arm independent HitDefs and hit opposing root fighters using their AIR boxes, position, facing and authored size. Hitpause, contact history, custom states, hit sparks and target ownership belong to the helper, while power goes to the owning fighter.
- Add ground, air, down, guard and airguard corner recoil with legacy defaults, world-direction decay and edge gating. Does not overwrite scripted Vel X.
- Local Good-Man 1200 (requires a downed victim), 1300 and 1700 connect. Exile's kick uses corner recoil parameters; exact Windows video parity is not verified. Helper defenders, ReversalDef, multi-target arbitration and exact pause ordering remain upcoming work.

## 0.4.45 — Helper random movement and hit palette effects

- Implement bounded deterministic VarRandom with inclusive, reversed, default and single-value ranges, including the full i32 span.
- Clamp helpers that explicitly enable ScreenBound against current gameplay edges without changing the root camera.
- Evaluate HitDef/Projectile PalFX at arming time and apply to the victim on accepted unguarded contact. Missing or invalid optional palette fields do not discard the attack.
- Local Exile trace: bouncing orb activates and hits, standing heavy kick lands twice and applies victim color; two other special moves still hit. ReversalDef and general helper combat remain unfinished; visual parity requires Windows testing.

## 0.4.44 — Projectile controller compatibility

- Clamp oversized positive decimal literals in projectile priority and Explod supermove to the legacy signed 32-bit maximum instead of discarding the controller.
- Legacy AnimElem comparisons skip nonexistent elements, leaving explicit AnimElemTime numeric-zero compatibility intact.
- Add synthetic regressions and an optional supplied Good-Man five-command projectile contact test; no character assets are distributed. Windows presentation remains to be checked.

## 0.4.43 — Throw direction and short projectile timing

- Resolve P1Facing/P1GetP2Facing before P2Facing, preserve explicit zero and convert hit velocity to the recipient's facing axis.
- Missing StateDef animations retain the current animation and warn without skipping time=0 controllers. King's projectile impact helper requests absent action 999; its ontop effect now executes.
- Integrate newly fired projectiles before contact, preserving their initial AIR sample and authored two-tick life. Submit normal projectiles before normal Explods on the shared sprite queue.
- Cross-checked MUGEN Unleashed cc94cfe and Ikemen GO f8e28b2. King's full match and GPU presentation still require Windows validation.

## 0.4.42 — Standalone projectile combat

- Share HitDef parsing and evaluated hit payloads with Projectile; keep root hitpause, MoveContact and projectile contacts separate. Use authored Clsn1 even for blank AIR, defender Clsn2, guard flags, damage, custom states, power and independent hitpause.
- Implement hit counts, miss time, removal/cancel/hit actions and opposing projectile Clsn2 priority clashes. Reset/removal use the same bounded entity pool as 0.4.41.
- Implement NumProj, NumProjID, last projectile contact/time queries and negated legacy time forms; preload the authored hit/cancel actions and display projectile collision rectangles in F2.
- Exact stage/edge/height bounds, HitOverride, juggle, direct AP-vs-projectile and full simultaneous-contact ordering remain open. User confirmed 0.4.41 colors/layering; 0.4.42 Windows verification pending.

## 0.4.41 — Projectile visual foundation

- Add a bounded standalone projectile visual pool with authored AIR, facing, priority, movement, lifetime, removal animation and pause allowance. It is separate from Explods and helpers.
- Shared projectile palettes use the originating root; ownpal snapshots the emitting entity. Preserve AIR blending rather than inheriting helper Trans. Pre-request standalone projectile frames and draw through the shared CPU/native sprite path.
- MYTH slow state 1001 has an additive two-tick projectile over a subtractive helper. Fast state 1002 uses a blank projectile action; do not invent an overlay. Hit/guard/cancel events, exact bounds and combat queries remain unimplemented. King colors confirmed by user on 0.4.40.

## 0.4.40 — Standalone palette controllers and helper blending

- Resolve RemapPal source/destination pairs at controller execution and keep the SFF source ID on each indexed battle image. Use immutable destination tables for both warm and streamed art.
- Shared helpers and effects follow their owner's map; private ones snapshot it. Explicit Explod destinations still take precedence. Limit each map to eight entries and keep mirrored players independent.
- Support per-tick Trans on actors and helpers, including subtraction overriding additive AIR frames. This does not implement separate Projectile hitboxes, contact, removal, or damage.

## 0.4.39 — Private Explod palette destinations

- Evaluate remappal on creation of character-local Explods with ownpal=1. Keep inherited and common effects separate. ModifyExplod does not reinitialize the private destination.
- Look up SFF2 IDs independently from fighter selection slots; group 1 can also use loaded ACT slots. Limit battle-only preload to the first 1,024 records per archive. Invalid or missing destinations retain existing colors. No new work in roster previews.
- Apply immutable colors to the shared CPU/native pose before blend, including independent indexed sprites. No standalone RemapPal controller yet. King HY visual reproduction is pending.

## 0.4.38 — Rotated effects and layered bursts

- Keep Explod vertical texture mirroring separate from the authored turn.
- Prioritize visible sprites over speculation. Allow eight small outstanding results with a byte watermark and a 24 MiB per-archive supplemental cache.
- Bridge short decode gaps within the same continuous effect only; never extend the simulation or fill intentional blanks.

## 0.4.37 — Cinematic alignment and intro text

- Require overlapping AIR Clsn2 boxes before grounded width separation. Crossing during contact-free cinematic frames no longer displaces the target and its bound effects. Reference: Unleashed playerstate.c Players_Push; Ikemen-GO char.go pushable uses a looser presence check.
- Preserve native resolution for BGPalFX and individual PalFX, applying brightness and color before texture blend encoding. Tinted cache variants use the existing shared budget. AllPalFX, EnvColor and renderer fallback retain the CPU path.

## 0.4.36 — Cinematic helper compatibility

- Preserve Helper and Explod controllers using oversized unsigned decimal pause durations by capping the duration at i32::MAX. Standard expressions retain their original limits.
- Parse redirected expressions in two-component controller parameters, including enemy-relative zoom targets.
- Verify camera helper peaks and release in the optional AkumaHY NEOMAX regression.

## 0.4.35 — Screen-relative super effects

- Resolve Explod back, front, left and right at spawn. Keep screen effects independent of tracking, zoom and shake on both render paths. Explicit stage-edge and player-bound screen effects remain unsupported.
- Honor NoBG and NoFG from fighters and active helpers. Skip stage artwork during fully black background palette effects without suppressing fighters or effects.
- Reserve space for the F1 debug panel instead of obscuring the top of the stage.
- Behavior references: mugen-unleashed cc94cfe (explod.c, gameloop.c) and Ikemen-GO 810e163 (char.go, system.go).

## 0.4.34 — Super camera, palette and NEOMAX compatibility

- Accept root HitDefs with projectile-class attributes, including omitted-state ,AP, without enabling standalone projectiles. Preserve authored custom attacker/victim state transitions.
- Decouple camera tracking from pausebg; include explicitly tracking Helpers, respect nontracking ScreenBound, and resolve Pos X / PosSet X relative to the base camera center. Add bounded presentation-only Zoom, Offset and EnvShake.
- Execute BGPalFX, PalFX, AllPalFX and EnvColor; preserve alpha and use independent global and actor clocks. Non-ownpal Explods inherit their creator effect. Rich transforms use a temporary CPU compositor, not a permanent native renderer downgrade.
- Add original regression fixtures and a local Akuma NEOMAX trace. Exact visual parity, implicit darkening palette groups and full projectile/helper combat remain unverified.

## 0.4.33 — Scripted pause timing

- Separate normal Pause, SuperPause and per-actor hitpause. SuperPause takes precedence, normal Pause resumes afterward; last controller wins per kind.
- Keep root and helper movement allowances, Explod lifetime-based allowances, legacy supermove and end-of-pause command buffering. Stage and automatic camera obey pausebg.
- Implement common/local flash and sound, poweradd, unhittable and legacy existing-target defence multiplier (including the config default). Basic CPU/native darkening is a group-by-root approximation, not full palette ownership.
- F3 refills both meters in the battle workbench. Add pause, command and render fixtures plus a real Akuma level-one freeze trace. See the compatibility notes for unverified behavior.

## 0.4.32 — Intro effects and DP follow-ups

- Reserve bounded intro and special effect frames inside the existing 16 MiB/512-attempt artwork warmup; stream literal upcoming Explods and allow two outstanding decoded frames per archive. Streaming retention stays at 8 MiB; the second in-flight payload can transiently cost up to 8 MiB per unique archive.
- Interpret F-prefixed Explods using the separate shared fightfx timeline and artwork, and preserve mirrored signed rotation. Implement PI and E constants for authored particle angle calculations.
- Apply HitDef snap, mindist and maxdist on accepted direct contact in stage coordinates, with an optional 2D target bind. Legacy pre-1.0 Z parameters, partial-axis timed binding and exact corner/pause sequencing remain incomplete.
- Regression checks for common effects, streaming throughput, math constants, real Infernox intro and Akuma chop/DP from both sides. Full palette effects, AfterImage and global pauses remain deferred.

## 0.4.31 — Hit and guard sparks

- Executes HitDef sparkno, guard.sparkno and sparkxy independently of damage and hit sound. Supports character AIR actions (S prefix), shared fightfx AIR, default Data spark IDs and explicit -1 suppression.
- Spawns only on accepted contact, uses target edge and attacker height, advances through hitpause, and ends after one AIR cycle (600-tick safety limit).
- Bounded 64-effect queue and 16 MiB shared artwork cache; prioritizes literal local actions and streams missing local frames as needed. Missing fightfx artwork does not prevent combat.

## 0.4.30 — Foreign reaction artwork

- Warm bounded literal ChangeAnim2 reaction sprite references using the opponent's AIR and the receiving fighter's SFF before the match starts. Reuse existing 16 MiB/512-sprite startup limits, with a 2 MiB/96-attempt foreign reservation.
- Render authored sprite, priority, and AngleDraw transform; no upright stance substitution for a known cold/missing scripted frame. Genuine missing sprites stay invisible and uncached art uses the existing lazy stream.
- Regression coverage for distinct foreign/native action ownership, missing frames, rotation and authorized Infernox/Akuma mixed grabs.

## 0.4.29 — Throw contact and alignment

- Accept a throw HitDef with only P2StateNo (Infernox state 800), allowing its separate authored ChangeState to select the follow-up.
- Run attacking roots before defenders and apply target binds before the victim state update. Preserve victim PosAdd/VelSet and initialize TargetState on the same tick regardless of slot.
- Implement per-tick Width edge/player reservations and legacy edge-body distance calculations; retain independent camera/framing limits.
- Regression tests for victim-only throws, corner reservation, and both authorized characters in mixed matches.

## 0.4.28 — Paired throws, screen edges and rotated effects

- Accept legacy omitted HitDef state prefix and paired P1/P2 throw state destinations. Root target ownership, TargetBind, TargetState, TargetLifeAdd, TargetFacing, TargetVelSet/Add, TargetDrop and target queries support the authored throw chain.
- Front/BackEdgeDist and Front/BackEdgeBodyDist use automatic camera edges, stage bounds and character width in local coordinates.
- Rotate effects around the translated sprite axis; mirror signed scaling and outer vertical facing consistently in both rendering backends.
- Bounded two-root implementation: simultaneous throw tie chooses P1; Helper/projectile targets, Width, snap, advanced pause, and full priority rules remain incomplete.

## 0.4.27 — Phase 4H3 Helper audio and equal-priority visual ordering

- Helpers issue authored PlaySnd/StopSnd requests using shared root banks and independent entity channel identity; Infernox state 9498 breath cues 0,48 and 901,0–4 are no longer suppressed. Bounded asynchronous requests survive normal Helper removal but are cancelled by matching StopSnd, global StopSnd, or round reset. Match-wide cap of 128 voices protects root channels.
- Legacy normal draw queue sorts lower priority first and later submissions first on ties (MUGEN Unleashed SpriteQueue_Add; Ikemen GO DrawList.draw). Ontop Explods use the separate direct pass. Akuma state 240 rear action 231 shares the body priority 1 and must draw behind it; action 232 priority 10 remains in front.
- Apply HitDef p1sprpriority (legacy sprpriority alias) and p2sprpriority on accepted hits and guards, with defaults 1 and 0. No character-specific script or asset changes.

## 0.4.26 — Phase 4H2 source-audited visual Helpers and effect compatibility

- Independent normal Helper state, animation, variables, parent/root redirections, root-wide NumHelper and owner-specific NumExplod. Nested spawns, BindToRoot/Parent, ParentVarSet/Add, DestroySelf, AngleDraw and invisible flags use the existing bounded scheduler and sprite streamer.
- Legacy failed Helper reads supply the numeric zero payload (no fabricated entity or redirected assignment). This restores Infernox's authored action 8012 aura and idle ChangeAnim instead of the old idle workaround.
- Explod random offsets, default ID zero, MUGEN 1.1 default world anchor, legacy ModifyExplod position-group locking and acceleration while bound.
- Helper cap 32/root, 64/match; per-helper evaluator and persistence, shared immutable program and artwork, independent entity lifetime. Visual only; attacks, hitboxes, target relationships, palette effects, screen anchors, helper audio and Pause/SuperPause are not complete.

## 0.4.25 — Phase 4H1 character-local visual effects

- Owner-scoped Explod, ModifyExplod, RemoveExplod, ExplodBindTime and NumExplod, with finite/held AIR lifetime, stage movement and P1/P2 binding.
- Character-local asset streaming, selected palette, facing, scale and 2D angle, normal/additive/subtractive blending, StateDef and controller SprPriority, and ontop ordering above foreground in both renderers.
- Bounded 64 per root / 128 per match pool, no independent hitboxes; unsupported fightfx, screen-space, 3D rotation, advanced palette effects and Helpers remain deferred.

## 0.4.24 — Legacy HitDef aliases and animation-element queries

- Recognize CNS HitDef reaction and hit types by their initial letter, including med/heavy and mixed-case abbreviations. This restores King HY states 210 and 240 without changing character assets or damage.
- Out-of-range AnimelemTime indices on a known animation produce the legacy numeric zero rather than aborting the controller. This restores the authored velocity-stop comparison in King HY state 240; valid element timing and unrelated errors remain unchanged.
- Synthetic and optional local character regressions cover both attacks, their normal hit reactions, and a missed hard kick that no longer slides forward indefinitely.

## 0.4.23 — Phase 4G scripted battle audio

- Author-driven PlaySnd and StopSnd, including own/common SND references, 32 channels per root, low priority, loops, volume scale, initial stereo panning, and bounded frequency playback.
- HitDef hit and guard cues fire at accepted contact, not on arming. Missing or invalid sound references never suppress an attack. Common SND comes from the selected motif fight definition.
- Existing lazy SND cache, bounded mixer, worker thread and reset behavior are retained. Global StopSnd -1 stops both roots without stopping BGM. Helpers, SndPan, lifebar cues, and exact legacy mixer parity remain deferred.

## 0.4.22 — Phase 4F3 direct custom opponent reactions

- Direct HitDef p2stateno and p2getp1state can select the attacker or defender state program; guarded contacts remain ordinary guard states.
- Separate state ownership and AIR ownership, ChangeAnim2 with the actor’s own SFF, and SelfState return to the actor’s own program. Foreign state execution has separate bounded persistence storage; own -2 remains active while -3/-1 are suspended.
- LifeAdd uses the actor’s life and defence, including absolute and kill options.
- Infernox CD (state 500) can actually hit and execute the custom reaction chain. Helpers, Pause, EnvShake, full throw ownership, and mixed-localcoord foreign state parity remain deferred.

## 0.4.21 — Phase 4F3 legacy hires stage scrolling

- Correct background camera and clip displacement in legacy high-resolution stages. A hires layer with delta=2,2 moves with world axes, rather than twice as fast.
- CPU previews and native battle rendering use the same corrected projection. Non-hires scrolling remains unchanged.
- Regressions cover world-aligned terrain, distant parallax motion, clipping, camera elevation and zoom. The reported stage DEF was inspected; its SFF was not supplied for visual comparison.

## 0.4.20 — Phase 4F3 camera and recovery verification

- Support legacy Const240p/480p/720p coordinate conversions using character localcoord, including the shared fall-animation condition.
- Separate startzoom from the automatic zoom limit; account for horizontal tension and vertical tension mode, ease viewport motion, retain hard fighter visibility limits without translating world positions.
- Restore authored vertical bounds in automatic view while retaining the old manual diagnostic floor limit.
- Optional real King/Happy Balrog CD knockdown recovery regression: no live script diagnostics in this trace. Stage-specific projection/parallax still requires the actual stage DEF and comparison.

## 0.4.19 — Phase 4F3 SelfState recovery fix

- Execute root-owned SelfState transitions with authored value, ctrl and anim parameters; retain a separate operation for future external state ownership.
- Regression: finish an authored get-up animation in state 5120 via SelfState, returning to controllable idle. The shared local screenpack CNS uses this controller.
- No character modifications or forced idle timeout; full custom/throw state ownership remains pending.

## 0.4.18 — Phase 4F3 compatibility audit

- Infinite AIR AnimTime, controller persistence and hitpause scheduling aligned to legacy reference behavior.
- Correct signed P2BodyDist X, including overlapping and crossed-up opponents.
- Hit flags, vulnerability masks, hit IDs/chains, incoming damage lifetime, force-stand defaults and guard posture corrected for supported direct combat.
- Preserve completed command buffers through hitpause while held-input queries honor release.
- Document source references, remaining differences and regression strategy. No new dependencies or asset changes.

## 0.4.17 — Phase 4F3 guard and blockstun

- Hold away/down-away for standing/crouching guard; air guard respects authored guard flags. AttackDist and InGuardDist control native guard readiness.
- Evaluate chip damage, guard pause, recoil, blockstun, control time, power and guard.kill independently from direct hits; expose MoveGuarded and GetHitVar(guarded).
- Use existing common guard reactions (120–155) and engine-owned guard-end exit. No substitute animations or asset changes.
- Log BLOCK separately from HIT, preserving existing controls. Synthetic regression and optional real Akuma HY guards; projectile and helper guards, full KO/round lifecycle and priority remain deferred.

## 0.4.16 — Phase 4F2 state-entry compatibility

- Accept one-component StateDef velset expressions, preserving the unspecified Y velocity.
- Supply optional legacy movement/friction/bounce/recovery constants at the character local-coordinate scale, without overwriting authored values or accepting unknown keys.
- Reproduce the user-provided Akuma HY normal attacks, roll, crouching attacks, CD knockdown and sweep recovery through his actual state scripts. Character assets are not included.

## 0.4.15 — Phase 4F2 knockdown and recovery

- Native common-state 5110 countdown and authored 5120 get-up; dead fighters never enter automatic recovery. Use the character's liedown.time, preserving shorter repeated-fall countdowns.
- Store incoming fall data, CanRecover, fall GetHitVar fields, HitFallSet/Vel/Damage, PosFreeze, and standard trip reaction requests. Landing damage is consumed once.
- Includes the 0.4.14 startup/control cleanup in a single patch from 0.4.13. Akuma HY behavior still requires his authored character files for reproduction.

## 0.4.14 — Phase 4F2 battle startup and test isolation

- Automatically start authored round timing and direct combat; Enter skips intro into active combat. No visual-motion or combat-off UI mode.
- F1 compact debug inspector, F2 collision boxes; remove legacy camera, audio audition and mode shortcuts. Keep automatic renderer fallback and menu audio settings.
- HP/power always visible, hit events logged. A failed character program reports a load error instead of silent placeholder movement.
- Reserve timestamp-based integration fixtures exclusively with an atomic sequence to avoid Windows parallel test collisions. Exercise concurrent fixtures and a real hit in the SDL dummy workbench.

## 0.4.13 — Phase 4F2 direct combat foundation

- Optional F1 two-root combat workbench with life/power display, authored HitDef and AIR collision checks.
- Basic hit flags, immunity slots, damage, hitpause, state transitions, hit feedback queries, and simultaneous trade resolution.
- Synthetic combat regressions and optional local-content smoke test; no asset changes or dependencies. Full combat compatibility remains unfinished.

## 0.4.12 — Phase 4F1 dodge and short-hop compatibility

- Read first ordinary CNS/CMD key within a script section; retain every repeated trigger row.
- Single-step held-only command predicates expire on physical release, independent of the default command buffer; taps and mixed motion inputs keep their buffers.
- Testament's authored forward/backward dodge velocities now execute; Momoko's quick Up release selects her short-hop animation and launch speed without changing gravity.
- Synthetic and optional real-character regressions; no dependencies or character-file modifications.

## 0.4.11 — Phase 4F1 animation artwork hotfix

- Prioritize compiled animation references and alternate normal attacks, including Infernox action 201.
- Bounded per-fighter asynchronous runtime sprite streaming with stable GPU bitmap identities; keep original animation timing.
- Distinguish absent artwork from deliberately blank frames and render valid partially prepared actions.
- No edits to character files or new dependencies.

## 0.4.10 — Phase 4F1 camera and idle hotfix

- Decouple camera framing from live actor positions; authored tension, upward follow and bounded zoom.
- Static world-space screen separation constraints trim outward movement, not the idle opponent. Root ScreenBound/movecamera support and manual-view independence.
- Recover a verified stance only on state-0 entry when helper-dependent ChangeAnim cannot execute and no authored animation selection supersedes it.
- Synthetic regressions and optional mixed Infernox/Orochi first-round and movement test. No new dependencies or content changes.

## 0.4.9 — Phase 4F1: scripted first-round initialization

- F12 first-round lab, distinct from the immediate F9 workbench; fixed-tick pre-intro, intro, fight call and active phases.
- Motif fight.def round waits, shared AssertSpecial intro hold, TeamSide query and delayed control release.
- Real multi-tick authored StateDef 5900 chains; stage spawn restoration; standard intro AIR actions prioritized within existing bounds.
- Compatibility schedule audit and deterministic synthetic/real character regression. Helpers, effects, fight announcements, KO and later rounds remain pending.

## 0.4.8 — Phase 4E3: AIR loop boundary timing

- Use the pre-wrap action time for AnimElem and AnimElemTime, consistent with AnimTime; do not change render pacing.
- Synthetic launch/gravity/landing regression and actual mirrored Orochi-HY double-back regression, with different palettes.
- No new dependencies, forced state changes, or changes to character files.

## 0.4.7 — Phase 4E2: configured idle stance and restoration

- Execute bounded pre-round 5900/5901 configuration in the F9 lab, with actual PalNo, RoundsExisted and VarRangeSet. Stop before intro; preserve configuration state.
- Apply legacy default StateDef type/move/physics unless explicitly unchanged; recover the numeric duration of an AIR frame with a glued duplicate action header.
- Narrow default-palette preview probe for variable-conditioned idle actions. No per-palette portrait variants yet.
- Local Orochi-HY regression covers movement, all six ground button inputs and idle return across sampled palettes; original character files unmodified.

## 0.4.6 — Phase 4E1: state scheduler and native movement compatibility

- Native input requests authored common locomotion states; selected movement flags, velocity constant aliases, air-jump edge/count, and bounded StateDef initialization.
- Independent negative passes, same-tick positive state chains and landing execution, shared per-tick work/transition limits.
- Frame alignment for rendering/boxes, AnimElemNo, entry facep2/poweradd and two-root name/team queries; debug panels hidden unless explicitly requested.
- Cadio/Infernox script movement regression; round/intro, helpers, hits, advanced controller semantics and complete compatibility remain pending. No new dependencies or roster changes.

## 0.4.5 — Phase 4E: movement physics and AIR geometry

- Authored gravity and standing/crouching friction, floor crossing and StateDef 52 entry, explicit VelMul/Gravity/Turn/PlayerPush.
- Grounded body separation with stage bounds, mixed-localcoord body distance, grounded automatic facing, neutral unfocused command buffers.
- AIR Clsn1/Clsn2 defaults and overrides; F10 debug geometry and overlap reports only. No hit resolution, damage or helper simulation.
- No new dependencies or installed content changes.

## 0.4.4 — Phase 4D: opt-in live state lab

- Independent state/animation clocks, variables, command-backed triggers, bounded
  supported state controllers, negative-state passes and deterministic reset.
- F9 toggles live execution; per-player state/animation/control and fallback
  status, source-located warnings and periodic execution statistics.
- Worker-prepared, bounded shared action sprite cache; no new dependencies,
  no combat/AI execution or changes to installed content.

## 0.4.3 — Phase 4C compatibility correction

- Recover a single valid button followed by whitespace and an isolated dash
  in CMD remaps. Report recovered rows separately from rejected definitions.
- Invalid remap rows now disable only commands using the affected authored
  button in that script file, not unrelated definitions or other script files.
- Preserve authored content and report exact source lines; do not silently
  reinterpret arbitrary suffixes or impossible command sequences.

## 0.4.2 — Phase 4C: command recognition

- Compile authored CMD sequences into shared immutable banks, with independent
  per-player fixed-tick motion prefixes, charge counters and buffered names.
- Support taps, holds, releases, directional families, chords, strict
  successors, timing overrides/defaults and button remaps.
- Route keyboard and two stable gamepad slots; clear pending input on focus
  loss or device removal. F8 displays/logs command recognition.
- Add read-only roster command audit, per-character name report and bounded
  deterministic input trace. No live state-controller execution yet.

## 0.4.1 — Phase 4B: compiled expressions and grouped triggers
- Bounded original expression compiler/evaluator; arithmetic, string comparisons, intervals, typed variables, deterministic RNG, math, conditional and legacy query syntax.
- Context adapter for game-dependent queries/redirections; missing bindings fail explicitly. Numeric cns constant metadata and grouped triggers.
- Deduplicate compilation per selected fighter on asset worker; mirror sharing, memory/step limits, source diagnostics, F2 status and roster audit.
- Synthetic console evaluation only; controller parameters/gameplay execution pending. No new dependencies.

## 0.4.0 — Phase 4A: character script importer
- Bounded, read-only DEF-driven CNS/CMD/ST loader, including unconventional extensions, repeated file references and root-contained common-state lookup.
- Source-backed ordered script records, duplicate state IDs, signed special states, trigger groups, command alternatives and typed command syntax.
- Legacy text decoding, recoverable header diagnostics, per-character and roster-wide audit CLI. Selected packages load with battle assets; mirrors share immutable data.
- No script execution, new dependencies or changes to the original content.

## 0.3.2 — Phase 3C: streaming battle audio
- Stage music, sample loop points, independent music/effects levels, pause/resume/reset and safe missing-file handling.
- Indexed SND banks, separate cancellable cue loader, shared 24 MiB decoded clip cache, typed 32-channel mixer and audition controls.
- Pinned pure-Rust Symphonia decoders and static SDL device conversion. No external audio DLLs or gameplay sound-controller execution.

## 0.3.1 — Phase 3B: native texture renderer and camera
- Native SDL geometry and source-resolution texture cache; normal/add/AS/sub blends, clipping, tiling, parallax, mirror palette keys and CPU fallback (F4).
- Automatic horizontal tracking, screen/player limits, stage-authored zoom, F3 manual camera with safe downward pan, separate workbench viewport and precise battle frame pacing.
- Decoding remains on a cancellable loader; fixed ticks and rendering share the UI thread. No new DLLs or combat/audio implementation.

## 0.3.0 — Phase 3A: battle rendering workbench
- Match Review launches a same-window, cancellable native-sprite workbench with selected fighter palettes, shared mirror assets, stage start positions, AIR idle clocks, world-facing/axes, literal character size scaling, and background/foreground draw passes.
- 60 Hz bounded worker with a 320x240 aspect-preserving CPU reference compositor, static background and camera invalidation, SDL texture presentation, pause/step/reset and visual movement controls.
- Existing menu/preview caches remain bounded. No new dependencies, content edits, combat simulation or battle audio in this increment.

## 0.2.9 — Phase 2E: legacy portrait-first palette ownership
- SFF1 character palette selection prefers the base stance (0,0) owner, or the first available group 0 owner, instead of assuming the first archive record belongs to the fighter. Independent portrait/effect palettes remain untouched.
- Preserve authored duplicate ACT slot aliases and SFF2 behavior. No new dependencies or asset edits.

## 0.2.8 — Phase 2E: cache and preview responsiveness
- Share one bounded indexed stance animation across all valid palettes for each roster slot; palette swaps reuse the playback clock and texture. Independent RGBA artwork keeps authored colors.
- Keep a budgeted warm idle pose after eviction, prefetch initial roster slots and avoid unrelated static portrait flashes during pending animation work.
- No new dependencies. Cold loads, legacy palette ownership edge cases and real GPU/Windows timing still require roster validation.

## 0.2.7 — Phase 2E: character palettes
- Legacy ACT and named SFF2 palette import, deterministic defaults, per-player selection and preview-specific color cache identity.
- Read-only local content; no stage cache invalidation or new dependencies. Combat palette controllers remain pending.

## 0.2.3 — Phase 2D.1: priority preview loading
- Shared byte-budgeted SFF metadata cache, positional header reads and indexed-pixel sampling.
- Parallel preview workers, replaceable prioritized queue, nearby page and title warmup, cooperative cancellation.
- Versioned disposable disk cache, bounded GPU uploads and timing/cache/process-memory reporting.
- No added dependencies. Full stage composition and real-roster Windows latency validation remain pending.

## 0.2.2 — Phase 2C: lazy portrait and stage artwork
- Seekable SFF V1 PCX and V2 sprite/palette reader; RLE5/LZ5 preview decoders, bounded raw/PNG truecolor imports.
- Progressively load visible roster portraits plus selected large image, representative stage image and match-review art.
- Manifest display names, stale slots preserved, one asynchronous worker and 8 MiB preview texture cache.
- Increased narrow sprite dimension cap to 8192 while retaining 4 Mi-pixel area limit.
- No additional dependencies or asset files. Rust/Windows validation for this increment pending.

## 0.2.1 — Phase 2B: original animated match hub
- Local title scene layer and AIR frame import with bounded animation timing, flat parallax fallback, tiling, palette previews and GPU cache.
- Original title menu, two-fighter/stage selection and static match review; stale/empty/unlisted slots preserved and disabled.
- Local SND PCM menu cues, session options, and retained content studio/diagnostic modes.
- No new dependencies. Rust/Windows validation still pending for this increment; no playable combat or exact screenpack rendering.

## 0.2.0 — Phase 2A: first content import
- Read-only CFG/DEF and ordered roster/stage index, relative root-constrained lookup, missing entries retained.
- SFF 2.00/2.01 metadata, palette/sprite links and indexed raw/RLE8/PNG preview.
- Distinct content studio with one preview texture, inventory CLI and preserved diagnostic fallback.
- Original fixture tests; no additional dependency or runtime DLL. Native Rust/Windows validation remains pending.

## 0.1.0 — Phase 1 diagnostic foundation
- Independent Rust workspace with pinned toolchain and dependency lock.
- SDL3 static-link prototype and original pixel-marker diagnostic.
- EXE-relative content path discovery, inspect CLI, bounded fixed-step simulation and headless fingerprint.
- Keyboard/gamepad/windowed mouse input, debug pause/step/reset, viewport mapping, fullscreen toggle.
- Diagnostics and Windows process memory sampling with engine-owned log.
- VS Code tasks, native Windows release build, dependency audit, smoke-test workflow.
- Not implemented: legacy data parsing, playable fights, game modes, previews, gameplay scripting, audio mixer or release acceptance on the user's PC.
