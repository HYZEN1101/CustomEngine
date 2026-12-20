# Legacy-format compatibility: independent Rust runtime

Reference snapshots studied:
- MUGEN Unleashed, https://github.com/zxmarcos/mugen-unleashed, commit cc94cfe.
  Behavioral reference only: char.c, playerstate.c, statedef.c, trigger.c and
  globals.c. Decompiled proprietary code does not provide a blanket license
  to copy or redistribute the original engine; no such code is included.
- Ikemen GO, https://github.com/ikemen-engine/Ikemen-GO, commit 0319e5b.
  MIT-licensed engine implementation; especially char.go, compiler.go,
  bytecode.go and anim.go. MIT notice retained in third-party-notices.txt.
  Used to cross-check movement selection, state flow, timing and aliases.
- User-supplied Cadio and Infernox scripts, read locally without modifying
  originals. They are not included in this patch or executable.

The Rust scheduler is independently implemented. Neither reference is a
linked dependency or bundled engine. The target remains a single executable
that loads the user's authorized content. Neither reference alone establishes
exact compatibility; behavior must be checked against real legacy content.

## Scope of this pass

- Authored common StateDefs, not hardcoded walking speed or graphics.
- Controller ordering, transition chains, state-entry overrides and
  display-clock alignment. Limits (64 script transitions, 2,048 controller
  visits, 65,536 expression steps per actor per tick) are explicit safety
  choices; legacy pathological behavior is intentionally not reproduced.
- Two-root single mode only; names and partner presence use actual loaded
  metadata/root count. No multiplayer/team simulation or fabricated helpers.
- Velocity aliases cover common authored movement data. Other constants,
  localcoord rounding, exact AIR edge cases, trigger evaluation/persistence,
  collision push and scheduling are still subject to future parity tests.
- Infernox uses an intro-spawned helper to choose its idle animation. This
  milestone does not fake the helper, skip its guard, or force animation 0.

## Testing

Run cargo test as usual. Optional read-only local script test (PowerShell):
    $env:CE_COMPAT_ROOT = "C:\Your\KOFM Selected Roster"
    $env:CE_COMPAT_DEF = "chars\Cadio-CKOFM\Cadio-CKOFM.def"
    cargo test --locked --target x86_64-pc-windows-msvc --test state_runtime real_roster_locomotion -- --ignored --nocapture

Set CE_COMPAT_DEF to the actual relative DEF path for Infernox to repeat.
This particular regression traces 12 neutral ticks, fixed forward/backward
holds, release, crouch and jump/landing. It assumes a controllable character
with authored common states. It does not test hits, helpers, full battle
lifecycle or GPU rendering. F9 in the workbench enables live simulation;
F2/F8 show state and command traces, F10 shows geometry.

Next: audit unsupported-controller and trigger coverage; implement round/intro
execution and helper lifetime, entity-owned clocks and redirects; then
evaluate hit/guard resolution, pauses, custom states, effects and AI against
both references and representative local content.

## 4E2 follow-up: configuration-dependent idle

Both reference engines start a round at StateDef 5900. The lab now
executes the immediate 5900/5901 chain before bypassing intros. This
covers a subset of first-round configuration, not the full lifecycle.
The StateDef S/I/N defaults and VarRangeSet range defaults were checked
against Unleashed statedef.c/sctrl.c and Ikemen GO compiler/runtime.
AIR numeric-prefix handling was checked against Unleashed anim.c; the
specific glued-header recovery does not modify the original AIR or
deduplicate normally repeated animation frames.


## AIR trigger clock (4E3)

Cross-checked the finite-loop timing of both reference snapshots:
the action end is observable by the trigger phase before the animation
update wraps the timeline. The independent Rust timeline now distinguishes
that trigger boundary from the displayed frame. A loop-start element
therefore does not spuriously report elapsed zero when it wraps, but
later element starts remain visible. Finite AnimTime=0 still reports
each end of cycle. Held animations and rendering are unchanged.
The Orochi-HY StateDef 105 backdash regression exercises the real CMD
double tap and authored motion, gravity and landing on both roots.
This is a targeted finite-loop fix; other AIR edge cases and combat
triggers remain subject to compatibility tests.

