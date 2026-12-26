# As-Built Architecture (`cellblit` v0.39.2)

`cellblit` is a renderer-first terminal UI engine written in Rust (Edition 2024, MSRV `1.100`). It separates cell-level rendering, diff encoding, and terminal lifecycle from application structure so callers can adopt any level independently: direct cell buffers, multi-layer compositing, a retained renderable tree, streaming Markdown, or headless frame export.

This document describes the built library as verified in `src/` (`628` Rust source files). For an interactive visual walkthrough with clickable layer inspection, step-by-step runtime traces, build-profile previews, and a computer-science glossary, open the offline [Official Architecture Explainer Infographic](web/architecture-infographic.html).

---

## 1. System Context and Layered Architecture

Each layer builds strictly on the layer beneath it. Lower layers never import retained widgets or optional media codecs, keeping `--no-default-features` builds compact and free of heavyweight transitive dependencies.

```mermaid
flowchart TD
    classDef host fill:#EEF2FF,stroke:#4F46E5,color:#111418
    classDef high fill:#FEF3C7,stroke:#D97706,color:#111418
    classDef mid fill:#E0F2FE,stroke:#0284C7,color:#111418
    classDef core fill:#ECFDF5,stroke:#059669,color:#111418
    classDef io fill:#F3F4F6,stroke:#4B5563,color:#111418

    App["Rust Application or CLI Tool"]:::host
    Adapters["Framework Adapters (Leptos / Dioxus traits)"]:::host
    Wasm["Browser WASM Host (web/wasm-demo + xterm.js)"]:::host

    subgraph HighLevel["High-Level Cell Producers"]
        Retained["retained/ (CliRenderer + 25 Renderables)"]:::high
        Markdown["markdown/ + hast/ + highlight/"]:::high
        Media["image/ + video + audio/ + qrcode/"]:::high
        Report["report/ (StageStrip, ResultCard, SVG) + projection/"]:::high
    end

    subgraph Composition["Composition, Text and Effects"]
        Surface["surface/ (SurfaceStack, BlendMode, SplitPane, ScrollView)"]:::mid
        Text["text/ (TextBuffer, EditBuffer, EditorView, Extmarks)"]:::mid
        Unicode["unicode/ (Unicode 17 width, graphemes, bidi, NFC/NFD)"]:::mid
        Anim["animation/ (Timelines) + post/ (Color Matrices and Effects)"]:::mid
    end

    subgraph RenderCore["Rendering Engine Core"]
        Buffer["buffer/ (OptimizedBuffer, Scissor/Opacity Stacks, Layout Split)"]:::core
        Pools["grapheme_pool/ + link.rs (Refcounted Pools + LinkPolicy)"]:::core
        Diff["renderer/ (BufferDiff, DECSTBM Scroll, HitGrid, ThreadedRenderer)"]:::core
        Ansi["ansi/ (Delta SGR, TrueColor/256/16, OSC 8/52/7501/7577)"]:::core
    end

    subgraph PlatformIO["Terminal I/O, Input and Graphics"]
        Term["terminal/ (Raw Mode, Capabilities, Loop, In-Tree Kitty/Sixel)"]:::io
        Input["input/ (InputPump, ProbeFilter, StdinParser, MouseParser)"]:::io
        Clip["clipboard/ (OSC 52 + Local Clipboard Service)"]:::io
    end

    App --> Retained
    App --> Buffer
    App --> Report
    Adapters --> Retained
    Wasm --> Buffer
    Wasm --> Markdown

    Retained --> Surface
    Retained --> Text
    Retained --> Media
    Markdown --> Text
    Report --> Buffer
    Surface --> Buffer
    Text --> Unicode
    Text --> Buffer
    Anim --> Buffer
    Media --> Buffer

    Buffer --> Pools
    Buffer --> Diff
    Diff --> Ansi
    Ansi --> Term
    Term --> Input
    Input --> App
    Clip --> Term
```

---

## 2. Frame Render, Diff, and Scroll Pipeline

`Renderer` (direct) and `ThreadedRenderer` (dedicated I/O worker with bounded `sync_channel(1)` backpressure) maintain front and back `OptimizedBuffer` cell grids. Only changed cells cross the wire, and unchanged frames emit zero bytes.

