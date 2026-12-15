# Phase 2A acceptance checklist

This is an incremental import/preview slice, not the entire Phase 2 roadmap.
Keep your Phase 1 commit and original game directory.

## Development build
1. Apply the incremental patch against the unchanged Phase 1 sources.
2. Run `cargo fmt --all` to format the additions (rustfmt was unavailable in the patch-authoring workspace).
3. Run `cargo test --locked --target x86_64-pc-windows-msvc`.
4. Run `cargo run --locked --target x86_64-pc-windows-msvc -- --content-root "D:\Your KOFM folder" --inventory`.
5. Expect 248 named, 24 explicit empty, 16 unlisted grid slots and 226 stage entries for the supplied manifest. Counts of resolved definitions depend on the actual local folders. The supplied system.sff has 125 sprite records, including 81 indexed PNG payloads, 30 LZ5 records and 14 links. It is not expected that every sprite previews.
6. Omit `--inventory` to open the content studio. An imported sprite should be visible by default; browse artwork using arrows/pages. Unsupported sprite formats show a message and do not crash.
7. Switch tabs, check roster order and placeholders, stage list, mouse interaction while windowed, gamepad D-pad navigation, fullscreen and resize. Check that old diagnostic still opens with `--diagnostic`.
8. Confirm content files remain unchanged. Check the log at %LOCALAPPDATA%\CustomEngine\logs\latest.log for unsupported/missing files.

## Release
Run the existing release script:
`powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-release.ps1`.
Copy only dist/CustomEngine.exe to the authorized content root. Avoid overwriting
the previous executable until tested. No asset archive is included.

## Verification status
- Original synthetic fixtures cover text precedence, path restrictions,
  roster/placeholder counts, SFF records/links, broken bounds and a tiny
  indexed PNG. The desktop test uses SDL's dummy renderer and checks that
  the preview actually uploaded successfully.
- The supplied archive was independently inspected read-only, and the existing
  SDL 3.4 native library decoded all 81 embedded indexed PNG payloads with
  correct dimensions in a C probe. This is not a Rust integration test.
- Rust/Cargo and rustfmt from the prior environment were absent during this
  edit; no Rust compilation, formatting, lint, integration tests or Windows
  release run could be performed here. Run the commands above locally.
- Unsupported: SFF v1, LZ5/RLE5, truecolor PNG previews, full legacy fonts,
  animation/background composition, BGM/SFX, combat, async asset cache.