## Round and entity lifecycle audit (4F1)

Target is MUGEN's observable first-round state machine. References are
the pinned local snapshots listed above, not runtime dependencies.

| Observable behavior | Unleashed reference | IKEMEN reference | Rust coverage |
| --- | --- | --- | --- |
| First-round reset and initial state | matchload.c Round_Reset | system.go reset | 5900 requested on both roots, selected palettes intact |
| RoundState zero until start wait | round.c Round_RunState | system.go roundState/stepRoundState | F12 fixed-tick clock |
| Intro assertion | round.c Round_RunState, sctrl.c AssertSpecial | system.go stepRoundState | reset shared quiet countdown using previous tick's assertions |
| Fight call/ordinary control | round.c Round_RunState, matchload.c Round_PlacePlayers | system.go stepRoundState | MUGEN: state 2 starts at fight call, Ctrl released after ctrl.time |
| Intro skip | round.c Round_RunState | system.go intro skip logic | F9 separate immediate lab, not exact skip |
| Player update ordering | round.c tick update loops | char.go character action scheduler | existing deterministic root order; attack-first/child ordering still pending |
| Helper creation | helper.c Helper_Create | char.go newHelper/helperInit | not implemented |
| Destruction, recursive children | helper.c Helper_Remove | char.go destroySelf | not implemented |
| NumHelper, ID resolution | trigger.c helper-related cases | char.go numHelper/helperTrigger | zero actual helpers; entity redirection pending |
| Round end and later-round reset | round.c/matchload.c | system.go stepRoundState/reset | not implemented |

Round-state transitions occur before the root update frame; the intro
assertion is collected independently on both roots, then consumed before
the next tick. The fight call restores spawn positions, zero velocity and
initial facing. At control release, the engine enables Ctrl and requests
own StateDef 0 only if the actor is not already there. The existing
per-actor limits, negative passes and positive-state transition chain
are unchanged. An explicit minimum one-tick initialization window,
zero-duration intro assertion hold, 36,000-tick configuration bound and
defaults 30/70/30 are diagnostic safety/fallback decisions, not asserted
byte-for-byte parity. No round timer or win handling exists.

The next entity pass needs a bounded stable-ID arena, separate root and
parent ownership, shared immutable runtime programs/assets, independent
helper state/animation/variable/persistence and RNG clocks, deterministic
same-tick spawn scheduling under one total budget, proper helper-ID vs
entity-ID lookup, and removal visible immediately to later NumHelper
queries. Actor destruction must release links and optionally recurse;
do not substitute fake helper counts or force idle animation when a
helper-dependent guard fails. Helper rendering, binding, hit/target and
effects semantics will be validated separately.

Tests: synthetic exact 20-tick first-round phase trace with a delayed
5900 entry, different intro durations on both roots, palette variables,
spawn reset, control delay, post-release CMD and deterministic restart;
zero/malformed/extreme timing fixture; local Orochi-HY mixed palettes
with real state 191, return to control, previous movement/backdash and
attack regressions. The SDL dummy test covers F12, pause-step, R and F9
plus motif timing resolution. This proves internal regression behavior,
not tick-by-tick execution against an original executable.


### Camera and helper-dependent root idle (0.4.10)

Cross-checked stage camera behavior and screen-bound responsibilities
against the local MUGEN Unleashed camera.c, matchload.c and playerstate.c
behavioral reference, and Ikemen GO camera.go and bytecode.go. No
decompiled code is included. Root physics owns stage axes; the view
consumes those axes, never feeds camera positions back into simulation.
Tension, floortension, verticalfollow, stage bounds and zoom ranges guide
framing. ScreenBound is per-tick, with separate movecamera X/Y flags;
the current two-root approximation uses a static maximum viewport
separation and stage-axis bounds, not exact legacy Width edge,
version-specific off-stage, advanced vertical tension or helper rules.

Infernox's StateDef 0 has no explicit anim and its idle ChangeAnim
requires Helper(824). With helper execution pending, the controller
fails rather than selecting its stance; the root may otherwise retain
its intro or movement animation. A one-shot fallback to the selected
stance only on entry to idle, after this exact unavailable-helper error
and only in the absence of an authored animation choice, restores
display/runtime animation consistency. It does not fabricate helper
queries or permit other helper-dependent controllers. Full helper
execution will supersede this workaround.


