# CellBlit (`cellblit`) Release Notes

Per-release highlights and changelogs for recent `cellblit` builds. See
[`CHANGELOG.md`](../CHANGELOG.md) for the consolidated changelog.

| Release | Date | Previous | Summary |
| --- | --- | --- | --- |
| `v0.39.2` | `2026-12-25` | `v0.39.1` | `IncrementalHost` V2, `CellEffect`, analytic `Spring`, `project_tree`, `update_check`, slideshow and graphics demos, `guides/` SDK and dev docs, `audio-core` |
| `v0.39.1` | `2026-12-24` | `v0.39.0` | `ARCHITECTURE.md`, offline infographic, PTY showcase gallery, `web/demo.wasm`, `unsafe_code = "deny"`, Kitty probe constants |
| `v0.39.0` | `2026-12-21` | `v0.38.3` | In-tree Kitty/Sixel/iTerm2 graphics encoder, sanitized text fitting, WCAG AA `ReportTheme`, terminal protocol parity |
| `v0.38.3` | `2026-12-14` | `v0.38.2` | Deterministic replay metadata alignment for scene exports |
| `v0.38.2` | `2026-12-14` | `v0.38.1` | Four-zone semantic projection, `64 MiB` media residency budget, `160x50` frame timing, `WrapIndent`, `NO_COLOR`, secure input masking |
| `v0.38.1` | `2026-12-10` | `v0.38.0` | OSC 7577 Program Resume, focus reporting wrappers, Kitty placeholder preservation, `xterm.js` Sixel priority |
| `v0.38.0` | `2026-12-09` | `v0.37.17` | GPU frame export culling and sparse damage, custom Markdown text links, palette sequencing and mode restoration fixes |

## v0.39.2 (2026-12-25)

- **`IncrementalHost` V2 (`src/framework/host/incremental/`):** Keyed `NodeId` transactional patching (`HostPatch`) across 14 retained widgets with `render_with_commands` and hit-test `HostEvent` routing (`807.7x` single-leaf patch speedup on 1,010 nodes).
- **Composable `CellEffect` and analytic `Spring` (`src/post/cell_effect.rs`, `src/animation/spring.rs`):** Region-scoped post-processing with `MotionPreference::Reduced`, `CellFilter` combinators, and closed-form spring presets (`SNAPPY`, `SMOOTH`, `BOUNCY`, `SETTLE`).
- **Retained tree projection (`CliRenderer::project_tree`):** Live four-zone `ProjectionFrame` extraction with automatic secure-input redaction.
- **Fail-closed update checks (`src/update_check.rs`):** Zero-dependency SemVer verification against `update-manifest.json` and GitHub Releases API plus `--check-updates` on `demo_showcase` and `demo_wow`.
- **Interactive slideshow and graphics showcases:** Added `examples/97_slideshow_animation.rs`, `examples/98_graphics_and_effects.rs`, two `120x40` PTY showcase SVGs, and browser demo auto-play slideshow mode (`p`).
- **Pure-Rust `audio-core` and public guides:** Split `audio-core` from `cpal` OS audio drivers and published [`guides/SDK.md`](SDK.md) and [`guides/DEVELOPING.md`](DEVELOPING.md).

## v0.39.1 (2026-12-24)

- Added [`ARCHITECTURE.md`](../ARCHITECTURE.md) with five Mermaid diagrams, offline `web/architecture-infographic.html`, real-PTY showcase SVGs in `assets/showcase/`, and zero-CDN `web/demo.wasm`.
- Tightened workspace and root `unsafe_code` from `warn` to `deny` and exported `KITTY_CAPABILITY_PROBE_IMAGE_ID` (`31`) and `KITTY_FILE_PROBE_IMAGE_ID` (`0x7fff_fffe`).
- Hardened unsafe-block safety documentation and separated verbatim upstream MIT notices under `third-party-notices/`.

## v0.39.0 (2026-12-21)

- Brought the Kitty, iTerm2, and quantized Sixel graphics encoder in-tree (`src/terminal/graphics/engine/`) so default and `--no-default-features` builds resolve with `crates.io` dependencies only.
- Added `fit_sanitized_text_to_width`, `draw_text_fitted_sanitized`, and WCAG AA dark and light `ReportTheme` presets.
- Added notification protocol overrides, tmux Kitty fallback, wrapped-whitespace preservation, keypad Enter select bindings, zero-delta scroll skip, and bucketed signal, media, and video hardening.

## v0.38.3 (2026-12-14)

- Aligned exported scene replay sidecar fields and deterministic initial replay events.

## v0.38.2 (2026-12-14)

- Added four-zone semantic projection (`src/projection/`), `64 MiB` per-viewport media residency accounting (`src/media_budget.rs`), and `160x50` complete-frame timing collection (`src/renderer/frame_budget.rs`).
- Added `WrapIndent`, JetBrains plain-click hyperlink detection, `NO_COLOR` runtime override, per-side box border styles and colors, `is_hangup_restore_error`, embedded terminal palette defaults and scrollback selection, universal `auto` lexical highlighting, secure input masking, and `InputPump::new_private`.
- Fixed OSC 52 BEL termination, grapheme-safe `InputRenderable` truncation, wrapped cursor clamping, and X11 `xsel --clear` fallback.

## v0.38.1 (2026-12-10)

- Added zero-dependency OSC 7577 `ProgramResume`, opt-in focus reporting wrappers, WSL clipboard write ordering, and closing-punctuation wrap helpers.
- Fixed Kitty `U+10EEEE` placeholder preservation under translucent overlays, `xterm.js` `XTVERSION` Sixel priority, and default foreground on captured stdout rows.

## v0.38.0 (2026-12-09)

- Added `GpuExportOptions::omit_transparent_backgrounds`, sparse damage scanning, and `MarkdownTextLink` custom URL detection.
- Fixed palette query sequencing, late-close mode restoration, buffered descendant hit clipping, and FFmpeg end-of-stream last-frame preservation.
