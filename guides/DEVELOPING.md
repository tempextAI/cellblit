# Developing CellBlit (`cellblit`)

This guide covers the repository layout, rendering pipeline, verification
commands, and contributor rules for `cellblit` (`0.39.2`, Rust 2024, MSRV `1.100`).

## Repository layout

| Path | Role |
| --- | --- |
| `src/` | Core library modules and demonstration binaries (`demo_showcase`, `demo_wow`) |
| `examples/` | Runnable terminal demos indexed in [`examples/README.md`](../examples/README.md) |
| `tests/` | Integration, snapshot, PTY, conformance, and update-check suites |
| `benches/` | Criterion benchmarks covering buffers, diffing, ANSI output, input, and Markdown |
| `web/` | Standalone WebAssembly browser demo (`wasm-demo/`), vendored `xterm.js`, and offline infographic |
| `assets/showcase/` | Real-PTY `120x40` showcase SVGs |
| `guides/` | Public SDK, developer, and release guides |
| `third-party-notices/` | Verbatim upstream MIT license notices referenced by `NOTICE.md` |

## Core source modules

| Module | Responsibility |
| --- | --- |
| `src/animation/` | Timelines, clocks, easing, and closed-form analytic `Spring` physics |
| `src/ansi/` | Delta SGR, OSC 8 hyperlinks, DEC 2026 sync output, and `AnsiWriter` |
| `src/audio/` | Optional pure-Rust `audio-core` mixer/WAV/MP3/FFT and `audio` hardware I/O |
| `src/buffer/` | `OptimizedBuffer`, scissor and opacity stacks, box drawing, sanitized text fitting |
| `src/cell/` | `Cell`, grapheme identifiers, and cell attributes |
| `src/color/` | RGBA colors, Porter-Duff blending, and palette conversion |
| `src/framework/` | Adapter traits, V1 `TerminalHost`, and V2 `IncrementalHost` |
| `src/grapheme_pool/` | Bounded refcounted grapheme pooling with zero-remapping compaction |
| `src/highlight/` | Lexical tokenizers, universal fallback highlighter, and theme fingerprinting |
| `src/input/` | `InputParser`, `InputPump`, `ProbeFilter`, Kitty CSI u, SGR mouse, bracketed paste |
| `src/markdown/` | Incremental CommonMark and GFM streaming renderer |
| `src/post/` | Filters, color matrices, distortion, and composable `CellEffect` pipelines |
| `src/projection/` | Read-only four-zone semantic projection and `M0`–`M3` media negotiation |
| `src/renderer/` | `Renderer`, `ThreadedRenderer`, `BufferDiff`, `GpuFrameExport`, frame budgets |
| `src/report/` | `StageStrip`, `ResultCard`, WCAG AA `ReportTheme`, and SVG export |
| `src/retained/` | `CliRenderer` and 25 retained UI renderables |
| `src/surface/` | `SurfaceStack` blend modes, `SplitPane`, and `ScrollView` |
| `src/terminal/` | Raw mode, capability detection, in-tree Kitty/Sixel/iTerm2 graphics encoder |
| `src/text/` | Rope-backed `TextBuffer`, `EditBuffer`, `EditorView`, wrapping, undo/redo |
| `src/unicode/` | Unicode 17 grapheme width profiles, bidi, and normalization |
| `src/update_check.rs` | Zero-dependency SemVer update check client |

## Frame flow

```text
application / CliRenderer -> OptimizedBuffer -> BufferDiff -> AnsiWriter -> Terminal or WASM xterm.js
```

The retained layer draws into the same `OptimizedBuffer` as the direct path.
`Renderer::present()` compares back and front buffers, applies DECSTBM scroll
shifts when profitable, encodes only changed cells through `AnsiWriter`, and
flushes one synchronized frame.

## Build, lint, and test

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo clippy --no-default-features --lib -- -D warnings
cargo test --lib
cargo test --doc
cargo doc --no-deps --all-features
```

On Linux, install ALSA headers (`libasound2-dev`) before building with `--features audio`.
Headless builds can use `--features audio-core` with zero OS audio driver dependencies.

### Targeted test layers

| Layer | Command |
| --- | --- |
| Minimal core (zero default features) | `cargo check --no-default-features` |
| Golden ANSI snapshots | `cargo test --test golden_rendering` (`BLESS=1` to update snapshots) |
| Dual-mode demo snapshots | `cargo test --test imported_demo_dualmode_snapshots` |
| Update-check verification | `cargo test --test update_check` |
| Incremental host V2 | `cargo test --test framework_incremental_host` |
| Unix PTY end-to-end tests | `cargo test --features pty-tests --test terminal_restore_pty -- --test-threads=1` |
| Slideshow & graphics demos (headless) | `cargo run --example 97_slideshow_animation -- --headless` and `cargo run --example 98_graphics_and_effects -- --headless` |
| Criterion benchmarks | `cargo bench --bench throughput` |

## Rebuild the WebAssembly browser demo

```bash
rustup target add wasm32-unknown-unknown
cargo build --manifest-path web/wasm-demo/Cargo.toml --target wasm32-unknown-unknown --release
cp web/wasm-demo/target/wasm32-unknown-unknown/release/cellblit_web_demo.wasm web/demo.wasm
python3 -m http.server -d web 8080
```

## Code and safety rules

- Root `Cargo.toml` sets `unsafe_code = "deny"`. Do not add `unsafe` blocks outside OS terminal FFI boundaries.
- Keep Clippy's `all`, `pedantic`, and `nursery` checks warning-free (`-D warnings`).
- Keep production source files focused and bounded (aim for 800 lines or fewer).
- Write failing behavioral tests with negative controls before implementing production code.
- Register every new example in `examples/00_launcher.rs`, `examples/README.md`, and `tests/examples_compile.rs`.

## Debugging environment variables

| Variable | Effect |
| --- | --- |
| `OTUI_STDIN_LOG=<path>` | Records raw stdin bytes for reproducing parser sequences |
| `NO_COLOR=1` | Disables ANSI color output while preserving text style attributes |
| `OPENTUI_NOTIFICATION_PROTOCOL` | Overrides terminal notification encoding (`osc9`, `osc777`, `auto`) |
| `BLESS=1` | Updates golden rendering snapshots during `cargo test --test golden_rendering` |