```mermaid
sequenceDiagram
    participant App as Application / CliRenderer
    participant Buf as Back OptimizedBuffer
    participant Surf as SurfaceStack
    participant Ren as Renderer / ThreadedRenderer
    participant Scroll as Scroll Detector
    participant Diff as BufferDiff
    participant Ansi as AnsiWriter
    participant Out as Terminal stdout / WASM Memory

    App->>Buf: draw_text_fitted_sanitized / fill_rect / draw_box
    opt Multi-layer compositing
        App->>Surf: composite_to_buffer()
        Surf->>Buf: Porter-Duff alpha / add / multiply blend
    end
    App->>Ren: present() / try_present()

    alt Resume pending after SIGCONT
        Ren->>Ren: mark force_redraw
    end

    alt Alternate screen and plain diff exceeds row cost
        Ren->>Scroll: hash-match unique rows into moved hunks
        Scroll->>Ansi: emit DECSTBM + SU/SD and shift front grid
    end

    Ren->>Diff: compute_into(front, back)
    Diff-->>Ren: coalesced DirtyRegions and change_count

    alt change_count == 0 and no sideband
        Ren-->>App: emit 0 bytes (no-op)
    else force_redraw or >50% cells changed
        Ren->>Ansi: write_frame (DEC 2026 sync bracket)
        Ansi->>Out: minimal delta ANSI stream
    else incremental update
        Ren->>Ansi: write_dirty_regions (DEC 2026 sync bracket)
        Ansi->>Out: minimal delta ANSI stream
    end

    Ren->>Ren: swap(front, back)
    Ren->>Buf: clear_with_pool(back)
```

### Key Pipeline Properties

- **Zero steady-state allocations:** `BufferDiff::compute_into` reuses its dirty-region storage across frames; `Cell` equality uses packed bit comparison (`bits_eq`).
- **Color representation:** `Rgba` stores four `f32` channels in `[0.0, 1.0]`, keeping `Cell` compact while providing exact round-trips from 8-bit RGB/hex inputs and smooth Porter-Duff blending.
- **Byte-cost cursor planning:** `AnsiWriter` tracks cursor coordinates, active SGR attributes, and active OSC 8 link IDs, choosing the shortest cursor movement and omitting redundant SGR/color escapes.
- **Structured frame export:** `GpuFrameExport` (`src/renderer/gpu_export.rs`) exports bounded damage rectangles and cell runs directly without ANSI serialization for native GPU presenters.
- **Screen modes:** Supports alternate screen, primary screen, and a split footer anchored below normal terminal scrollback, switchable at runtime.

---

## 3. Input, Capabilities, and Terminal Lifecycle

Terminal queries and user input share one stdin stream. `InputPump` and `ProbeFilter` separate asynchronous capability replies from user keystrokes before events reach the application.

```mermaid
flowchart LR
    classDef wire fill:#F3F4F6,stroke:#4B5563,color:#111418
    classDef parse fill:#E0F2FE,stroke:#0284C7,color:#111418
    classDef state fill:#ECFDF5,stroke:#059669,color:#111418
    classDef app fill:#EEF2FF,stroke:#4F46E5,color:#111418

    Raw["Raw stdin bytes + OS Signals"]:::wire
    Sig["Opt-in SIGWINCH / SIGTSTP / SIGCONT Flags"]:::wire
    Pump["InputPump (Chunk-Invariant Buffer + Lone-Esc Timer)"]:::parse
    Filter["ProbeFilter (DA1, DECRPM, XTVERSION, OSC 10/11, CSI 14t, DEC 2031)"]:::parse
    Caps["Capabilities State (Color, Kitty, Sixel, Sync, Links, Width)"]:::state
    Parser["StdinParser + MouseParser (Kitty CSI u, Xterm, SGR Mouse, Paste)"]:::parse
    Events["Typed Events (KeyEvent, MouseEvent, PasteEvent, Resize, ColorScheme)"]:::app
    Loop["TerminalLoop / CliTerminalLoop (Raw Mode + Guaranteed Drop Restore)"]:::app

    Raw --> Pump
    Sig --> Loop
    Pump --> Filter
    Filter -- "capability replies" --> Caps
    Filter -- "user input bytes" --> Parser
    Parser --> Events
    Caps --> Loop
    Events --> Loop
```

### Lifecycle Guarantees

- **Guaranteed terminal restoration:** `RawModeGuard` and `Terminal` restore cooked mode, alternate screen, mouse tracking, bracketed paste, Kitty keyboard protocol, and cursor visibility on normal exit, error unwind, or panic hook.
- **Polite signal ownership:** `Renderer` does not install process-wide `SIGWINCH` or suspend handlers by default. Applications opt in explicitly (`install_resize_handler`, `install_suspend_handler`), and signal handlers set only atomic flags.
- **Chunk-boundary invariance:** `InputParser` and `StdinParser` produce identical event streams regardless of how escape sequences are split across OS `read()` calls, with `LONE_ESC_DELAY` disambiguating standalone Escape from incomplete CSI/SS3 prefixes.
- **In-tree graphics protocols (`src/terminal/graphics/engine/`):** Encodes Kitty direct, shared-memory/file, and Unicode placeholder transfers (with optional RFC-1950 `kitty-zlib` compression), iTerm2 inline images, and quantized Sixel output with tmux passthrough and zero external graphics crate dependencies.