### Animation artwork (0.4.11)

Infernox state 200 selects AIR 200 or 201 according to opponent distance. The original startup art planner omitted ChangeAnim-only variants when its 96-action cap was reached, despite correct runtime state transitions. Preload compiled result branches and stream true current-frame sprites when a dynamic action is cold. No animation IDs are overridden or guessed. Missing source sprites remain diagnostic; first-use cold art can arrive after its first frame. Native textures use unique bitmap identity to avoid stale textures after LRU eviction.

### Duplicate scalar parameters and held predicates (0.4.12)

MUGEN Unleashed's local ini.c / statedef.c reference and Ikemen GO's
IniSection parser both select the first ordinary parameter occurrence.
The CNS/CMD importer previously returned the last value. Authored
duplicate velocity initialization must therefore retain the first value,
while repeated trigger rows remain conjunctive within their group.
This change applies to script scalar lookup and indexed command defaults,
not generic motif DEF lookup or an overhaul of constants import.

MUGEN's cmdinput.c renews a single held input predicate for one tick;
Ikemen also forces hold-only buffers to one tick. The independent runtime
now uses one tick for any single-step hold-only chord, even when the
CMD defaults declare a longer buffer. Buffered taps, release commands,
and mixed motion chords retain their existing behavior. This change does
not implement hit-pause or all multi-step hold semantics.

Local Testament-HY states 700/710 had duplicate velocity assignments
(positive/negative movement followed by zero). The prior build advanced
the animation but had zero displacement; the corrected build moves in
the authored direction on the first tick, applying its friction afterward.
State 720 stays stationary. Momoko's Ptan common state 40 chooses a short
hop on early Up release. Her gravity remains the authored .44. The patch
restores the distinction between tap and held jumps. The authored -2
variable writes still follow -3, so no fabricated extra acceleration is
applied. Actual hit immunity and visual effects are outside this phase.

### Phase 4F2 independent direct-contact pass

Behavioral study of the two local reference snapshots cross-checked collision
eligibility, HitDef state lifetime, hitpause, and GetHitVar timing. The original
Rust implementation uses a bounded two-root snapshot and two separate passes
for attacker rewards and defender reactions. Unlike a complete runtime it
does not yet implement hit priorities, guard, target lists, ReversalDef,
throws, helpers, projectiles or custom state ownership. No proprietary
code or data is copied. Authored common hit states execute through the same
scheduler as other states; unavailable controllers remain diagnostic.

### Phase 4F2 startup hotfix (0.4.14)

Battle entry now creates one live combat runtime automatically, with the
authored startup phases; Enter skips the intro by restarting active combat
using the existing bounded configuration bootstrap. Neither F1 information
nor F2 collision boxes alters simulation. The visual-only movement test
remains an internal renderer regression harness, not a playable UI mode.
Parallel test directories are allocated with atomic serials and exclusive
creation; this eliminates the coarse clock-resolution collision pattern
possible on Windows. This is not a change to hit priority, guard, helpers
or other deferred compatibility features.

### Phase 4F2 knockdown recovery (0.4.15)

Independent review of the local reference implementations' common-state update
behavior established that 5110's countdown and automatic change to 5120 are
engine-owned, not necessarily specified in common CNS. The runtime now updates
that countdown after authored controllers; actual 5120 initialization and exit
remain authored. A life-zero actor never takes the native get-up path. Stored
fall velocity, recoverability, duration, fall damage and count are available
to the author through standard fall operators. PosFreeze preserves position
without stopping state/animation time. Repeated bounce timing is tracked;
full down-hit routing, fall defence multipliers, guard, KO round resolution,
helper and projectile mechanics remain incomplete. No character files are
modified.

### Phase 4F2 state entry (0.4.16)

The local behavioral references both permit a single StateDef velocity
component, leaving the other component unchanged. Treating every such state
as invalid blocked legitimate commands before any action or HitDef executed.
The original Rust parser now compiles the supplied component independently.
Optional movement/friction/bounce and recovery constants omitted by legacy CNS
files are resolved using MUGEN's default values (dimensioned values follow
the character's local width; multipliers remain dimensionless). Explicit
character values still take precedence. The user-provided Akuma HY script
regression confirms five standing attacks, roll, four crouching attacks, and
authored CD/sweep recovery. This does not implement special-move projectiles,
helpers, throws, audiovisual effects, or all other missing controllers.

