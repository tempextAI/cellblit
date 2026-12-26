# CellBlit (`cellblit`) SDK Guide

`cellblit` (`0.39.2`, Rust 2024, MSRV `1.100`) is a renderer-first Rust terminal UI
engine. Every rendering altitude works independently and shares one cell grid,
diff engine, ANSI encoder, and input parser.

## Choose a rendering altitude

| Surface | Entry Types | Best For |
| --- | --- | --- |
| Direct renderer | `Renderer`, `OptimizedBuffer`, `Style`, `Rgba` | Custom frame loops, simulations, minimal overhead |
| Threaded presentation | `ThreadedRenderer` | Dedicated stdout writer thread with bounded `sync_channel(1)` backpressure |
| Layered compositor | `SurfaceStack`, `CellLayer`, `BlendMode`, `SplitPane`, `ScrollView` | Translucent overlays, glass panels, independent layers |
| Retained UI tree | `CliRenderer` + 25 built-in renderables (`src/retained/`) | Full applications, editors, Markdown, tables, forms |
| Incremental host V2 | `cellblit::framework::IncrementalHost`, `HostPatch`, `HostEvent` | Keyed reactive UI trees across 14 retained widgets with hit-test routing |
| Effects and motion | `cellblit::post::CellEffect`, `cellblit::animation::Spring` | Composable post-processing, `MotionPreference::Reduced`, analytic springs |
| In-tree graphics | `cellblit::terminal::graphics::{Encoder, Protocol, Transport, quantize}` | Kitty direct/file/virtual, iTerm2, and quantized Sixel output |
| CLI report cards | `cellblit::report::{StageStrip, ResultCard, ReportTheme}` | Styled CLI summaries and standalone SVG export |
| Semantic projection | `cellblit::projection`, `CliRenderer::project_tree()` | Read-only four-zone snapshots with automatic secure-input redaction |
| Update checking | `cellblit::update_check::{resolve_update_config, check_for_updates}` | Fail-closed SemVer checks against manifests or GitHub Releases |
| Browser WebAssembly | `web/wasm-demo/` -> `web/demo.wasm` | Zero-CDN interactive terminal rendering into vendored `@xterm/xterm` |

## 1. Direct buffer rendering

```rust,no_run
use cellblit::{Renderer, Rgba, Style};

fn main() -> std::io::Result<()> {
    let mut renderer = Renderer::new(80, 24)?;
    renderer.enter_raw_mode()?;
    renderer.clear();
    renderer
        .buffer()
        .draw_text(2, 1, "Hello from CellBlit", Style::fg(Rgba::GREEN));
    renderer.present()?;
    renderer.cleanup()
}
```

Always pair `enter_raw_mode()` with `cleanup()`, or wrap your loop in
`TerminalLoop` / `CliTerminalLoop` so terminal state restores on normal exit
and panic.

## 2. Repeated-call input parsing

`InputParser::parse(&buf)` decodes Kitty CSI u keys, legacy ANSI sequences,
SGR mouse events, and bracketed pastes without losing bytes across read
boundaries:

```rust,no_run
use cellblit::input::{InputParser, ParseError};

fn drain_input(parser: &mut InputParser, pending: &mut Vec<u8>) {
    loop {
        match parser.parse(pending) {
            Ok((event, consumed)) => {
                pending.drain(..consumed);
                let _ = event;
            }
            Err(ParseError::Incomplete) => break, // Keep bytes for next read.
            Err(_) => {
                if !pending.is_empty() {
                    pending.remove(0);
                }
            }
        }
    }
}
```

## 3. Analytic springs and composable `CellEffect` pipelines

- **Analytic springs (`cellblit::animation`):** Use `Spring::SNAPPY`,
  `Spring::SMOOTH`, `Spring::BOUNCY`, `Spring::SETTLE`, `Spring::try_new`,
  and `SpringState::advance_with_preference(dt, MotionPreference::Reduced)`.
  See [`examples/97_slideshow_animation.rs`](../examples/97_slideshow_animation.rs).
- **Composable effects (`cellblit::post`):** Combine `ColorMatrixEffect`,
  `DistortionCellEffect`, `FilteredEffect`, `SequenceEffect`, and
  `ParallelEffect` with `EffectContext` (`Duration` delta, optional `Rect`
  region, `MotionPreference`). Attach effects to retained trees via
  `CliRenderer::add_cell_effect` and `CliRenderer::set_prefers_reduced_motion`.
  See [`examples/98_graphics_and_effects.rs`](../examples/98_graphics_and_effects.rs).

## 4. Incremental framework host V2

`cellblit::framework::IncrementalHost` accepts transactional `HostPatch` batches
keyed by `NodeId` (`Insert`, `UpdateProps`, `UpdateText`, `Remove`, `Move`,
`SetBackground`) across 14 retained widgets (`Box`, `Text`, `Fragment`,
`ScrollBox`, `Input`, `Textarea`, `Select`, `TabSelect`, `Code`, `Diff`,
`Markdown`, `Image`, `TextTable`, `ProgressBar`). Call `render_with_commands`
for opacity stacks and cached buffered subtrees, and route pointer or scroll
events through `hit_test`, `hit_test_ancestors`, and `route_event`.

## 5. In-tree terminal graphics

`cellblit::terminal::graphics::{Encoder, Protocol, Transport, quantize}` encodes
Kitty (`f=32`, file medium, Unicode placeholders, optional `kitty-zlib`),
iTerm2 inline images, and quantized Sixel payloads directly from the root
crate with zero external graphics dependencies.

## 6. Fail-closed update checks (`cellblit::update_check`)

```rust,no_run
use cellblit::update_check::{check_for_updates, resolve_update_config};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = resolve_update_config(None, Some("github"))?;
    let report = check_for_updates(&config)?;
    print!("{}", report.to_human_summary());
    Ok(())
}
```

`update_check` enforces HTTPS by default, caps response bodies at 2 MiB, and
never makes network calls unless invoked explicitly. Packaged binaries
`demo_showcase` and `demo_wow` expose `--check-updates`, `--check-updates-json`,
`--update-manifest <SRC>`, and `--update-channel <manifest|github>`.

## 7. Feature flags and build profiles

Default builds enable only `markdown` with zero non-`crates.io` dependencies.
Enable only the features your application uses:

- `markdown` (default): incremental CommonMark and GFM rendering
- `qrcode`: half-block and full-block QR codes
- `image` / `kitty-zlib`: PNG, JPEG, GIF, WebP decoding and RFC-1950 Kitty compression
- `video`: local H.264 playback via caller-supplied FFmpeg binaries
- `audio-core` vs `audio`: pure-Rust WAV/MP3/FFT core (`audio-core`, zero ALSA) vs OS device I/O (`audio`)
- `terminal-embed`: retained VT100 terminal screen model
- `host-clipboard`: OSC 52 plus deadline-bounded OS clipboard
- `termctrl`: Unix-socket newline-delimited JSON semantic snapshots
- `anstyle`, `framework-leptos`, `framework-dioxus`: ecosystem interop traits

## Further reading

- [`README.md`](../README.md) — Quick start, feature matrix, and 20-SVG demo gallery
- [`ARCHITECTURE.md`](../ARCHITECTURE.md) — Five Mermaid diagrams and live module inventory
- [`guides/DEVELOPING.md`](DEVELOPING.md) — Build, test, benchmark, and contribution workflow
- [`guides/RELEASE_NOTES.md`](RELEASE_NOTES.md) — Release notes from `v0.38.0` to `v0.39.2`
- Full rustdoc API reference: `cargo doc --open --all-features`
