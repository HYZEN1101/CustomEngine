# Custom Engine — development queue

**Baseline: 0.4.46 · 2026-12-30 · Next: verify Good-Man helper attacks and Exile kick/corner recoil on Windows, then complete helper defender combat.** See [HANDOFF.md](HANDOFF.md) for setup, source map, evidence and release steps. Version numbers below are planning targets, not shipped releases. Split work rather than claiming compatibility early.

## P0 · 0.4.39–40 — Palette ownership and RemapPal

**PAL-01 / FX-02:** King HY white effects and MYTH projectile appearance. 0.4.39 alone was insufficient: both characters use standalone RemapPal. King colors confirmed by user on 0.4.40; MYTH layering confirmed by user on 0.4.41.

- [x] Inspect both supplied DEF/CNS/AIR/SFF sets and the three recordings. See docs/COMPATIBILITY-AUDIT.md for exact palette IDs.
- [x] Implement bounded actor remaps, live vs private helper and Explod maps, and actor Trans subtraction.
- [ ] Combat regression: reproduce King 210/240 at distance 60. The optional local normals test reports overlap but no accepted hits in both 0.4.39 and 0.4.40 with the December 30 files. Check HitDef and defender conditions before changing collision.
- [ ] Check King's intro without skipping, mirror palettes 1 and 2. Check MYTH down → forward + x/y on both sides. Track missing projectile hits separately.
- [x] Test simultaneous private IDs and shared-fight isolation in runtime fixtures; test linked and independent colors, transparency and truecolor separately.
- [ ] Add an end-to-end mirror match render fixture with two non-slot destinations and verify no owner or partner leakage.
- [x] Compile and evaluate private Explod remappal expressions on creation. Keep common effects and ModifyExplod separate.
- [x] Load bounded SFF2 destination tables with link resolution and use them in the shared warm/streamed pose.
- [ ] Verify defaults across versions, inheritance of future actor mappings and palette depth rules.
- [ ] Validate SFFv1 shared/private ACT behavior, malformed links and destinations beyond the 1,024-record preload cap on representative archives.
- [ ] Extend regression coverage for reset, subsequent owner changes, two helpers, mirrored fighters and repeated round restarts. Do not mutate shared archive data.
- [ ] Verify warm and streamed poses on CPU and native renderer. Check cache identity and eviction, PalFX ordering, normal/add/sub blending and alpha. Do not allocate a new palette or texture every tick.
- [ ] **Close PAL-01 only after** a before/after comparison with King on both sides and two player palettes, with no palette leakage. Recheck King 210/240, Infernox intro lettering and Akuma NEOMAX. If assets are unavailable, mark real-character verification pending.

## P1 · Combat compatibility

### 0.4.41–44 — Standalone projectiles

- [x] Implement bounded projectile artwork instances, owner, IDs, spawn transform, velocity, acceleration, lifetime, authored removal animation and shared/private palette rules.
- [x] Add projectile hit/cancel animations, projremove, projhits, projmisstime, projpriority and independent hitpause.
- [ ] Complete exact authored projectile stage/screen/height bounds, global-pause allowance and ordering, coordinate scaling, juggle, HitOverride and direct AP vs projectile interaction. Stage/height removal still uses 0.4.41 conservative bounds.
- [x] User confirms MYTH projectile visuals and King colors work normally on 0.4.41.
- [ ] Recheck both renderers and new damage/guard behavior on Windows.
- [x] Integrate root-owned hit, guard, cancellation and last-contact history; wire NumProj, NumProjID, ProjHit, ProjGuarded, ProjContact and their time queries plus ProjCancelTime. Expose AIR boxes via F2.
- [ ] Verify Good-Man QCF+x/y, down-forward+b/z, down-back+c at appropriate distances (0.4.44 overflow and missing-element fixes).
- [ ] Recheck King forward/back throw, grounded/airborne projectile and dust/impact layering in the Windows build (0.4.43 timing and facing fixes).
- [ ] Extend coverage to repeated IDs, mirror hit order, pauses, multiple same-tick contacts and cleanup after round transitions. Preserve existing AP-class direct HitDefs.

### 0.4.46 — Helpers

- [x] Implement deterministic VarRandom, explicit helper ScreenBound clamping and HitDef/Projectile victim PalFX.
- [ ] Verify Exile down-forward+C bouncing orb and standing B (both hits / second-hit palette effect) on Windows. ReversalDef and exact angled helper rendering remain open.
- [x] Helper HitDefs against root fighters: independent hitpause, contact, target ownership, sparks, custom victim states and root power. Test Good-Man 1200 (downed victim), 1300 and 1700.
- [x] Parse HitDef corner recoil and integrate decaying displacement independently from Vel X.
- [ ] Extend helpers to receive hits, helper-vs-helper contacts, and player-type behavior. Audit parent/root/helper redirection, nested ownership, targets, variables, palettes, sound channels and destruction order.
- [ ] Test simultaneous same-ID helpers, interrupted spawns, parent destruction and reset. No retained hitboxes, bindings, effects or sound channels after cleanup.

### 0.4.47 — Combat audit and round completion

- [ ] Compare contact timing, HitDef parameters, guard distance, chip, hitpause, fall/recovery, juggling, HitOverride, reversals, multi-target cases, corner push and throw binding against recorded traces.
- [ ] Verify helper/projectile interactions with pauses and custom victim states. Audit camera bounds and stage parallax separately from world physics.
- [ ] Plan and test KO, double KO, timeout, win/lose states, round transitions and match results. Require a complete two-player match without debug intervention before calling it playable.

### 0.4.48 — CPU control

- [ ] Replace placeholder AILevel with per-side human/CPU ownership and configured difficulty. Keep human input separate from CPU decisions.
- [ ] Test both AILevel-driven scripts and legacy AI activation commands. Do not infer CPU activation solely from names such as “AI” or “CPU”; unusual sequences may be intentional.
- [ ] Compare deterministic human-vs-CPU and CPU-vs-CPU traces with controlled seeds. Check pause, round restart and difficulty changes.

## P2 · Presentation, modes and delivery

- [ ] Track remaining visual gaps: HitDef palette payloads, AfterImage, darkening groups, explicit screen/stage-edge anchors, 3D rotations, oversized stage previews and first-use decode stalls.
- [ ] Improve motif-driven fonts, layout and transitions using authorized content. Preserve fast previews, single-frame idle actions and stable disabled roster slots.
- [ ] Implement team sizes and editable lineup: **fighters → stage preview/select → reorder each team → VS/loading → battle**. Support keyboard/controller and windowed mouse; no fullscreen mouse navigation. Test backtracking without losing selections.
- [ ] Finish HUD, round announcements, training, options, mode flow and audio coverage. Define team rules before implementing substitutions.
- [ ] Repeat full installed-roster audits. Classify stale entries separately from loader faults; never rewrite select.def. Profile cold/warm loads, CPU/GPU memory, frame pacing, audio underruns and repeated match exits.
- [ ] Validate one drop-in Windows x64 EXE on a clean machine with no development tools or extra runtime DLLs. Preserve original content and executable.

## Completion rule for each patch

- [ ] Record the exact starting revision and local changes; add a minimal failing fixture or trace.
- [ ] Compare both behavioral references and note disagreements. Run automated tests, then affected local regressions and a Windows visual check where applicable.
- [ ] Update this list, handoff, changelog, compatibility notes and version metadata for actual releases. Record untested paths explicitly.
- [ ] Supply the actual git-apply patch, verify it against the stated base, and run the Windows release gate before distributing an EXE.
