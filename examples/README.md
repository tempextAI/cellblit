# CellBlit examples

Runnable examples for the `cellblit` terminal rendering engine.

## All example files

The directory holds 91 example files. The first line of each file's
module comment gives the description below, shortened in a few rows.

| File | What it shows | Run |
| --- | --- | --- |
| `00_launcher.rs` | Example Launcher | `cargo run --example 00_launcher` |
| `01_hello_terminal.rs` | Basic Terminal Rendering | `cargo run --example 01_hello_terminal` |
| `02_colors.rs` | Colors and Color Blending | `cargo run --example 02_colors` |
| `03_styles.rs` | Text Styles and Attributes | `cargo run --example 03_styles` |
| `04_drawing.rs` | Drawing Primitives | `cargo run --example 04_drawing` |
| `05_scissor.rs` | Scissor Clipping | `cargo run --example 05_scissor` |
| `06_opacity.rs` | Opacity | `cargo run --example 06_opacity` |
| `07_input.rs` | Keyboard and Mouse Input | `cargo run --example 07_input` |
| `08_animation.rs` | Simple Animation Loop and Timeline | `cargo run --example 08_animation` |
| `09_text_buffer.rs` | `TextBuffer` and Styled Segments | `cargo run --example 09_text_buffer` |
| `11_highlighting.rs` | Syntax highlighting demonstration | `cargo run --example 11_highlighting` |
| `15_dashboard.rs` | Multi-Panel Dashboard Layout | `cargo run --example 15_dashboard` |
| `16_layered_diorama.rs` | Layered Diorama | `cargo run --example 16_layered_diorama` |
| `17_markdown.rs` | Markdown Rendering | `cargo run --features markdown --example 17_markdown` |
| `18_qrcode.rs` | QR Code — port of the pinned upstream `qrcode-demo.ts` | `cargo run --features qrcode --example 18_qrcode` |
| `19_notifications.rs` | Terminal Desktop Notifications (OSC 9 and OSC 777) | `cargo run --example 19_notifications` |
| `20_truncation.rs` | Text Truncation | `cargo run --example 20_truncation` |
| `21_diff.rs` | Buffer Diff Visualization | `cargo run --example 21_diff` |
| `22_input_debug.rs` | Keypress Debug, a key, paste and raw-input inspector | `cargo run --example 22_input_debug` |
| `23_leptos_counter.rs` | Framework Adapter — Leptos Counter | `cargo run --features framework-leptos --example 23_leptos_counter` |
| `24_console.rs` | Console Demo — Streaming Text Output | `cargo run --example 24_console` |
| `25_keymap.rs` | Keymap Demo — Key Binding Registry | `cargo run --example 25_keymap` |
| `26_scroll.rs` | Scroll Example — bounded viewport over clipped content | `cargo run --example 26_scroll` |
| `27_text_table.rs` | Text Table Demo — Tabular Layout with Aligned Columns | `cargo run --example 27_text_table` |
| `28_extmarks.rs` | Extmarks Demo — Virtual Text Annotations | `cargo run --example 28_extmarks` |
| `29_slider.rs` | Slider Demo — Horizontal and Vertical Sliders | `cargo run --example 29_slider` |
| `30_select.rs` | Select Demo — Dropdown Select with Navigation | `cargo run --example 30_select` |
| `31_tabs.rs` | Tab Select, a port of the upstream tab-select demo | `cargo run --example 31_tabs` |
| `32_sticky_scroll.rs` | Sticky Scroll Demo — Fixed Headers in Scrollable Region | `cargo run --example 32_sticky_scroll` |
| `33_split_footer.rs` | Split footer streaming | `cargo run --example 33_split_footer` |
| `34_framebuffer.rs` | Framebuffer Demo — Half-Block Pixel Rendering | `cargo run --example 34_framebuffer` |
| `35_ascii_font.rs` | ASCII Font Demo, a port of the upstream `fonts.ts` demo | `cargo run --example 35_ascii_font` |
| `36_nested_zindex.rs` | Nested Z-Index Demo — parent and child layer order | `cargo run --example 36_nested_zindex` |
| `37_relative_positioning.rs` | Relative Positioning Demo — Percentage-Based Layout | `cargo run --example 37_relative_positioning` |
| `38_vnode_composition.rs` | `VNode` Composition Demo — Virtual DOM Tree Rendering | `cargo run --example 38_vnode_composition` |
| `39_sprite_particle.rs` | Sprite Particle Generator, a port of the pinned upstream demo | `cargo run --example 39_sprite_particle` |
| `40_hast_syntax.rs` | HAST Syntax Demo — Syntax Tree to Styled Text Mapping | `cargo run --example 40_hast_syntax` |
| `41_focus_restore.rs` | Focus Restore Demo — Focus Management with Overlay Stack | `cargo run --example 41_focus_restore` |
| `42_fractal_shader.rs` | Mandelbrot Shader Demo — CPU Fractal Rendering | `cargo run --example 42_fractal_shader` |
| `43_shader_cube.rs` | Shader Cube Demo — Wireframe 3D Rotating Cube | `cargo run --example 43_shader_cube` |
| `44_text_node.rs` | Text Node Demo — Rich Text Formatting Tree | `cargo run --example 44_text_node` |
| `45_live_state.rs` | Live State — HAST document + reactive re-render | `cargo run --example 45_live_state` |
| `47_scrollbox_mouse.rs` | Scrollbox with Mouse Wheel + Scrollbar — promoted `ScrollView` | `cargo run --example 47_scrollbox_mouse` |
| `48_split_mode.rs` | Split Mode - promoted `SplitPane` | `cargo run --example 48_split_mode` |
| `49_hit_test.rs` | Hit Test + `FocusStack` | `cargo run --example 49_hit_test` |
| `55_water_ripple.rs` | Water Ripple — stateless cursor-driven CPU shader | `cargo run --example 55_water_ripple` |
| `56_input_select_layout.rs` | Input and Select Layout, a port of the upstream demo | `cargo run --example 56_input_select_layout` |
| `57_mouse_interaction.rs` | Mouse Interaction — trails, clickable cells, and draggable boxes | `cargo run --example 57_mouse_interaction` |
| `58_text_selection.rs` | Text Selection Across Blocks | `cargo run --example 58_text_selection` |
| `59_text_diff.rs` | Text Diff Viewer — port of the upstream `diff-demo.ts` | `cargo run --example 59_text_diff` |
| `60_full_unicode.rs` | Full Unicode — Complex Graphemes Everywhere | `cargo run --example 60_full_unicode` |
| `61_links.rs` | OSC 8 Hyperlinks | `cargo run --example 61_links` |
| `62_markdown_code_blocks.rs` | Markdown Custom Code Block Rendering | `cargo run --example 62_markdown_code_blocks` |
| `63_wide_grapheme_overlay.rs` | Wide Grapheme Overlay | `cargo run --example 63_wide_grapheme_overlay` |
| `64_clipboard_paste.rs` | OSC 52 Clipboard Copy + Bracketed Paste | `cargo run --example 64_clipboard_paste` |
| `65_terminal_title.rs` | OSC Terminal Window Title | `cargo run --example 65_terminal_title` |
| `66_code_view.rs` | Code viewer with gutter, diff marks, and diagnostics | `cargo run --example 66_code_view` |
| `67_plugin_slots.rs` | Plugin Slots — Deterministic Plugin Contributions | `cargo run --example 67_plugin_slots` |
| `68_phong_scene.rs` | Phong Scene — CPU port of upstream `lights-phong-demo.ts` | `cargo run --example 68_phong_scene` |
| `69_golden_star.rs` | Golden Star — CPU port of upstream `golden-star-demo.ts` | `cargo run --example 69_golden_star` |
| `70_draggable_cube.rs` | Draggable Cube — CPU port of upstream `draggable-three-demo.ts` | `cargo run --example 70_draggable_cube` |
| `71_sprite_animation.rs` | Sprite Animation — Procedural Atlas Playback | `cargo run --example 71_sprite_animation` |
| `72_static_sprite.rs` | Static Sprite — Placement, Scaling, and Transparency | `cargo run --example 72_static_sprite` |
| `73_texture_loading.rs` | Texture Loading — Procedural Textures and Sampling Modes | `cargo run --example 73_texture_loading` |
| `74_physics_2d.rs` | 2D Physics — deterministic rigid-body playground | `cargo run --example 74_physics_2d` |
| `75_native_audio.rs` | Native Audio — WAV Mixer with Sound Groups and Level Meters | `cargo run --features audio --example 75_native_audio` |
| `76_audio_capture.rs` | Audio Capture — Level Meter and Buffer Telemetry | `cargo run --features audio --example 76_audio_capture` |
| `77_audio_streaming.rs` | Audio Streaming — Bounded State Machine with Spectrum View | `cargo run --features audio --example 77_audio_streaming` |
| `78_grayscale_buffer.rs` | Grayscale Buffer — 1x cells against 2x supersampling | `cargo run --example 78_grayscale_buffer` |
| `79_text_wrap.rs` | Text Wrap — character wrapping against word wrapping | `cargo run --example 79_text_wrap` |
| `80_semantic_snapshot.rs` | Answer `termctrl` semantic snapshot requests | `cargo run --features termctrl --example 80_semantic_snapshot` |
| `81_scroll_box.rs` | Scroll Box — the retained scrollable container | `cargo run --example 81_scroll_box` |
| `82_input_textarea.rs` | Input and Textarea — the retained editable renderables | `cargo run --example 82_input_textarea` |
| `83_surface.rs` | Surface — the retained Kitty graphics image primitive | `cargo run --example 83_surface` |
| `84_markdown_diagram.rs` | Markdown Diagram — a fenced block drawn by the caller | `cargo run --example 84_markdown_diagram` |
| `85_underline_styles.rs` | Extended underline styles and overline | `cargo run --example 85_underline_styles` |
| `86_embedded_terminal.rs` | Embedded terminal screen | `cargo run --features terminal-embed --example 86_embedded_terminal` |
| `87_image.rs` | retained image decoding and terminal protocol selection | `cargo run --features image --example 87_image` |
| `88_selection.rs` | Mouse selection in the retained tree | `cargo run --example 88_selection` |
| `89_inline_output.rs` | Inline output above a live footer | `cargo run --example 89_inline_output` |
| `90_program_status.rs` | Program status (OSC 7501) with OSC 9;4 and notification fallbacks | `cargo run --example 90_program_status` |
| `91_report_card.rs` | Report cards for command-line tools (`cellblit::report`) | `cargo run --example 91_report_card` |
| `92_video.rs` | Local MOV/MP4 H.264 playback through configured `FFmpeg` tools | `cargo run --features video --example 92_video` |
| `93_video_puzzle.rs` | Local-video 3×3 puzzle with one decoder per tile | `cargo run --features video --example 93_video_puzzle` |
| `97_slideshow_animation.rs` | Interactive 6-slide animation studio (Spring physics, half-block plasma, CellEffect, SurfaceStack, Kitty/Sixel telemetry) | `cargo run --example 97_slideshow_animation` |
| `98_graphics_and_effects.rs` | Graphical rendering gallery with split-screen CellEffect presets and Kitty/Sixel wire metrics | `cargo run --example 98_graphics_and_effects` |
| `acceptance_engine.rs` | Local JSON-lines adapter for the six-mode acceptance application | `cargo run --example acceptance_engine` |
| `editor.rs` | Interactive editor example demonstrating the full `OpenTUI` rendering loop | `cargo run --example editor` |
| `hello.rs` | Simple hello world example | `cargo run --example hello` |
| `terminal_restore_probe.rs` | Terminal restore probe — a controllable child for the PTY restore tests | `cargo run --example terminal_restore_probe` |
| `threaded.rs` | Example demonstrating the threaded renderer | `cargo run --example threaded` |

