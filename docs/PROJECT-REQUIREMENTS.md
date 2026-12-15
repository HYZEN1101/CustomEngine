# Project baseline

Rust (confirmed), Windows x64, independent implementation. The main content root is an existing user-authorized installation, not a directory inside this repository. Keep original game source/reference, binaries, assets, scripts and brand art out of this repo and EXE. The engine may independently read authorized content formats when implemented; it must not claim compatibility not verified. Preserve external content files and the original executable.

## Non-negotiable delivery / architecture
- Every release is one Windows EXE with native dependencies statically linked where feasible, using Windows system APIs/drivers, and no required engine DLL/plugin or installer. Audit and smoke test every release. Early phase EXEs intentionally don't implement full compatibility.
- Deterministic fixed-tick simulation separate from rendering, UI, audio and background work.
- Asset and VM definitions immutable and shared; mutable fighter state per instance; byte-based bounded/cancellable caches; stream and lazily load previews, prewarm match-critical assets, profile measured CPU RAM, GPU, timing and resource lifetimes.
- New features are opt-in where compatibility requires. Engine-owned settings, caches, logs and saves remain separate.
- Phase 1 renderer uses the statically linked SDL3 renderer proof of concept. Programmable palette shaders / renderer selection, audio library, exact resource budgets and supported Windows versions require follow-up tests.

## Milestones
| Version | Scope |
| --- | --- |
| 0.1 | Foundation and single-EXE proof; current patch |
| 0.2 | Safe legacy content index/parsers and asset manager |
| 0.3 | Sprites/palettes/AIR/stages/fonts/camera/audio |
| 0.4 | First original playable two-fighter match and script subset |
| 0.5 | Expanded legacy scripting and gameplay/team compatibility |
| 0.6 | Custom independent character -> stage -> team order -> VS/loading -> fight UI; animated portrait/stage previews and windowed mouse interaction |
| 0.7 | Mode/HUD/storyboard/options/training coverage |
| 0.8 | Full local roster compatibility, benchmark and stability testing |
| 1.0 | Accepted standalone drop-in engine release |
| Future | User-prioritized original gameplay features, networking/rollback, further platform/renderer extensions |

No copying of reconstructed source. Use independent implementation, original fixtures, public format documentation and user-authorized local compatibility tests. Actual roster scripts/stages unavailable here; confirm requirements against representative local content. Full project roadmap is maintained separately in the user's chat.
