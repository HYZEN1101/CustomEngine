# Phase 2E — Character palette import and selection (0.2.7)

Apply over the Phase 2D.4 idle compatibility patch. This increment does
not start combat or implement PalFX/RemapPal state controllers.

## Controls

- Highlight an available fighter with Menu Animation enabled. The detail
  panel displays the resolved palette and number of available slots.
- Press Q / E, use gamepad West / North (X / Y on an Xbox layout), or click
  the palette buttons in windowed mode to cycle valid slots.
- Confirm the fighter as usual. Each player's palette travels with their
  selection and is restored when navigating back. Selecting a new slot
  starts at its automatic default.
- Pick the same fighter twice with different palettes. Match review
  should draw the two stances independently. The separate authored
  portrait is intentionally unchanged if a stance cannot be loaded.
- Turn Menu Animation off: previews are paused/hidden and palette cycling
  disabled. Re-enable to select or preview a palette again.
- Characters without recognized palette variants use their own embedded
  sprite colors. Missing/truncated ACT files are skipped.

## Import semantics and limits

- Read legacy 768-byte ACT files (reverse RGB order, transparent index 0)
  referenced by pal1..pal12, with case-insensitive root-constrained paths.
- Legacy SFF2 named group 1 palettes 1..12 and linked palette records are
  recognized; an internal palette takes precedence over ACT for the same
  slot. ACT can fill absent slots. pal.defaults picks the first available
  listed slot; otherwise pick the lowest available slot. This deliberately
  uses deterministic defaults rather than randomized default palettes.
- Recolor only the shared character/base palette: SFF1 first palette
  owner or SFF2 (1,1) physical palette. Separate sprite palettes and
  truecolor images are unaffected. Nonstandard palette groups, custom
  scripted palette changes, larger IKEMEN palettes, ACT files with
  nonstandard lengths and other special layouts are not interpreted.
- Standard 9000 portrait assets and stage imagery retain their original
  colors. No cache schema change or original content writes are required.
- Actual palette discovery and decoding occur in the existing background
  worker. Cache identity includes the character slot and requested
  palette; shared SFF metadata remains immutable. The 24 MiB retained
  stance cache, 4 MiB per-preview bound, and stage caches are unchanged.
  Each palette scan reads up to twelve 768-byte ACTs or internal palette
  payloads; no whole character archive buffering is necessary.

## Real-roster checklist

1. Carlin.Blood and Gustab M: both offer 12 slots, default palette 1.
   Compare palette 1 and 2, which were verified to visibly recolor the
   actual indexed idle sprites.
2. Bio Element and Clone 30: valid single-frame stances still show.
3. Cycle quickly across a mix of valid and missing palettes, move to
   another character during loading, then return. No stale colors.
4. Confirm a mirror match with different palettes, select a stage and
   review. Go back to fighter selection; both palette choices persist.
5. Navigate stages rapidly. Preview load and render behavior should be
   unchanged, with independent cache budgets.
6. Fullscreen: keyboard/controller palette controls work and mouse
   controls remain disabled. Return to windowed mode and click buttons.

Linux tests run without external dependencies beyond the existing SDL
build. Native Windows real-roster GPU/input verification remains required.
