# CellBlit (`cellblit`)

**A terminal UI rendering engine in Rust: renderer first, framework second.**

[As-Built Architecture](ARCHITECTURE.md) · [Interactive Infographic](web/architecture-infographic.html) · [SDK Guide](guides/SDK.md) · [Developer Guide](guides/DEVELOPING.md) · [Release Notes](guides/RELEASE_NOTES.md) · [Live Browser Demo](https://tempextai.github.io/cellblit/) · [Release History](CHANGELOG.md) · [Rust 2024, MSRV 1.100](Cargo.toml) · [License](LICENSE)

**CellBlit** (`cellblit`) is an independent, renderer-first terminal UI engine in Rust by Tempext Corporation ([tempext.ai/cellblit](https://tempext.ai/cellblit/)). It provides double-buffered cell diff rendering, Porter-Duff alpha compositing, multi-layer surfaces, bounded grapheme and hyperlink pooling, syntax highlighting, rope-backed text editing, incremental streaming Markdown, in-tree Kitty/Sixel/iTerm2 graphics encoding, CLI report cards, and an app-grade retained component tree on top. Every layer works independently.

Start with the [Live Browser Demo](#live-browser-demo) or [Quick Start](#quick-start). Run `cargo doc --open --all-features` for the complete API reference.

---

## Live Browser Demo

`cellblit` compiles directly to WebAssembly (`wasm32-unknown-unknown`) and streams live ANSI diffs into a vendored copy of `@xterm/xterm` `6.0.0` with **zero external CDNs** and **zero backend services**.

- **Interactive scenes:** 3D Phong ray-traced half-block scene, `SurfaceStack` alpha-blended glass compositor, live streaming CommonMark/GFM Markdown workbench, and real-time harmonic telemetry with live `BufferDiff` cell and byte counters.
- **Controls:** `1`–`4` or `Tab` switch scenes · `WASD` / arrows move lights, drag panels, or scroll · mouse click, drag, and wheel · `t` cycle 4 themes · `v` toggle diff highlight overlay · `p` toggle 6 s auto-play slideshow · `Space` pause · `r` reset.
- **Try it live on GitHub Pages:** [Launch Interactive WASM Demo](https://tempextai.github.io/cellblit/) · [Interactive Architecture Infographic](https://tempextai.github.io/cellblit/architecture-infographic.html) (served from the `gh-pages` branch).
- **Product page:** [Tempext AI — CellBlit](https://tempext.ai/cellblit/)
- **Run locally:** `python3 -m http.server -d web 8080` and open `http://127.0.0.1:8080/`.
- **Host on GitHub Pages:** See [`web/README.md`](web/README.md) — all asset paths are relative and `.nojekyll` is included so GitHub Pages serves the interactive demo directly from the `gh-pages` branch root with zero build workflows.

---

## Demo Gallery

Every screenshot below is captured directly from a real `120×40` pseudo-terminal running `cellblit`.

### Workbench & Core Surfaces (`demo_showcase`)

| Showcase Overview | Truecolor & Alpha Blending |
| --- | --- |
| ![Showcase Overview](assets/showcase/showcase-overview.svg) | ![Colors](assets/showcase/showcase-colors.svg) |

| Box Drawing, Clipping & Surfaces | Unicode 17, Graphemes, CJK & Bidi |
| --- | --- |
| ![Drawing](assets/showcase/showcase-drawing.svg) | ![Unicode](assets/showcase/showcase-unicode.svg) |

| Rope-Backed Interactive Editor | Timeline & Post-Processing Animations |
| --- | --- |
| ![Editor](assets/showcase/showcase-editor.svg) | ![Animations](assets/showcase/showcase-animations.svg) |

### 3D Graphics, Simulation & Compositing

| 3D Phong Scene (Half-Block + Alpha) | 2D Water Ripple Simulation |
| --- | --- |
| ![Phong Scene](assets/showcase/68_phong_scene.svg) | ![Water Ripple](assets/showcase/55_water_ripple.svg) |

| Multi-Layer Opacity & Porter-Duff Blend | 3D Golden Star (Half-Block Graphics) |
| --- | --- |
| ![Opacity Compositing](assets/showcase/06_opacity.svg) | ![Golden Star](assets/showcase/69_golden_star.svg) |

| Interactive Slideshow & Spring Studio | Procedural Graphics & CellEffect Gallery |
| --- | --- |
| ![Slideshow Studio](assets/showcase/97_slideshow_animation.svg) | ![Graphics & Effects](assets/showcase/98_graphics_and_effects.svg) |

### Markdown, Syntax Highlighting & Diffs

| Streaming CommonMark & GFM Markdown | Markdown + Diagrams & Code Blocks |
| --- | --- |
| ![Streaming Markdown](assets/showcase/17_markdown.svg) | ![Markdown Diagrams](assets/showcase/84_markdown_diagram.svg) |

| Syntax-Highlighted Code View | Unified & Side-by-Side Diff |
| --- | --- |
| ![Code View](assets/showcase/66_code_view.svg) | ![Text Diff](assets/showcase/59_text_diff.svg) |

### CLI Report Cards, Tables, Scroll & QR Codes

| CLI Report Cards & Stage Strip | Box-Drawn Responsive Tables |
| --- | --- |
| ![Report Card](assets/showcase/91_report_card.svg) | ![Text Table](assets/showcase/27_text_table.svg) |

| Scrollable Viewport & Scissor Clipping | Half-Block & Full-Block QR Codes |
| --- | --- |
| ![Scroll Viewport](assets/showcase/26_scroll.svg) | ![QR Code](assets/showcase/18_qrcode.svg) |

---

## Architecture

```mermaid
flowchart LR
    classDef layer fill:#EEF2FF,stroke:#4F46E5,color:#111418
    classDef io fill:#ECFDF5,stroke:#059669,color:#111418

    App["Application or Retained Tree (CliRenderer)"]:::layer
    Buf["OptimizedBuffer + SurfaceStack (GraphemePool, LinkPool)"]:::layer
    Diff["BufferDiff + DECSTBM Scroll Detection"]:::layer
    Ansi["AnsiWriter (Delta SGR, OSC 8, DEC 2026 Sync)"]:::layer
    Out["Terminal stdout or Browser xterm.js (WASM)"]:::io
    In["InputPump + StdinParser (Kitty CSI u, SGR Mouse, Paste)"]:::io

    App --> Buf
    Buf --> Diff
    Diff --> Ansi
    Ansi --> Out
    Out -. "raw bytes" .-> In
    In --> App
```

The renderer owns output timing, diff correctness, and terminal restoration; your application owns state and layout. Read the complete as-built architecture with five Mermaid diagrams and the live module inventory in [`ARCHITECTURE.md`](ARCHITECTURE.md), or open the self-contained offline [Official Architecture Explainer Infographic](web/architecture-infographic.html).

---

## Quick Start

Requires Rust `1.100` or later (Edition 2024).

```bash
cargo add cellblit
```

### Direct Buffer Rendering

```rust,no_run
use cellblit::{Renderer, Style, Rgba};

fn main() -> std::io::Result<()> {
    let mut renderer = Renderer::new(80, 24)?;

    loop {
        renderer.clear();
        renderer
            .buffer()
            .draw_text(2, 2, "Hello, cellblit!", Style::fg(Rgba::GREEN));
        renderer.present()?;
        break;
    }
    Ok(())
}
```

### Safe Text Fitting (Untrusted Input)

```rust
use cellblit::buffer::fit_sanitized_text_to_width;

// Strips ESC/CSI/OSC/C1/C0 escape sequences before measuring width,
// with a zero-allocation borrow fast path for clean UTF-8 strings.
let (fitted, cols) = fit_sanitized_text_to_width("A\x1b]0;title\x07BC", 3, true);
assert_eq!(fitted.as_ref(), "ABC");
assert_eq!(cols, 3);
```

---

## Core Capabilities

- **Double-buffered diff rendering & scroll optimization** — emits only changed cells, skips unchanged frames completely, uses DECSTBM `SU`/`SD` row shifts when profitable, and exposes `RenderThroughputStats` on `Renderer`, `ThreadedRenderer`, and `CliRenderer`.
- **Porter-Duff alpha & multi-layer compositing** — `OptimizedBuffer` scissor/opacity stacks (bounded at 256) plus `SurfaceStack` blend modes (`Alpha`, `Normal`, `Add`, `Multiply`), `SplitPane`, and `ScrollView`.
- **Threaded I/O presentation** — `ThreadedRenderer` runs terminal writes on a dedicated thread with bounded `sync_channel(1)` backpressure.
- **Bounded grapheme and link pooling** — `GraphemePool` and `LinkPool` with refcounting, capacity limits, zero-remapping compaction, and `LinkPolicy` scheme allowlists preventing OSC 8 injection.
- **Unicode 17 text & rope-backed editing** — grapheme segmentation, CJK/WcWidth/NoZwj width profiles, bidi reordering, NFC/NFD normalization, `TextBuffer`, `EditBuffer`, `EditorView`, undo/redo, and extmarks.
- **Syntax highlighting & streaming Markdown** — zero-allocation `Theme::fingerprint()`, tokenizers for Rust, Python, JS/TS, JSON, TOML, YAML, Markdown, shell, and diffs; incremental CommonMark + GFM Markdown (`pulldown-cmark`) with kept prefix rows, bordered tables, footnotes, and pluggable block hooks.
- **Retained component tree** — `CliRenderer` with typed downcasting and 25 renderables (box, text, scroll box, input, textarea, code, diff, line numbers, markdown, slider, select, tab select, tab bar, selector, option line, popup, progress bar, side rail, tree view, framebuffer, text table, ASCII font, image, video, embedded terminal).
- **In-tree terminal graphics** — Kitty direct/file/Unicode-placeholder transfers (with optional `kitty-zlib`), iTerm2 inline images, quantized Sixel output, and tmux passthrough with zero external graphics crate dependencies.
- **CLI report cards & read-only semantic projection** — `StageStrip`, `ResultCard`, WCAG AA `ReportTheme::genesis_dark()`/`genesis_light()`, styled plain-text and SVG cell export (`report`), plus four-zone semantic projection and `M0`–`M3` media tier negotiation (`projection`).
- **Session lifecycle & security hardening** — `TerminalLoop` / `CliTerminalLoop`, `InputPump` / `ProbeFilter` / `StdinParser` with chunk-boundary invariance and lone-Esc disambiguation, opt-in `SIGWINCH`/`SIGTSTP`/`SIGCONT` handling, guaranteed raw-mode/alt-screen restoration, OSC 8 injection guards, paste overflow caps, and `unsafe_code = "deny"` confined strictly to OS FFI boundaries.

---

## Feature Flags

The default feature is `markdown`. Minimal and default builds use `crates.io` dependencies only.

| Feature | Default | Enables |
| --- | --- | --- |
| `markdown` | yes | Streaming CommonMark + GFM Markdown rendering (`pulldown-cmark`, `unicase`) |
| `qrcode` | no | Half-block and full-block terminal QR codes (`qrcode`) |
| `image` | no | Bounded PNG, JPEG, GIF, and WebP decoding + `ImageRenderable` (implies `kitty-zlib`) |
| `kitty-zlib` | no | RFC-1950 zlib compression (`o=z`) for Kitty graphics payloads (`flate2` / `zlib-rs`) |
| `video` | no | Local MOV/MP4 H.264 playback via caller-supplied FFmpeg binaries (implies `image`) |
| `audio-core` | no | Pure-Rust bounded audio engine, WAV + MP3 decode, FFT spectrum, and PCM ring capture with zero OS audio driver dependencies (`nanomp3`) |
| `audio` | no | Full audio module: `audio-core` plus OS audio device playback/capture and WAV recording (`cpal`) |
| `terminal-embed` | no | Retained embedded terminal screen model (`TerminalRenderable`, `vt100`) |
| `host-clipboard` | no | OSC 52 plus deadline-bounded local clipboard across macOS, Linux (Wayland/WSLg/X11), and Windows |
| `termctrl` | no | Dependency-free newline-delimited JSON semantic snapshot server over Unix domain sockets |
| `anstyle` | no | Conversions between `anstyle` and `Style`/`Rgba` |
| `framework-leptos` | no | Leptos framework adapter traits |
| `framework-dioxus` | no | Dioxus framework adapter traits |
| `pty-tests` | no | Pseudo-terminal end-to-end test targets |

---

## Platform Support (`v0.39.2`)

| Platform | Status | Verification |
| --- | --- | --- |
| macOS `aarch64` | Supported | Full test suite (`5,371` tests, `2,801` `--no-default-features` lib tests), PTY suites, benchmark budgets, and signed demos |
| macOS `x86_64` | Supported | Signed and Apple-notarized Universal macOS demo binaries |
| Linux `aarch64` (glibc / musl) | Supported | Native Ubuntu 24.04 ARM64 library test suite (`2,963/2,963`), cross-compiled glibc 2.31 and static musl builds |
| Linux `x86_64` (glibc / musl) | Supported | Cross-compiled glibc 2.31 and static musl builds; headless runtime verified |
| Windows `x86_64` / `aarch64` | Supported | Native Windows 11 ARM64 library test suite (`2,908/2,908`, zero warnings), `x86_64-pc-windows-msvc` strict Clippy, console raw mode & UTF-16 output |
| WebAssembly (`wasm32`) | Supported | Playable browser demo (`web/demo.wasm`) compiled and verified from `web/wasm-demo` |
| FreeBSD `x86_64` | Experimental | Cross-compiled builds; native runtime verification pending |

---

## Examples & Showcase Binary

Run any of the **91 examples** in [`examples/`](examples/) (`examples/README.md` indexes all of them):

```bash
cargo run --example 00_launcher            # List all examples
cargo run --example 01_hello_terminal      # Minimal full lifecycle baseline
cargo run --example 68_phong_scene         # 3D half-block Phong lighting
cargo run --example 97_slideshow_animation # 6-slide animated presentation & Spring lab
cargo run --example 98_graphics_and_effects # Split-screen RGBA graphics & CellEffect gallery
cargo run --example 17_markdown            # Streaming CommonMark + GFM
cargo run --example 91_report_card         # CLI StageStrip + ResultCard + SVG
cargo run --bin demo_showcase              # Interactive Developer Workbench
cargo run --bin demo_showcase -- --tour
cargo run --bin demo_showcase -- --check-updates
```

---

## Build Profiles & Footprint

| Profile | Command | Private Registry Deps | Verified Baseline (`0.39.2`) |
| --- | --- | --- | --- |
| Minimal core | `cargo check --no-default-features` | `0` (`crates.io` only) | `2,797+` lib tests passing; isolated `crates.io`-only compile verified |
| Default (`markdown`) | `cargo check` | `0` (`crates.io` only) | In-tree Kitty/Sixel graphics + streaming Markdown |
| Crate archive | `cargo package -p cellblit` | `0` in default builds | ~`3.5 MiB` compressed (excludes gallery assets, browser bundle, and internal folders) |
| WebAssembly demo | `cargo build --manifest-path web/wasm-demo/Cargo.toml --target wasm32-unknown-unknown --release` | `0` (`crates.io` only) | ~`762 KiB` self-contained `.wasm` binary |

---

## Development & Testing

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo doc --no-deps --all-features
```

Run pseudo-terminal end-to-end suites on Unix with:

```bash
cargo test --features pty-tests --test terminal_restore_pty -- --test-threads=1
```

---

## License, Security, Support & Attribution

- **License:** `cellblit` is licensed under `Apache-2.0` (see [`LICENSE`](LICENSE)).
- **Security:** Report vulnerabilities privately following [`SECURITY.md`](SECURITY.md).
- **Support:** See [`SUPPORT.md`](SUPPORT.md).
- **Code of Conduct:** Contributors follow [`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md).
- **Notices:** Required upstream and vendored MIT notices are preserved verbatim in [`NOTICE.md`](NOTICE.md) and [`third-party-notices/`](third-party-notices/).