---

## 4. Bounded Memory, Pooling, and Security Architecture

Untrusted text, variable-width Unicode graphemes, and terminal escape streams pass through explicit bounds and sanitization before reaching output buffers.

```mermaid
flowchart TD
    classDef untrusted fill:#FEE2E2,stroke:#DC2626,color:#111418
    classDef guard fill:#FEF3C7,stroke:#D97706,color:#111418
    classDef pool fill:#ECFDF5,stroke:#059669,color:#111418
    classDef safe fill:#E0F2FE,stroke:#0284C7,color:#111418

    Untrusted["Untrusted Text, URLs, Paste Bytes, Titles"]:::untrusted

    San["sanitize_untrusted_terminal_text + fit_sanitized_text_to_width"]:::guard
    LinkGuard["LinkPolicy (Scheme Allowlist + Control-Byte Rejection)"]:::guard
    PasteGuard["Bracketed Paste Size Cap + Recovery"]:::guard
    StackGuard["Scissor & Opacity Stacks (Bounded at 256)"]:::guard

    GPool["GraphemePool (Refcounted, Soft/Hard Caps, Zero-Remap Compaction)"]:::pool
    LPool["LinkPool (Deduplicated OSC 8 IDs)"]:::pool
    WidthSnap["Immutable WidthProfile Snapshots (Unicode 17 / WcWidth / NoZwj)"]:::pool

    OutBuf["OptimizedBuffer Cell Grid"]:::safe
    Proj["Read-Only Projection (SemanticNodeId, 4 Mandatory Zones, M0-M3)"]:::safe

    Untrusted --> San --> OutBuf
    Untrusted --> LinkGuard --> LPool --> OutBuf
    Untrusted --> PasteGuard --> OutBuf
    StackGuard --> OutBuf
    GPool --> OutBuf
    WidthSnap --> GPool
    OutBuf --> Proj
```

### Security and Safety Controls

- **Sanitize-before-fit fast path:** `fit_sanitized_text_to_width` and `OptimizedBuffer::draw_text_fitted_sanitized` borrow clean UTF-8 with zero heap allocation when no C0 (`< 0x20`), DEL (`0x7f`), or C1 UTF-8 control byte is present, and strip ESC/CSI/OSC/DCS/APC/C1/C0 sequences before column measurement otherwise.
- **OSC 8 and title hardening:** `LinkPool` enforces `LinkPolicy` scheme allowlists and strips control bytes; window title and program-status writers filter C0/C1 escape bytes.
- **Bounded stacks and pools:** Scissor and opacity stacks are capped at `256` entries; `GraphemePool` supports configurable entry limits and zero-remapping compaction; coordinate math uses saturating/checked arithmetic.
- **`unsafe_code` quarantine:**
  - Root `Cargo.toml` and `src/lib.rs` set `unsafe_code = "deny"`.
  - Pure-safe modules (`src/projection/`, `src/terminal/graphics/`, `src/input/pump.rs`, `src/media_budget.rs`, `src/renderer/frame_budget.rs`, `src/terminal/profile.rs`, `src/retained/kitty_file_transport.rs`) enforce `#![forbid(unsafe_code)]`.
  - `unsafe` is confined strictly to OS FFI boundaries (POSIX `termios`/`ioctl`/`sigaction`, Win32 Console API in `src/terminal/windows/`, and Linux `dlopen("libasound.so.2")` stderr silencing in `src/audio/device.rs`), each with explicit `#[allow(unsafe_code)]` and `// SAFETY:` comments.

---

## 5. Playable WebAssembly Browser Demo (`web/`)

The browser demo compiles the real `cellblit` Rust rendering pipeline (`OptimizedBuffer` -> `SurfaceStack` -> `MarkdownRenderer` -> `BufferDiff` -> `AnsiWriter` + `InputParser`) to `wasm32-unknown-unknown` and streams live ANSI diffs into a vendored copy of `@xterm/xterm` `6.0.0` with zero CDN dependencies.