## Selected examples in detail

### 01_hello_terminal.rs — baseline

A minimal end-to-end renderer example that draws to the terminal and exits on key press.

**Classification:** baseline — protected regression candidate kept closest to upstream demo intent.

```bash
cargo run --example 01_hello_terminal
```

Shows basic renderer setup, buffer drawing, and clean terminal restoration.

### 02_colors.rs — showcase

Demonstrates CellBlit's RGBA color system, alpha blending, and gradients.

**Classification:** showcase — visual renderer capability demo, not a baseline contract.

```bash
cargo run --example 02_colors
```

Shows color creation methods (RGB, hex, HSV), `set_blended` alpha compositing, and `lerp` gradients.

### 03_styles.rs — showcase

Demonstrates text attributes, style builder usage, and background colors.

**Classification:** showcase — style coverage beyond the protected baseline path.

```bash
cargo run --example 03_styles
```

Shows bold/italic/underline/dim/inverse/strikethrough, builder patterns, and color combos.

### 04_drawing.rs — showcase

Demonstrates drawing primitives (boxes, lines, fills) and simple layouts.

**Classification:** showcase — drawing primitive composition demo.

```bash
cargo run --example 04_drawing
```

Shows box styles, horizontal/vertical lines, filled rectangles, and composite panels.