### Phase 4F3 guarding (0.4.17)

Behavior was cross-checked against both local reference engines: attack
proximity and guard readiness are separate; ordinary hit feedback is distinct
from guard contact. The engine requests existing authored guard states, stores
independent guard reaction fields, and automatically leaves state 140 once
its finite animation completes. Guarded direct strikes do not trigger fall
or increment normal hit counts. Default guard distance follows the character's
local coordinate scale. Character content is read-only. This phase covers
two-root direct strikes, not projectile/helper attacks, guard-impact effects,
complete KO handling, reversal/priority or custom hit-state ownership.

### 0.4.19: root-owned SelfState

The King/Happy Balrog test recording showed King stuck in state 5120 with control disabled. The supplied common CNS uses SelfState for its animation-complete exit. Previously this controller was classified as unsupported. Both reference engines implement SelfState as a return to the actor’s own state definitions (Unleashed sctrl.c, Ikemen bytecode.go and char.go). Our two-root runtime now executes it through the same validated state-request path as ChangeState, with a distinct operation for future custom-state ownership. The regression uses an independent authored knockdown/get-up fixture; King’s own DEF and AIR were not supplied.

### 0.4.20: camera and real roster recovery

The supplied King and Happy Balrog scripts plus the screenpack common CNS reproduce a successful CD attack (Balrog state 300, 100 damage) and King returning from 5120 to state 0. Const240p/480p/720p are evaluated from the authored local width divided by 320/640/1280 respectively (Unleashed trigger.c, Ikemen char.go constp). The battle camera now treats startzoom as the initial zoom, uses authored horizontal tension when framing and vertical tension mode when enabled, and eases view motion without modifying the simulation axes. This is a bounded independent camera algorithm, not exact legacy edge timing; stage-specific artwork, parallax, or unusually authored zoom bounds still need a real stage comparison.

### 0.4.21: legacy hires background camera units

The supplied green power yg stage DEF uses hires=1 and delta=2,2 for terrain and animated effects. Both reference engines (Unleashed camera.c Stage_UpdateBgCamera and bg.c Bg_SetCamera; Ikemen stage.go background drawing) account for half-density BG displacement in these stages. Previously only sprite positions and sizes were halved, so camera-relative floor displacement was twice the fighter displacement. The shared CPU/native projection now scales BG delta and window motion consistently. Non-hires stages retain their existing projection. Subpixel rounding, explicit stage scale overrides, and exact camera/zoom behavior remain incomplete; the actual stage archive was not available for pixel comparison.

### 0.4.22: direct custom hit states

Infernox state 500 declares P2stateno=510, so disabling all custom HitDefs prevented contact. Unleashed playerstate.c and sctrl.c distinguish custom state assignment, ChangeState, SelfState and ChangeAnim2. Ikemen char.go and bytecode.go likewise distinguish state program and animation owner. This implementation supports direct root opponent reactions (not P1stateno/throws/projectiles), default P2GetP1State, explicit own-state reactions, separate controller persistence, preserved own -2, and foreign AIR against the defender’s own sprite archive. A local Infernox/King regression exercises 500 -> (510,8002) -> King’s 5110/5111,5120,0 and 20 life lost (50 authored damage with attack=20, plus 10 absolute LifeAdd). Helpers, pause controllers, effects, custom target binding, and cross-localcoord foreign physics are still incomplete.

### 0.4.23: direct combat sound

The CNS scheduler queues bounded, ordered sound requests to the existing
asynchronous audio worker. Character SND is the acting root's archive;
F-prefixed sound references resolve the motif fight.def's common.snd.
Unprefixed PlaySnd selects the character archive, while unprefixed HitDef
hit/guard references select the common archive. Negative groups suppress
the cue. The original combat state and damage calculation do not depend on
sound availability. Channel -1 uses a separate bounded automatic pool;
StopSnd -1 stops both roots' effects, not the streaming stage BGM.