```mermaid
flowchart LR
    classDef browser fill:#EEF2FF,stroke:#4F46E5,color:#111418
    classDef wasm fill:#ECFDF5,stroke:#059669,color:#111418

    UI["index.html + app.js (Controls, ResizeObserver, rAF Loop)"]:::browser
    Xterm["Vendored xterm.js 6.0.0 (SGR Mouse + Keyboard)"]:::browser
    WasmIn["WASM Linear Memory Input Buffer (demo_submit_input)"]:::wasm
    Engine["CellBlit Core (4 Interactive Scenes + BufferDiff + AnsiWriter)"]:::wasm
    WasmOut["WASM Linear Memory ANSI Buffer (demo_ansi_ptr / demo_ansi_len)"]:::wasm

    Xterm -- "UTF-8 / SGR mouse bytes" --> UI
    UI -- "copy input + demo_tick(dt)" --> WasmIn
    WasmIn --> Engine
    Engine --> WasmOut
    WasmOut -- "UTF-8 ANSI diff bytes" --> Xterm
```

---

## 6. As-Built Module Inventory (`src/`)

Counts below are measured directly from `src/` (`628` library `.rs` files, `253,171` total lines including in-module unit tests; excluding `src/bin/`).

| Module | Files | Lines | Feature Gate | Responsibility |
| --- | ---: | ---: | --- | --- |
| `src/retained/` | 199 | 74,386 | default (`image`/`video`/`terminal-embed`/`markdown` for optional widgets) | `CliRenderer`, `Renderable` tree, typed downcasting, scrollback queue, 25 built-in renderables |
| `src/terminal/` | 51 | 22,395 | default (`kitty-zlib` for `o=z`) | Raw mode (Unix + Windows), capability detection/queries, `TerminalLoop`, signal/suspend lifecycle, in-tree Kitty/Sixel/iTerm2 graphics encoder (`graphics/engine/`) |
| `src/text/` | 65 | 22,171 | default | Rope-backed `TextBuffer`, `EditBuffer`, `EditorView`, wrapping, extmarks, undo/redo, `CodeView`, `TextNode`, table width allocator |
| `src/renderer/` | 48 | 21,488 | default | Double-buffered `Renderer`, `ThreadedRenderer`, `BufferDiff`, DECSTBM scroll optimization, `HitGrid`, `FrameBudget`, `GpuFrameExport` |
| `src/input/` | 39 | 16,444 | default | `InputPump`, `ProbeFilter`, `StdinParser`, `InputParser`, `MouseParser`, Kitty CSI u, `FocusStack`, `ClickTracker`, scroll acceleration, keymaps |
| `src/buffer/` | 27 | 14,345 | default | `OptimizedBuffer`, scissor/opacity stacks, `split_rect`, `fit_text_to_width`, `fit_sanitized_text_to_width`, box drawing, pixel blocks, read-back |
| `src/highlight/` | 29 | 10,713 | default | Incremental tokenizers (Rust, Python, JS/TS, JSON, TOML, YAML, Markdown, shell, diff), `Theme` palettes, `fingerprint()` |
| `src/audio/` | 18 | 8,483 | `audio` | Mixer, WAV + pure-Rust MP3 (`nanomp3`) decode, radix-2 FFT spectrum, capture, streaming, WAV recorder (`cpal`) |
| `src/markdown/` | 14 | 7,316 | `markdown` (default) | Streaming CommonMark + GFM renderer (`pulldown-cmark`), kept prefix rows, tables, footnotes, syntax blocks, safe HTML subset, pluggable math hooks |
| `src/ansi/` | 18 | 7,306 | default | State-tracking `AnsiWriter`, SGR delta encoder, TrueColor/256/16 fallback, OSC 8/9/52/7501/7577 encoders |
| `src/framework/` | 21 | 9,128 | default (`framework-leptos`, `framework-dioxus`) | `FrameworkAdapter` traits, bounded framework-neutral retained host document, `ReactiveState` |
| `src/unicode/` | 8 | 3,264 | default | Unicode 17 grapheme clustering, CJK/WcWidth/NoZwj display widths, immutable `WidthProfile`, bidi reordering, NFC/NFD |
| `src/color/` + `color.rs` | 9 | 2,996 | default | `Rgba` (`f32`), Porter-Duff alpha blending, HSV, hex parsing, 256/16-color quantization |
| `src/grapheme_pool/` + `.rs` | 9 | 3,390 | default | Interned multi-codepoint grapheme storage, refcounting, capacity limits, zero-remapping compaction |
| `src/post/` | 8 | 3,531 | default | Color matrices, 8 filters, `BloomEffect`, and 6 stateful visual effects |
| `src/projection/` | 7 | 2,458 | default | Read-only semantic projection (`SemanticNodeId`, 4 mandatory zones, `M0`–`M3` tiers, `sanitize_untrusted_terminal_text`, steering custody, pure-Rust BLAKE3) |
| `src/surface/` | 6 | 2,238 | default | `SurfaceStack`, `CellLayer` (Alpha/Normal/Add/Multiply), `ScrollView`, `SplitPane` |
| `src/clipboard/` | 6 | 2,095 | `host-clipboard` | OSC 52 plus deadline-bounded local clipboard backend across macOS, Linux (Wayland/WSLg/X11), and Windows |
| `src/animation/` | 6 | 1,880 | default | `Timeline`, `TimelineEngine`, easings, and `AnimatedProperty` handles |
| `src/plugins/` | 3 | 1,589 | default | Deterministic framework-free `SlotRegistry` with captured hook errors |
| `src/cell/` + `cell.rs` | 4 | 1,536 | default | Copy-optimized `Cell`, `CellContent`, `CellAttributes`, `GraphemeId` |
| `src/console/` | 3 | 1,285 | default | Bounded `LogConsole` with follow-pin and ANSI-aware layout |
| `src/slot/` | 3 | 1,136 | default | Generational slot-map arena |
| `src/termctrl/` | 4 | 1,069 | `termctrl` (Unix) | Dependency-free newline-delimited JSON semantic snapshot server over Unix domain sockets |
| `src/video.rs` | 1 | 1,051 | `video` | Caller-supplied FFmpeg local MOV/MP4 playback bridged onto retained image placements |
| `src/report/` | 3 | 1,007 | default | CLI `StageStrip`, `ResultCard`, WCAG AA `ReportTheme` presets (`genesis_dark` / `genesis_light`), styled plain-text and SVG cell export |
| `src/hast/` | 3 | 935 | default | Hypertext AST (`HastNode` / `HastRecord`) to styled terminal runs |
| `src/image/` | 2 | 907 | `image` | Dimension-bounded PNG, JPEG, GIF, and WebP decoding (`png`, `zune-jpeg`, `gif`, `image-webp`, `moxcms`) |
| `src/link*`, `src/style*`, `src/media_budget.rs`, `src/clock.rs`, `src/qrcode/`, `src/event.rs`, `src/error.rs`, `src/lib.rs` | 13 | 5,306 | default (`qrcode`, `anstyle`) | OSC 8 `LinkPool` + link detection, `Style` + `anstyle` conversion, media memory budgets, injectable `Clock`, QR code cells, prelude and error types |

