# Phase 2E performance hotfix (0.2.8)

Apply after 0.2.7 (Phase 2E palettes). This is a preview/cache update, not a
combat or palette-controller implementation. Existing content is read only.

## Automated tests

- cargo test --locked --target x86_64-pc-windows-msvc
- Optional SDL dummy-driver regression:
  `$env:SDL_VIDEODRIVER="dummy"; $env:SDL_AUDIODRIVER="dummy"`
  `cargo test --locked --target x86_64-pc-windows-msvc --bin custom-engine animated_portrait_menu_pacing_and_pause -- --ignored --nocapture`
  Remove the two environment variables before real-window testing.
- The dummy test performs 100 palette switches with no new worker loads,
  checks playback clock continuity, independent mirror-match textures,
  warm evicted poses, and a cold fighter never displaying an old pose.
- Optional `local_shared_colors_match_reference_decode` ignored test accepts
  CE_PALETTE_ROOT (content root) and CE_PALETTE_DEF (absolute character DEF),
  and compares shared rendering against direct per-palette decoding of all
  visible pixels in every idle frame. No original artwork is bundled.

## Real-roster Windows checks

1. Highlight a character, rotate palettes rapidly with Q/E, then navigate
   back and forth rapidly. Cached palette changes should not queue new
   animation loads, and static portrait artwork should not flash.
2. Confirm the same character twice with different palettes. Check independent
   colors on match review and correct persisted values on return.
3. Traverse several pages and then return to an earlier character after
   eviction. A warm pose can be displayed before the animation is prepared.
   A truly cold character may briefly show an empty loading state.
4. Check formerly troublesome stationary poses (including single-frame
   action 0), explicit AIR blank frames, and the menu animation opt-out.
5. Check animated stages remain smooth and release packaging still builds one
   EXE. Check latest.log for retained cache, warm reserve and eviction metrics.

Expected scope: the palette assignment rules from 0.2.7 are preserved, not
verified against every legacy character's authored MUGEN runtime. Report
a character name, palette number and reference screenshot if colors differ.
