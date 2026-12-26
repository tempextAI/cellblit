# Changelog

All notable user-visible changes to **CellBlit** (`cellblit`) are documented in this file.
Detailed per-release summaries live in [`guides/RELEASE_NOTES.md`](guides/RELEASE_NOTES.md).

## [0.39.2] - 2026-12-25

### Added

- **Incremental patch host (`IncrementalHost` V2):** Added keyed `NodeId` transactional patching (`HostPatch`) with a 14-widget catalogue, `render_with_commands` (opacity and cached buffered subtrees), and hit-tested `HostEvent` routing (`807.7x` single-leaf patch speedup on 1,010 nodes).
- **Composable `CellEffect` pipeline and analytic `Spring` curves:** Added scissor- and region-aware `CellEffect`, `EffectContext` (`Duration` deltas and `MotionPreference::Reduced`), `CellFilter`, `FilteredEffect`, `SequenceEffect`, `ParallelEffect`, `ColorMatrixEffect`, `DistortionCellEffect`, `CliRenderer::add_cell_effect`, and zero-dependency closed-form analytic `Spring` / `SpringState`.
- **Live retained-tree projection:** Added `CliRenderer::project_tree()` and `CliRenderer::project_tree_with_steering()` preserving secure-input redaction and fail-closed duplicate-ID rejection.
- **Dual-end update checks (`cellblit::update_check`):** Added zero-dependency SemVer update verification against `update-manifest.json` and GitHub Releases API (HTTPS-only by default, bounded response reads, zero background network calls) plus `--check-updates` on `demo_showcase` and `demo_wow`.
- **Interactive slideshow and graphics examples:** Added `examples/97_slideshow_animation.rs` (6-slide animated presentation and spring lab) and `examples/98_graphics_and_effects.rs` (split-screen procedural RGBA graphics and 5 `CellEffect` presets) with `120x40` PTY showcase SVGs, plus auto-play slideshow mode (`p`) in the WebAssembly browser demo.
- **Pure-Rust audio core (`audio-core`):** Decoupled pure-Rust WAV/MP3 mixing and FFT from OS audio drivers (`cpal` / ALSA) for sysroot-free cross-builds.
- **Public SDK and developer guides (`guides/`):** Added `guides/SDK.md`, `guides/DEVELOPING.md`, and `guides/RELEASE_NOTES.md`.

### Fixed

- **macOS HFS+ path normalization:** Normalized decomposed macOS filenames in `demo_showcase` repository confinement.

## [0.39.1] - 2026-12-24

### Added

- **As-built architecture, interactive infographic, and showcase gallery:** Added `ARCHITECTURE.md` with five Mermaid diagrams, offline interactive `web/architecture-infographic.html`, real-PTY `120x40` showcase SVGs, and self-contained zero-CDN `web/demo.wasm`.
- **Exported Kitty probe image ID constants:** Centralized `KITTY_CAPABILITY_PROBE_IMAGE_ID` (`31`) and `KITTY_FILE_PROBE_IMAGE_ID` (`0x7fff_fffe`) as `pub const`.

### Changed

- **Workspace `unsafe_code = "deny"` tightening:** Confined `unsafe` blocks strictly to OS terminal FFI boundaries with explicit safety justifications.

## [0.39.0] - 2026-12-21

### Added

- **In-tree terminal graphics encoder (`src/terminal/graphics/engine/`):** Kitty direct, file, and Unicode-placeholder transfers (with optional `kitty-zlib`), iTerm2 inline images, and quantized Sixel output with zero external graphics crate dependencies.
- **Safe text fitting and CLI report cards:** Added `fit_sanitized_text_to_width`, `draw_text_fitted_sanitized`, `OptimizedBuffer::draw_text_fitted_sanitized`, and WCAG AA dark and light `ReportTheme` presets.
- **Terminal protocol and editor updates:** Added `OPENTUI_NOTIFICATION_PROTOCOL` / `OPENTUI_NOTIFICATIONS` overrides, tmux Kitty fallback to half-blocks, wrapped-whitespace preservation in editable views, keypad Enter select bindings, zero-delta scroll skip, and Linux ALSA stderr silencing.

### Fixed

- **Signal, media, and input hardening:** Rejected non-regular files in `NativeImage::load`, preserved `errno` across signal handlers, unified Kitty image ID allocation, and bounded `VideoRenderable` subprocess reaping.

## [0.38.3] - 2026-12-14

### Fixed

- **Deterministic replay sidecar metadata:** Aligned scene export replay metadata and initial frame events.

## [0.38.2] - 2026-12-14

### Added

- **Four-zone semantic projection (`src/projection/`):** Validated `SemanticNodeId` and `ActionId` types, four `zone:*` roots, automatic `sensitive: true` redaction, deterministic reducer dispatch, `M0`–`M3` media negotiation, and top-z `SteeringIndicator` compositing.
- **Per-viewport `64 MiB` decoded media residency budget (`src/media_budget.rs`):** Pre-allocation accounting and LRU eviction across Kitty, Sixel, and audio.
- **Complete-frame `160x50` timing collector (`src/renderer/frame_budget.rs`):** End-to-end diff, write, flush, percentile, and deadline-miss accounting.
- **Soft-wrap hanging indentation (`WrapIndent`), `NO_COLOR`, per-side box borders, universal lexical highlighter (`auto`), secure input masking, and `InputPump::new_private`.**

### Fixed

- **OSC 52 BEL termination, grapheme-safe `InputRenderable` truncation, wrapped editor cursor clamping, split-footer replay bounding, and X11 `xsel --clear` fallback.**

## [0.38.1] - 2026-12-10

### Added

- **OSC 7577 Program Resume Protocol (`ProgramResume`)**, opt-in focus reporting wrappers, WSL clipboard backend ordering, and closing-punctuation wrap rules.

### Fixed

- **Kitty `U+10EEEE` placeholder preservation under translucent overlays, `xterm.js` `XTVERSION` Sixel priority, and default foreground on captured stdout rows.**

## [0.38.0] - 2026-12-09

### Added

- **GPU frame export culling and sparse damage (`GpuExportOptions::omit_transparent_backgrounds`)** and custom Markdown text links (`MarkdownTextLink`).

### Fixed

- **Palette query sequencing, late-close terminal mode restoration, buffered descendant hit clipping, and FFmpeg end-of-stream last-frame preservation.**