---

## 7. Feature and Dependency Architecture

| Build Profile | Cargo Flags | External Dependencies | Use Case |
| --- | --- | --- | --- |
| Minimal core | `--no-default-features` | `base64`, `bitflags`, `libc`, `ropey`, `tracing`, `unicode-*` (`crates.io` only) | Embedded CLI tools, smallest binary footprint, zero Markdown/media deps |
| Default | *(none)* | Minimal core + `pulldown-cmark`, `unicase` (`crates.io` only) | Full rendering, retained UI, in-tree Kitty/Sixel graphics, and streaming Markdown |
| Media & Graphics | `--features "image,video,audio,qrcode"` | Default + image decoders, `flate2` (`zlib-rs`), `cpal`, `nanomp3`, `qrcode` | Rich terminal workbenches with images, video, audio, and QR codes |
| Host Integration | `--features "host-clipboard,terminal-embed,termctrl,anstyle"` | Default + `vt100`, `anstyle` | Multiplexed workbenches, clipboard integration, semantic snapshots |
| WebAssembly | `--manifest-path web/wasm-demo/Cargo.toml --target wasm32-unknown-unknown` | Default (`markdown`) | Browser-playable terminal UI via `xterm.js` |

---

## 8. Verification Architecture

- **Unit and integration tests:** Over 5,300 tests spanning cell math, buffer diffing, Unicode 17 widths, streaming Markdown, retained widgets, security regressions (OSC 8 injection, paste overflow, title escape filtering), and WCAG AA theme contrast.
- **Pseudo-terminal (PTY) end-to-end suites (`--features pty-tests`):** Real PTY execution verifying terminal restoration on exit/signal, raw-mode cleanup, interactive demo controls, mouse/keyboard input, and visual regression snapshots.
- **Input fuzzing:** `cargo-fuzz` harness and regression corpus covering chunk-split ANSI/CSI/OSC/mouse/paste decoding.
- **Benchmark budgets:** Criterion micro-benchmarks and frame-time regression budgets (`<= 8.33 ms` 120 fps target) across idle, cursor-only, Unicode editing, document scroll, full damage, image churn, and resize workloads.
