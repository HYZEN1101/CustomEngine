# Phase 2C acceptance checks

Apply the incremental patch on the tested and formatted 2B project.
Run cargo fmt --all and cargo test --locked --target x86_64-pc-windows-msvc.
Then launch the same actual root used for 2B.

## Visual behavior
- Title animations, sounds, fullscreen, diagnostic and Asset Studio still work.
- Open Match Setup. Only visible small portraits should progressively appear.
  Available cells with unsupported/missing portraits retain the original
  numbered placeholder. No stale or empty slot becomes selectable.
- Move rapidly around the page, across pages and between P1/P2; wait for the
  current selection's large image and display name. A long v1 scan can take
  time on slow disks, but the UI should remain responsive.
- Stage screen should show available list on the left and representative
  local stage art on the right. This is NOT a composed camera/stage preview.
- Confirm match preview shows two fighter images and stage art when available.
  Missing/unsupported images should not prevent valid definitions being picked.
- Open Asset Studio and inspect LZ5 records 43-72 from the supplied screenpack.
  They should decode rather than showing unsupported compression. Record 26
  is 5000x2, below the pixel budget; its texture can still be rejected by a
  GPU with a lower maximum dimension.
- Confirm inventory preserves 248 named + 24 empty + 16 unlisted, 226 stages.
  The supplied V2 archive now has up to 125 preview candidates; not all
  candidates are guaranteed to decode successfully.
- Exit and revisit screens; check logs for Portrait/Stage unavailable errors.
  Confirm no original files are changed.
- Confirm release script and copied EXE still work.

## Memory policy
One worker, at most six pending jobs, result thumbnails no bigger than
240x200 or 256x160, two uploads per frame. Encoded payload reads capped at
16 MiB, decoded sprite area capped at 4 Mi pixels. Separate LRU GPU estimates:
8 MiB preview textures plus the existing 32 MiB title texture budget.
This does not guarantee a 40 MiB process RSS ceiling. No full fighter archive
is held in memory and no bulk preload or native codec DLLs are introduced.

## Verification status
Prior Phase 2B: 24/24 automated tests and actual Windows visual/audio
validation supplied by user. New Rust/Cargo/rustfmt unavailable in the
authoring workspace. The new Windows build/tests must be run locally.
Independent byte-level Python probes of the authorized supplied archive:
all 30 format-4 sprites produced exactly declared dimensions; all 980
PCX records in data/fight.sff and data/fightfx.sff passed bounds,
padding, link and palette checks. This validates the format assumptions,
not the compiled Rust implementation. The new tests cover tiny original
fixtures, malformed ranges, compressed packets, palette links, names
and root-constrained asset resolution. RLE5 and truecolor should be
validated on real local character assets. Legacy fonts, external ACT
palettes and full animation/composition remain pending.
