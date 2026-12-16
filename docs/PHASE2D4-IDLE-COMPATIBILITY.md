# Phase 2D.4 — Idle preview compatibility

Apply over Phase 2D.3 **with the duplicate AIR action hotfix already applied**.

- Valid single-frame timed or indefinite AIR poses now display the actual
  character stance, with the IDLE STANCE status. They upload a texture only
  when first shown, not every tick. Zero-duration/blank-only and broken actions
  retain the static portrait fallback.
- Only the highlighted/review fighters are prepared, in the existing bounded
  worker and cache. Grid portraits, timing, stage previews, and disk keys are
  unchanged.
- The loader looks for the first local StateDef 0 in DEF-referenced state files
  (st, numbered st entries, command, data/CNS, then common). It recognizes
  literal anim and ChangeAnim values with simple triggerall and numbered
  trigger groups under a round-one standing entry assumption. Unknown
  expressions, dynamic values, helpers, state changes, and ZSS are not
  interpreted. This is a preview hint, not a complete state runtime.
- An explicit [CustomEngine Preview] action remains authoritative; a negative
  value disables the preview. Without an override, a bad inferred action falls
  back to other literal entry hints and action 0, never random AIR actions.
- Character files (including renamed text files) are read only and under
  bounded file count/size limits. No additional dependencies.

## Verify in the roster

1. Gustab M: first-round action 2 rather than broken action 0.
2. Bio Element / Clone 30: stationary idle sprite, not the large portrait,
   assuming the specified AIR frame references a decodable sprite.
3. Carlin.Blood: previously fixed animation 0 still loops.
4. Switch fighters rapidly and test match review. No wrong-character preview,
   no increase in stage loading time, and no repeated uploads for stationary
   stances.
5. Explicit preview overrides and the Menu Animation toggle retain their
   original behavior.

Inspect the log for selected action and visual count. The preview uses the
default round-one context when determinable; full state execution and palette
compatibility remain future work.