Reference behavior checked against the legacy PlaySnd/StopSnd and direct
contact control flow and IKEMEN's equivalent sound handling. Exact sound
timing is not frame-identical: cold decoding and the device playback queue
are asynchronous. Frequency playback uses bounded nearest-sample stepping,
initial pan uses the last camera position, legacy volume is evaluated but
does not set gain (volumescale does), and gain is capped at 100% for safety.
Sound playback after a state transition is not yet affected by helper
ownership or time-freeze controllers. SndPan, SoundVar, lifebar/system
announcer cues, KO echoes and helper/projectile sounds are not implemented.

### 0.4.24: legacy reaction aliases and absent animation elements

CNS HitDef reaction types and ground/air hit types accept legacy first-letter
keywords, in line with both reference engines. Out-of-range AnimelemTime
indices in an otherwise available animation now supply numeric zero to the
expression evaluator, matching the explicit numeric comparisons in the
reference engines. This is a bounded numeric approximation of the legacy
bottom value, not a global undefined-value implementation. Missing animations
and invalid ChangeAnim elements still fail instead of becoming zero. King HY
uses an out-of-range element 35 for a velocity stop in action 240 (10 elements).
The compatibility behavior executes its authored stop; it does not invent
new movement values, alter the character files, or add generic attack friction.

### 0.4.25: character-local visual effect entities

Separate per-owner Explod collection with explicit lifetime and bind clocks, queried by owner and optional ID. Finite AIR cycles end the default -2 lifetime; held frames persist; -1 lives until removed. The current match supports P1/P2 and unbound world positions, selected character palettes, and basic transparency. The pool is capped at 64 per root and 128 total, with no reliance on fully decoding the archive. Effects remain visual only (no hitboxes). This is an independent implementation of the documented controller interface, not complete compatibility; common fightfx, screen/edge anchors, 3D angle, random offsets, dynamic palette effects, and global Pause/SuperPause interaction are not implemented.

### 0.4.26: normal visual Helper entities and legacy Explod semantics

Reference audit: MUGEN Unleashed `helper.c` Helper_Create/Helpers_Count/Helper_Find,
`playerstate.c` special-state gating, `trigger.c` Trigger_RedirectFailed,
`expr.c` numeric comparisons, `explod.c` creation, acceleration and ownership,
and `sctrl.c` default controller parameters. Ikemen GO `bytecode.go` Helper
redirection, numeric Undefined conversions and eq/ne, legacy Explod creation and
ModifyExplod, and `char.go` actionRun and effect update. Original Rust code
implements these selected behaviors; no reference-engine code is distributed.

The failed Helper read previously rejected the whole controller. Both consulted
references produce an absent/undefined numeric payload of zero for ordinary
comparisons. The current live context uses a numeric approximation for missing
Helper reads only; assignments to absent entities are still rejected, and a
complete undefined type (including special interval semantics) remains pending.
Local Infernox regression: Helpers 9500 and 9501 persist, nested Helper 9498
executes action 8034, and root Explod 8012 appears without changing scripts or
forcing a character-specific animation. The old missing-helper idle recovery
counter is retained for diagnostics but normal authored reads no longer need it.

Normal Helpers use shared script/AIR data, separate variables and state
persistence, an independent bounded evaluator, creation-order traversal,
parent/root binding, owner-specific effect counts, and the existing sprite
stream. Their hitboxes, attacks, player-type semantics, sound channels, custom
state transfer, target binding, exact pause behavior and advanced palette
ownership are not implemented. The helper cap is 32 per root, 64 total, and
dead entities are purged after each traversal; bound effects detach when their
target disappears. Per-root rendering and stage/camera physics are not changed.
Root and helper AngleDraw supports a simple 2D transform, not AngleSet or
complete angle/transparency/palette semantics. Common hit sparks, projectiles,
BGPalFX, PalFX, AfterImage and screen-space/edge effects remain separate work.

### 0.4.27: Helper sound ownership and equal-priority sprites