### 05_scissor.rs — showcase

Demonstrates scissor clipping with nested clip regions.

**Classification:** showcase — clipping behavior is important, but this is not the protected baseline.

```bash
cargo run --example 05_scissor
```

Shows how `push_scissor` limits drawing and how nested clips intersect.

### 06_opacity.rs — showcase

Demonstrates opacity stack and alpha blending for layered UI elements.

**Classification:** showcase — layered rendering demonstration.

```bash
cargo run --example 06_opacity
```

Shows global opacity with overlays and blended rectangles.

### 07_input.rs — showcase

Demonstrates keyboard and mouse input parsing with `InputParser`.

**Classification:** showcase — interactive input demo outside the baseline contract.

```bash
cargo run --example 07_input
```

Shows latest key/mouse events and exits on `q` or Ctrl+C.

### 08_animation.rs — showcase

Demonstrates a simple render loop with a moving sprite.

**Classification:** showcase — animation and frame pacing demo.

```bash
cargo run --example 08_animation
```

Shows frame pacing and a bouncing dot animation.

### 09_text_buffer.rs — showcase

Demonstrates TextBuffer highlights and styled segments rendering.

**Classification:** showcase — richer text rendering coverage beyond baseline.

```bash
cargo run --example 09_text_buffer
```

Shows styled text, log formatting, and wide-character width handling.

