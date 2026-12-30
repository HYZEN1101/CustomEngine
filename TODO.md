# Custom Engine — development queue

**Baseline: 0.4.38 · 2026-12-30 · Next: King HY’s white effects.** See [HANDOFF.md](HANDOFF.md) for setup, source map, evidence and release steps. Version numbers below are planning targets, not shipped releases. Split work rather than claiming compatibility early.

## P0 · 0.4.39 — Palette ownership and RemapPal

**Bug PAL-01:** King HY’s effects appear entirely white. The user reports subtractive blending works. The engine does not implement Explod remappal; this is a strong lead, not a confirmed diagnosis of every white effect. Do not tint white pixels or edit the character.

- [ ] Obtain the matching authorized King-HY directory locally, including DEF, CNS/state files, AIR, SFF and any ACTs. Record the exact move, input, state, effect action, palette, facing, stage and reference frame. No exact move has been recorded yet.
- [ ] Trace one failing effect from controller through the AIR element and SFF sprite to the chosen palette. Capture ownpal, resolved group/index, linked palette, PalFX and blend. Compare the same tick in the original and the workbench. Distinguish wrong color lookup from blend order.
- [ ] Add a failing synthetic fixture: one indexed sprite, two destination palettes outside the normal selection slots, two simultaneous instances. Verify different colors and unchanged owner, partner, transparent index and unrelated artwork.
- [ ] Compile and evaluate both remappal components as expressions. Preserve omitted values and sentinel semantics. Verify ownpal defaults by engine version; distinguish inherited mappings, private snapshots, explicit destinations and shared fight effects. Check ModifyExplod separately rather than assuming it replays creation.
- [ ] Implement destination lookup by SFF group/index, including links and invalid/cyclic targets. Keep external ACTs, SFFv1 shared/private palettes and truecolor on their appropriate paths. Bound failed lookups and report useful diagnostics.
- [ ] Add standalone RemapPal source → destination mappings for fighters and helper ownership. Test reset, subsequent owner changes, two helpers, mirrored fighters and repeated round restarts. Do not mutate shared archive data.
- [ ] Carry the chosen mapping through warm and streamed poses, CPU and native texture paths. Verify cache identity and eviction, PalFX ordering, normal/add/sub blending and alpha. Do not allocate a new palette or texture every tick.
- [ ] **Close PAL-01 only after** a before/after comparison with King on both sides and two player palettes, with no palette leakage. Recheck King 210/240, Infernox intro lettering and Akuma NEOMAX. If assets are unavailable, mark real-character verification pending.

## P1 · Combat compatibility

### 0.4.40 — Standalone projectiles

- [ ] Implement bounded projectile instances: owner, IDs, spawn transform, velocity, acceleration, lifetime, off-screen removal, hit/cancel/removal animations and pause handling.
- [ ] Integrate hit, guard, cancellation and contact history with the combat runtime. Wire NumProj, NumProjID and relevant projectile event/time queries to real instances.
- [ ] Pass miss, hit, guard, projectile clash, repeated ID, mirror match, pause and cleanup traces. Preserve existing AP-class direct HitDefs.

### 0.4.41 — Helpers

- [ ] Extend existing visual helpers to combat and player-type behavior. Audit parent/root/helper redirection, nested ownership, targets, variables, palettes, sound channels and destruction order.
- [ ] Test simultaneous same-ID helpers, interrupted spawns, parent destruction and reset. No retained hitboxes, bindings, effects or sound channels after cleanup.

### 0.4.42 — Combat audit and round completion

- [ ] Compare contact timing, HitDef parameters, guard distance, chip, hitpause, fall/recovery, juggling, HitOverride, reversals, multi-target cases, corner push and throw binding against recorded traces.
- [ ] Verify helper/projectile interactions with pauses and custom victim states. Audit camera bounds and stage parallax separately from world physics.
- [ ] Plan and test KO, double KO, timeout, win/lose states, round transitions and match results. Require a complete two-player match without debug intervention before calling it playable.

### 0.4.43 — CPU control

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