Reference audit: MUGEN Unleashed `sctrl.c` PlaySnd_Run and
Sound_PlayerChannel, `sound.c` Sound_Stop, `helper.c` Helper_Remove,
`gameloop.c` Game_Draw, `anim.c` SpriteQueue_Add, and `playerstate.c`
HitDef contact. IKEMEN GO `char.go` getOwnChannels/playSound and
`anim.go` DrawList.draw. Legacy insertion actually places new items
**before** existing equal-priority items; the decompilation's adjacent
comment says otherwise, but the executable comparison is strict greater-than.
Ordinary sprites therefore sort by ascending priority and descending
submission index; the same sorted list is forwarded to both drawing backends.
Ontop sprites are drawn separately above foreground.

Helper sound playback uses the owning fighter's lazily loaded character bank,
or the common bank, but the emitting entity's independent channel identity.
Helper removal does not cancel an already issued one-shot. Named StopSnd
affects the emitter only, and legacy StopSnd -1 silences all effects (not BGM).
Pending requests track only outstanding loader replies; there is no unbounded
per-entity map. Automatic channels remain bounded per entity and the match
has a 128-voice cap that preferentially evicts the oldest Helper voice.
HitDef priorities are evaluated with the other parameters and applied upon
accepted hit or guard contact before entering the receiver's reaction state.
This is still an approximation of legacy slot reuse, exact mixer timing,
and channel inheritance/stop-on-state-change extensions. Full helper combat,
SndPan, palette effects, global pause, and other deferred controllers remain
outside this patch.

## 0.4.28 paired throws and rotated effects

Behavior references (local source trees): Unleashed `cnsparse.c` HitDef
attribute handling, `sctrl.c` run_targets, `playerstate.c` contact and
target binding, `playerrel.c` screen-edge queries, `anim.c` Anim_Draw and
`video.c` DrawParams_Combine; IKEMEN GO `char.go` targetBind/targetState,
hit facing and front/back edge distances, `anim.go` Animation.Draw.
Original Rust implementation; no character scripts or assets are copied.

A paired throw must overlap a valid opponent and supplies both state
destinations; an unguardable throw can acquire one root target. The target
link survives state transitions until the target leaves hit state, the link
is replaced, or it is dropped. Bind offset and velocity use facing and
local-coordinate conversion. TargetLifeAdd uses the recipient's defence.
This is not a general multi-entity target list or full hit-priority system.
Simultaneous paired throws use deterministic slot order rather than a
legacy random tie; Width, HitDef snap and global pause effects remain
incomplete. Screen distances use the last automatic view edges and
character widths; they are not pixel- or frame-exact across every stage.
The translated AIR frame axis is the rotation pivot in both rendering paths.

### 0.4.29 — Throw contact and alignment

Behavioral references: MUGEN Unleashed `round.c` attacker-first update,
`playerstate.c` Player_Update / Player_ScreenBound / SCTRL_WIDTH,
`sctrl.c` Width parameter parsing; Ikemen GO `char.go` target binding,
widthEdge/widthPlayer and front/back edge-body distance. A throw with only
P2StateNo may connect and let its own author choose the follow-up; it need not
declare P1StateNo. P2's authored state entry and offsets now execute after
the binding owner updates, rather than being overwritten by a late bind pass.
Width values reset each unpaused tick; value applies both reservations while
edge/player can be set separately. Edge reservations use reachable camera
limits rather than pulling fighters along with actual view movement, so
exact moving-screen corner timing remains approximate. Unsupported helper
targets, general hit priority, HitDef snap and global pause remain deferred.

### 0.4.30 — Foreign reaction artwork

Unleashed `playerstate.c` Player_UseAnim2 and `anim.c` Anim_Step/
Anim_Draw select the state owner's AIR action but the receiving character's
sprite set; a missing sprite does not substitute the idle action. Ikemen
`char.go` changeAnim2 and `anim.go` UpdateSprite likewise separate AIR and SFF.
The engine's asynchronous artwork path previously returned an unrotated
idle pose when ChangeAnim2 requested a cold sprite. The worker now warms
literal/conditional foreign action references, prioritizing ordinary throw
hit states. The reservation shares the 16 MiB startup budget and requires
at most 96 decode attempts / 2 MiB per receiver. Unresolved dynamic action
choices continue to stream; genuinely missing sprites and temporarily
unavailable frames draw nothing. No character-specific substitutions.