### hello.rs — auxiliary

A minimal buffer creation example that doesn't require terminal I/O.

**Classification:** auxiliary — fast non-TTY validation surface, not a baseline demo.

```bash
cargo run --example hello
```

Shows basic usage of `OptimizedBuffer`, `Style`, `Rgba`, and box drawing.

### editor.rs — showcase

A complete interactive editor demonstrating the full rendering loop.

**Classification:** showcase — complex integration demo that can reveal renderer issues without expanding the baseline guarantee.

```bash
cargo run --example editor
```

**Features demonstrated:**
- Double-buffered rendering for flicker-free updates
- Full keyboard input with modifiers (Ctrl, Alt, Shift)
- SGR mouse tracking with click-to-position
- Visual line navigation for wrapped text
- Word boundary movement (Ctrl+Arrow keys)
- Efficient diff-based screen updates

**Controls:**
- Arrow keys: Move cursor
- Ctrl+Left/Right: Move by word
- Home/End: Line start/end
- Page Up/Down: Scroll
- Mouse click: Position cursor
- Ctrl+W: Toggle word wrap mode (none/word/char)
- Ctrl+L: Toggle line numbers
- Ctrl+D: Toggle debug overlay (shows FPS stats)
- Ctrl+Q: Quit

### 11_highlighting.rs — showcase

Demonstrates syntax highlighting with theme switching.

**Classification:** showcase — higher-level highlighted rendering demo.

```bash
cargo run --example 11_highlighting
```

**Features demonstrated:**
- Built-in Rust tokenizer integration
- Theme switching at runtime
- Highlighted rendering via `EditorView`

**Controls:**
- 1-4: Switch themes (Dark, Light, Solarized, High Contrast)
- q / Ctrl+C: Quit

### 15_dashboard.rs — showcase

Demonstrates a multi-panel dashboard layout with focus switching.

**Classification:** showcase — multi-panel layout and focus demo.

```bash
cargo run --example 15_dashboard
```

**Features demonstrated:**
- Split-pane layout with sidebar, main panel, and log panel
- Focus indicator (Tab / Shift+Tab)
- Scissoring per panel
- Simulated metrics updates

### threaded.rs — showcase

Demonstrates `ThreadedRenderer` to move terminal I/O off the main thread.

**Classification:** showcase — advanced integration path for threaded rendering.

```bash
cargo run --example threaded
```

**Features demonstrated:**
- Channel-based render thread
- `ThreadedRenderer::present()` and `shutdown()`

## Debug Mode


The editor example has a built-in debug overlay toggled with Ctrl+D that shows:
- Frame rate (FPS)
- Render statistics
- Buffer dimensions

For verbose logging to stderr, you can modify the example or use the debug overlay.

## Architecture

The examples demonstrate CellBlit's key components:

1. **Terminal Setup**: `Renderer::new_with_options()` handles:
   - Alternate screen
   - Raw mode
   - Mouse tracking
   - Capability detection

2. **Rendering Loop**:
   ```rust
   loop {
       renderer.clear();              // Clear back buffer
       // ... draw to renderer.buffer() ...
       renderer.present()?;           // Swap and render diff
       // ... handle input ...
   }
   ```

3. **Input Handling**: `InputParser::parse()` converts raw bytes to events:
   - `Event::Key(KeyEvent)` - Keyboard input
   - `Event::Mouse(MouseEvent)` - Mouse clicks/motion/scroll
   - `Event::Resize(ResizeEvent)` - Terminal resize
   - `Event::Paste(PasteEvent)` - Bracketed paste

4. **Cleanup**: Automatic via `Drop` - terminal state is restored even on panic.

## Creating Your Own Application

```rust
use cellblit::{
    InputParser, Renderer, RendererOptions, Rgba, Style,
    terminal::terminal_size,
    input::{Event, KeyCode, ParseError},
};
use std::io::{self, Read};

fn main() -> io::Result<()> {
    // 1. Get terminal size
    let (width, height) = terminal_size().unwrap_or((80, 24));

    // 2. Create renderer (handles terminal setup)
    let options = RendererOptions {
        use_alt_screen: true,
        hide_cursor: false,
        enable_mouse: true,
        query_capabilities: true,
    };
    let mut renderer = Renderer::new_with_options(width as u32, height as u32, options)?;

    // 3. Main loop
    let mut parser = InputParser::new();
    let mut input_buf = [0u8; 64];
    let stdin = io::stdin();

    loop {
        // Draw
        renderer.clear();
        renderer.buffer().draw_text(1, 1, "Hello, CellBlit!", Style::fg(Rgba::WHITE));
        renderer.present()?;

        // Read input
        if let Ok(n) = stdin.lock().read(&mut input_buf) {
            if n > 0 {
                match parser.parse(&input_buf[..n]) {
                    Ok((Event::Key(key), _)) if key.is_ctrl_c() || key.code == KeyCode::Char('q') => {
                        break;
                    }
                    _ => {}
                }
            }
        }
    }

    // 4. Cleanup is automatic
    Ok(())
}
```
