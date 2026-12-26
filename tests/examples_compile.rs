//! Validates example builds and non-interactive execution.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SurfaceTier {
    CompileOnly,
    Run,
    Headless,
    Snapshot,
    Pty,
    InteractiveDocumented,
    /// Behind a non-default feature, so the default sweep cannot build it and
    /// the headless/snapshot tiers do not apply. It still has to compile and
    /// still has to say which feature it needs.
    FeatureGated,
}

#[derive(Clone, Copy, Debug)]
struct ExampleSurface {
    stem: &'static str,
    tier: SurfaceTier,
    reason: &'static str,
}

// Headless tiers do not cover interactive keyboard handling. The separate
// upstream_demo_parity script sends mouse input to examples 02, 03, 17, 28,
// 34, 37, 38, 40, 44, 45, 78, 79 and 87 before the resize checkpoint.
const IMPORTED_EXAMPLE_SURFACES: &[ExampleSurface] = &[
    ExampleSurface {
        stem: "acceptance_engine",
        tier: SurfaceTier::CompileOnly,
        reason: "JSON-lines rendering process for the six-mode acceptance application; driven over bounded JSON-lines stdin/stdout",
    },
    ExampleSurface {
        stem: "01_hello_terminal",
        tier: SurfaceTier::Pty,
        reason: "protected baseline example builds by default and requires PTY runtime proof",
    },
    ExampleSurface {
        stem: "02_colors",
        tier: SurfaceTier::Snapshot,
        reason: "visual showcase example now has deterministic headless snapshot parity in imported_demo_visual_snapshots",
    },
    ExampleSurface {
        stem: "03_styles",
        tier: SurfaceTier::Snapshot,
        reason: "style showcase now has deterministic headless snapshot parity in imported_demo_visual_snapshots",
    },
    ExampleSurface {
        stem: "04_drawing",
        tier: SurfaceTier::Snapshot,
        reason: "drawing primitive demo now has deterministic headless snapshot parity in imported_demo_visual_snapshots",
    },
    ExampleSurface {
        stem: "05_scissor",
        tier: SurfaceTier::Snapshot,
        reason: "clipping demo now has deterministic headless snapshot parity in imported_demo_render_snapshots",
    },
    ExampleSurface {
        stem: "06_opacity",
        tier: SurfaceTier::Snapshot,
        reason: "port of upstream opacity-example.ts with 1-4, A and Ctrl+C controls; the deterministic 80x24 headless frame is snapshot-locked in imported_demo_render_snapshots",
    },
    ExampleSurface {
        stem: "07_input",
        tier: SurfaceTier::Pty,
        reason: "interactive input example requires readiness-gated PTY parity in imported_demo_input_pty",
    },
    ExampleSurface {
        stem: "08_animation",
        tier: SurfaceTier::Snapshot,
        reason: "animation example now has deterministic headless snapshot parity in imported_demo_snapshots",
    },
    ExampleSurface {
        stem: "09_text_buffer",
        tier: SurfaceTier::Snapshot,
        reason: "text-buffer example now has deterministic headless snapshot parity in imported_demo_render_snapshots",
    },
    ExampleSurface {
        stem: "11_highlighting",
        tier: SurfaceTier::Snapshot,
        reason: "highlighting example now has deterministic headless snapshot parity in imported_demo_render_snapshots",
    },
    ExampleSurface {
        stem: "15_dashboard",
        tier: SurfaceTier::Snapshot,
        reason: "dashboard example has bounded sidebar navigation and deterministic headless snapshot parity in imported_demo_snapshots",
    },
    ExampleSurface {
        stem: "16_layered_diorama",
        tier: SurfaceTier::Snapshot,
        reason: "Phase 06 layered-surface demo must compile and run as the initial SurfaceStack illustration; deterministic headless JSON snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "17_markdown",
        tier: SurfaceTier::Snapshot,
        reason: "Markdown rendering and theme snapshots in imported_demo_dualmode_snapshots; the interactive demo switches themes on t and exits on q, Escape or Ctrl+C",
    },
    ExampleSurface {
        stem: "18_qrcode",
        tier: SurfaceTier::Snapshot,
        reason: "port of the pinned upstream qrcode demo: a URL field with the pinned textarea keys that need no selection (row moves, word and line deletes, undo and redo) over a half-block QR code with a quiet zone of four or more modules, encoded with the pinned encoder's cheapest numeric, alphanumeric and byte split, a UTF-8 ECI header and the level boost, scaled to fit and centred, or the fallback text when no scale fits; it requests modifyOtherKeys and, after the terminal's kitty reply, kitty keyboard flags as the pinned renderer does, and undoes them on exit; a raw ESC followed within about 100 ms by a control byte adds Alt to that key, as the pinned parser reads ESC and one control byte; Ctrl+N presets, Ctrl+T themes, Ctrl+A toggles the error-correction, scale-cap and quiet-zone panel, Tab focus; a payload that does not encode at the selected level keeps the last valid code with its level, scale cap, quiet zone and colours; the headless run replays a fixed key and resize script through the same key handler, reads every painted pixel back against the module grid and the library's three renderings back against the crate's grid, and is snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "19_notifications",
        tier: SurfaceTier::Snapshot,
        reason: "Phase 07 OSC 9 notification protocol demo must compile and run; deterministic headless JSON snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "20_truncation",
        tier: SurfaceTier::Snapshot,
        reason: "Phase 07 text truncation demo, a port of upstream text-truncation-demo.ts (middle truncation with a three-cell ellipsis, wrap cycling, column and panel sizes that follow resizes and upstream's Yoga layout), must compile and run; deterministic headless JSON snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "21_diff",
        tier: SurfaceTier::Snapshot,
        reason: "Phase 07 buffer diff engine demo must compile and run; deterministic headless JSON snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "22_input_debug",
        tier: SurfaceTier::Headless,
        reason: "port of the pinned upstream keypress-debug-demo.ts: status line, event feed, session and latest-event pane, footer and help box; ? help, Esc closes help, Shift+J JSON of the latest event, Shift+L clear, Ctrl+C quit, every other key recorded with the bytes it consumed and control characters escaped; terminal replies and skipped bytes are raw inputs, never keys; kitty keyboard flags 7 pushed after the terminal reports support. Interactive by default; --headless replays a fixed byte script through a ResponseScanner and the interactive decoder and handler. With --headless-dump-json, it prints the transcript, raw inputs, and screen rows",
    },
    ExampleSurface {
        stem: "23_leptos_counter",
        tier: SurfaceTier::Snapshot,
        reason: "Phase 08 framework adapter demo must compile and run with framework-leptos; deterministic headless JSON snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "00_launcher",
        tier: SurfaceTier::Run,
        reason: "Example launcher lists all demos and must compile and run",
    },
    ExampleSurface {
        stem: "editor",
        tier: SurfaceTier::Pty,
        reason: "full editor behavior requires PTY parity in imported_demo_input_pty",
    },
    ExampleSurface {
        stem: "hello",
        tier: SurfaceTier::Run,
        reason: "minimal non-TTY example is fast enough for required runtime validation",
    },
    ExampleSurface {
        stem: "threaded",
        tier: SurfaceTier::Snapshot,
        reason: "threaded example now has direct deterministic headless parity in imported_demo_threaded_parity",
    },
    // Phase 12 upstream parity demos — Tier 1 & 2
    ExampleSurface {
        stem: "24_console",
        tier: SurfaceTier::Snapshot,
        reason: "streaming console output with log-level coloring and scrollback; deterministic headless JSON snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "25_keymap",
        tier: SurfaceTier::Snapshot,
        reason: "keymap binding registration and key event dispatching, built on the library binding lookup in src/input/keymap.rs; deterministic headless JSON snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "26_scroll",
        tier: SurfaceTier::Snapshot,
        reason: "bounded ScrollView offset with a viewport scissor and auto-hidden scrollbar; headless replays a fixed key, wheel and resize script; deterministic headless JSON snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "27_text_table",
        tier: SurfaceTier::Snapshot,
        reason: "tabular layout with aligned columns and box-drawing borders; deterministic headless JSON snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "28_extmarks",
        tier: SurfaceTier::Snapshot,
        reason: "virtual text annotations with color-coded diagnostic markers; deterministic headless JSON snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "29_slider",
        tier: SurfaceTier::Snapshot,
        reason: "port of upstream slider-demo.ts: seven sliders (H1, H2, animated H3; V1, V2, V3, animated VA) with half-cell thumbs sized by viewPortSize, mouse press, drag, and release, R reset, and local Left/Right stepping of the slider chosen with 1-7; the headless run replays a fixed key and mouse script through the interactive handler and reports every value and the cells each step changed; deterministic headless JSON snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "30_select",
        tier: SurfaceTier::Snapshot,
        reason: "three-field dropdown select with bounded highlight movement, ENTER commit and ESC cancel; deterministic headless JSON snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "31_tabs",
        tier: SurfaceTier::Snapshot,
        reason: "port of the pinned upstream tab-select demo: twelve fixed-width tabs in a scrolling 70-column selector with underline, description, scroll arrows, key legend and status; Left/Right or [/] move and Enter selects while focused, F, U, P, S and W toggle focus and the display flags; the headless run replays a fixed key script through the same key handler and is snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "32_sticky_scroll",
        tier: SurfaceTier::Snapshot,
        reason: "scrollable region with fixed header visible at multiple scroll offsets; deterministic headless JSON snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "33_split_footer",
        tier: SurfaceTier::Snapshot,
        reason: "requires the default markdown feature; port of the pinned upstream split-footer streaming demo: a split-footer CliRenderer with a 10-row footer streams the text, code and markdown samples chunk by chunk and writes the closed rows above the footer with write_to_scrollback; 1, 2, 3, r, n, a, i, [ and ] as upstream, q, Esc and Ctrl+C quit, and a resize cancels the running sample; the headless run replays a fixed key script through the same handler, drains the scrollback queue after each step, and is snapshot-locked in imported_demo_dualmode_snapshots; it enters raw mode through CliRenderer::enter_raw_mode, so the suspend, terminate and panic restore paths are armed",
    },
    // Phase 14 GPU demos (CPU path)
    ExampleSurface {
        stem: "42_fractal_shader",
        tier: SurfaceTier::Snapshot,
        reason: "Mandelbrot set computed on CPU, rendered via half-block cells; deterministic headless JSON snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "43_shader_cube",
        tier: SurfaceTier::Run,
        reason: "wireframe 3D rotating cube with perspective projection",
    },
    // Phase 14 Layout Foundation
    ExampleSurface {
        stem: "44_text_node",
        tier: SurfaceTier::Snapshot,
        reason: "rich text formatting tree via TextNode module with style inheritance; deterministic headless JSON snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "45_live_state",
        tier: SurfaceTier::Snapshot,
        reason: "ReactiveState drives the HAST status line once per key, not per mouse byte; imported_demo_dualmode_snapshots covers the headless sequence, callbacks and dirty regions",
    },
    ExampleSurface {
        stem: "47_scrollbox_mouse",
        tier: SurfaceTier::Snapshot,
        reason: "promoted ScrollView driving viewport math, offset clamping, and a proportional scrollbar thumb with mouse-wheel scrolling; deterministic headless JSON snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "48_split_mode",
        tier: SurfaceTier::Snapshot,
        reason: "promoted SplitPane driving 3-pane geometry, divider handles, minimum constraints, and resize math; enters raw mode through Renderer::enter_raw_mode, so the restore paths are armed; deterministic headless JSON snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "49_hit_test",
        tier: SurfaceTier::Snapshot,
        reason: "promoted FocusStack coordinating keyboard focus restore with HitRegion mouse dispatch; deterministic headless JSON snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "55_water_ripple",
        tier: SurfaceTier::Headless,
        reason: "portable stateless CPU shader with cursor-driven water ripples; deterministic headless behavior validates the half-block shader path",
    },
    // Phase 04 Batch A upstream demo ports (upstream sync plan)
    ExampleSurface {
        stem: "56_input_select_layout",
        tier: SurfaceTier::Snapshot,
        reason: "port of the pinned upstream input-select-layout demo: color and size select lists with descriptions, scroll indicator and wrapping, a label repeating the input and both selections, and a 100-character text input with horizontal scroll and cursor; Tab and Shift+Tab move focus and the layout follows resizes; the headless run replays a fixed key and resize script through the same key handler and is snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "57_mouse_interaction",
        tier: SurfaceTier::Snapshot,
        reason: "port of upstream mouse-interaction-demo.ts: a startup-size canvas with fading turquoise move and orange drag trails, pink toggled cells, and the 100 ms cursor under four draggable boxes with over, out, drop, bounce, and fading scroll text and titles drawn by upstream's box rule, dispatched through upstream's hit grid and first-drag capture; the headless run replays a fixed SGR mouse script through the interactive input path and reports each step's state and changed cells; deterministic headless JSON snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "58_text_selection",
        tier: SurfaceTier::Snapshot,
        reason: "mouse-drag selection across styled blocks porting upstream text-selection-demo with a scripted selection; snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "59_text_diff",
        tier: SurfaceTier::Snapshot,
        reason: "port of upstream diff-demo: seven unified patches in unified and split views with the upstream gutter, five themes, word wrap with the split panes kept level at even and odd widths, the malformed-patch view and the keybindings panel, replayed by a fixed headless key script (distinct from the renderer buffer-diff in 21_diff); snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "60_full_unicode",
        tier: SurfaceTier::Snapshot,
        reason: "complex-grapheme background under layered boxes porting upstream full-unicode-demo; snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "61_links",
        tier: SurfaceTier::Snapshot,
        reason: "OSC 8 hyperlink cards porting upstream link-demo: eight links over derived styles, a drag-mode toggle, and mouse drag; snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "62_markdown_code_blocks",
        tier: SurfaceTier::Snapshot,
        reason: "requires the default markdown feature; custom fenced-code rendering inside markdown porting upstream markdown-code-block-renderer-demo with terminal-size resize polling; snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "63_wide_grapheme_overlay",
        tier: SurfaceTier::Snapshot,
        reason: "transparent overlays cutting CJK/emoji wide graphemes porting upstream wide-grapheme-overlay-demo; snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "64_clipboard_paste",
        tier: SurfaceTier::Snapshot,
        reason: "OSC 52 copy and bracketed-paste diagnostics porting upstream clipboard-paste-demo; snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "65_terminal_title",
        tier: SurfaceTier::Snapshot,
        reason: "port of upstream terminal-title.ts: OSC 0 titles at 0, 2 and 4 seconds with the matching Current terminal title text, an empty title on exit, and local Space/Right and Left selection over the three upstream titles and two more samples, one with ESC and BEL removed before sending; the headless run replays a fixed timer, key and resize script through the library's own title writer and is snapshot-locked in imported_demo_dualmode_snapshots",
    },
    // Phase 04 Batch B upstream capability ports (upstream sync plan)
    ExampleSurface {
        stem: "66_code_view",
        tier: SurfaceTier::Snapshot,
        reason: "CodeView surface with line-number gutter, diff marks, diagnostics, and terminal-size resize polling porting upstream code-demo; snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "67_plugin_slots",
        tier: SurfaceTier::Snapshot,
        reason: "framework-free plugin slots with deterministic ordering and cached contributions porting upstream core-plugin-slots-demo; snapshot-locked in imported_demo_dualmode_snapshots",
    },
    // Phase 04 Batch C operator-approved equivalent ports (upstream sync plan)
    ExampleSurface {
        stem: "68_phong_scene",
        tier: SurfaceTier::Snapshot,
        reason: "CPU Phong-lit scene in half blocks as the approved equivalent of upstream lights-phong-demo; snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "69_golden_star",
        tier: SurfaceTier::Snapshot,
        reason: "rotating 3D star with deterministic particles as the approved equivalent of upstream golden-star-demo; snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "70_draggable_cube",
        tier: SurfaceTier::Snapshot,
        reason: "mouse-draggable CPU-shaded cube as the approved equivalent of upstream draggable-three-demo; snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "71_sprite_animation",
        tier: SurfaceTier::Snapshot,
        reason: "procedural sprite atlas sequences as the approved equivalent of upstream sprite-animation-demo; snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "72_static_sprite",
        tier: SurfaceTier::Snapshot,
        reason: "static procedural sprites with scaling and transparency as the approved equivalent of upstream static-sprite-demo; snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "73_texture_loading",
        tier: SurfaceTier::Snapshot,
        reason: "procedural textures with nearest and bilinear sampling as the approved equivalent of upstream texture-loading-demo; snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "74_physics_2d",
        tier: SurfaceTier::Snapshot,
        reason: "hand-rolled deterministic 2D physics covering both upstream physx demos; snapshot-locked in imported_demo_dualmode_snapshots",
    },
    // Phase 05 bounded audio port (upstream sync plan)
    ExampleSurface {
        stem: "75_native_audio",
        tier: SurfaceTier::Snapshot,
        reason: "WAV mixer with sound groups and level meters over the pure audio core, the bounded port of upstream native-audio-demo; snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "76_audio_capture",
        tier: SurfaceTier::Snapshot,
        reason: "capture level meter and buffer telemetry with a synthetic headless source, the bounded port of upstream audio-capture-demo; snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "78_grayscale_buffer",
        tier: SurfaceTier::Snapshot,
        reason: "GrayscaleBuffer redraws 1x ASCII, 1x Unicode and 2x supersampled panels after terminal resize; imported_demo_dualmode_snapshots covers the shared field and odd-sized source edge",
    },
    ExampleSurface {
        stem: "79_text_wrap",
        tier: SurfaceTier::Snapshot,
        reason: "TextBufferView wrapping under WrapMode::None, Char, and Word at two widths with a CJK paragraph, the dedicated port of upstream text-wrap; snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "80_semantic_snapshot",
        tier: SurfaceTier::FeatureGated,
        reason: "answers terminal-control semantic snapshot requests over its Unix socket. Behind the non-default termctrl feature, so the default sweep cannot build it; its proof is tests/termctrl_semantic.rs, which drives the real protocol over a real socket, plus protocol compatibility checks against the `termctrl 0.6.0` wire format",
    },
    ExampleSurface {
        stem: "81_scroll_box",
        tier: SurfaceTier::Run,
        reason: "the retained ScrollBoxRenderable: one content area at three offsets with a tracking scrollbar, a horizontal offset splitting a double-width grapheme at the edge, and sticky scroll following appended content. Deterministic and non-interactive — it renders headlessly and prints the frames, so it needs no terminal and exits on its own. Its rendering rules are locked by the unit tests in src/retained/scroll_box.rs rather than by a snapshot",
    },
    ExampleSurface {
        stem: "82_input_textarea",
        tier: SurfaceTier::Run,
        reason: "the retained InputRenderable and TextareaRenderable: a placeholder giving way to a typed value, the caret appearing only under focus, a selection, a value scrolling horizontally under the caret, a text area wrapping under Word and Char with its viewport following the caret, and the editor_kind test that tells the two apart without downcasting. Deterministic and non-interactive — it renders headlessly and prints the frames with a ruler marking the caret column, so it needs no terminal and exits on its own. Its rendering rules are locked by the unit tests in src/retained/input.rs rather than by a snapshot",
    },
    ExampleSurface {
        stem: "83_surface",
        tier: SurfaceTier::Snapshot,
        reason: "the retained SurfaceRenderable: a hand-built PNG (no image crate) shown inside a bordered BoxRenderable through Kitty graphics, a virtual placement on kitty and under tmux and a direct placement elsewhere (GenTerm), with a TextRenderable line stating the capability verdict. Dual-mode with --headless-dump-json; deterministic headless JSON snapshot-locked in imported_demo_dualmode_snapshots; --headless alone also checks the placement bytes under GenTerm, kitty and tmux profiles and exits non-zero on a failed check",
    },
    ExampleSurface {
        stem: "84_markdown_diagram",
        tier: SurfaceTier::Run,
        reason: "requires the default markdown feature; the markdown render_node hook: a mermaid fence replaced by a caller renderable, a styled unwrapped TextRenderable wider than the view that a left-button drag and a sideways wheel scroll through CliRenderer::dispatch_mouse, and a streamed fence that keeps its block ID while its old diagram is destroyed before the hook builds the next. Stage 4 turns on layout.math: a create_markdown_math_renderer hook replaces the first $$ block with a framed TextRenderable, keeps the second as text, and leaves inline math as text. Deterministic and non-interactive — it renders headlessly, drives the mouse through the retained dispatcher and prints the frames, so it needs no terminal and exits on its own",
    },
    ExampleSurface {
        stem: "85_underline_styles",
        tier: SurfaceTier::Headless,
        reason: "ExtendedStyle double, curly, dotted and dashed underlines, an underline colour and an overline, applied with OptimizedBuffer::set_extended_style. Interactive by default, stating the styled_underlines verdict, with --styled-underlines on|off to force either output form; --headless writes each sample through an AnsiWriter with the capability on and off and prints the SGR bytes, checking that the plain form carries no colon sub-parameter and no SGR 58",
    },
    ExampleSurface {
        stem: "86_embedded_terminal",
        tier: SurfaceTier::FeatureGated,
        reason: "behind the non-default terminal-embed feature: the retained TerminalRenderable connected to a real portable-pty shell. Interactive by default with Ctrl+Q exit and keypad reporting on, so a child's application keypad mode works when the host terminal sends Kitty keypad codes; --headless runs a fixed coloured line through a PTY, renders one retained frame, prints its screen and cells",
    },
    ExampleSurface {
        stem: "87_image",
        tier: SurfaceTier::FeatureGated,
        reason: "behind the non-default image feature: ImageRenderable decodes PNG, JPEG, WebP, GIF first frames, and raw RGBA, then selects Kitty, Sixel, or quadrant blocks. Interactive by default; --headless builds every format in code, decodes it, renders blocks and prints the readback",
    },
    ExampleSurface {
        stem: "92_video",
        tier: SurfaceTier::FeatureGated,
        reason: "behind the non-default video feature: a caller supplies local FFmpeg and FFprobe paths plus a local MOV/MP4 H.264 file. Interactive mode displays its opening frame; --headless reports playback unavailable without all inputs or renders the decoded RGBA frame through the retained image path",
    },
    ExampleSurface {
        stem: "93_video_puzzle",
        tier: SurfaceTier::FeatureGated,
        reason: "behind the non-default video feature: a 3 by 3 board opens one configured local MOV/MP4 H.264 decoder per source-pixel crop. Interactive mode waits for quit; --headless reports unavailable configuration or prints the rendered board result",
    },
    ExampleSurface {
        stem: "88_selection",
        tier: SurfaceTier::Headless,
        reason: "renderer-level mouse selection in the retained tree: CliRenderer::dispatch_mouse starts a selection on a selectable TextRenderable or TextareaRenderable, extends it on drag across both text blocks, grows it to a word on a double click and a line on a triple click, extends it on a ctrl click, and clears it on a click outside. Interactive by default with q exit; --headless scripts each gesture through the dispatcher, prints the selection after each gesture",
    },
    ExampleSurface {
        stem: "89_inline_output",
        tier: SurfaceTier::Headless,
        reason: "the split-footer screen mode and the retained scrollback API end to end: a 60-column bordered table printed with write_commit before the renderer starts, then CliRenderer::with_terminal_split_footer keeps a 3-row progress footer at the bottom of the primary screen while lines queued through capture_stdout_to_scrollback are written above it by render_frame. Interactive by default with q or Ctrl+C exit; --headless renders the same progress steps headlessly, drains the queue with take_scrollback_commits, prints the table and each committed line as plain text",
    },
    ExampleSurface {
        stem: "90_program_status",
        tier: SurfaceTier::Headless,
        reason: "program status reporting through Renderer::set_status: a pretend deploy reports working with progress, blocked on a permission question, then done or error. A terminal that answers the OSC 7501 query gets OSC 7501 reports; one that does not gets OSC 9;4 progress where it reads it and a notification on blocked and error. Interactive by default with y, n, r and q; --headless runs the script against a GenTerm and a Ghostty capability profile, prints the bytes written and each check result",
    },
    ExampleSurface {
        stem: "91_report_card",
        tier: SurfaceTier::Headless,
        reason: "report cards for command-line tools (cellblit::report): a pretend analyzer draws a two-row stage strip in place and sets the tab progress, then prints the result card and its summary; piped, it prints the plain-text forms; --headless draws the strip and card at several widths and in ASCII, writes the SVG and prints each check result",
    },
    ExampleSurface {
        stem: "97_slideshow_animation",
        tier: SurfaceTier::Headless,
        reason: "Genesis-only 6-slide interactive slideshow and animation studio demonstrating closed-form Spring curves, half-block RGBA plasma, region-scoped CellEffect chains, MotionPreference::Reduced, SurfaceStack compositing, and in-tree Kitty/Sixel encoding metrics; --headless renders all 6 slides deterministically and prints JSON with --headless-dump-json",
    },
    ExampleSurface {
        stem: "98_graphics_and_effects",
        tier: SurfaceTier::Headless,
        reason: "Genesis-only procedural half-block chromatic sphere and orbital wave graphical gallery with split-screen CellEffect presets (Original, Synthwave, Sepia, Invert, Distortion), MotionPreference::Reduced, and in-tree Kitty/Sixel wire-byte telemetry; --headless renders all presets deterministically and prints JSON with --headless-dump-json",
    },
    ExampleSurface {
        stem: "terminal_restore_probe",
        tier: SurfaceTier::Pty,
        reason: "PTY fixture, not a demo: a controllable child for terminal_restore_pty's exit, Ctrl+C, suspend, panic, and probe-leak proofs, the Renderer lifecycle controls, a split-footer CliRenderer that enters raw mode itself, an explicit Terminal::suspend and resume, and the Kitty keyboard push and pop of a CliRenderer built with with_terminal_config (kitty-default, kitty-events, kitty-none), the row of a Kitty direct placement in a split footer and on the full screen (surface-split, surface-full), a surface added before a split footer's held first frame (surface-split-early), and a surface moved or removed while the renderer is suspended or stopped (surface-suspend), the pixel resolution of a CliRenderer through resize, suspend and destroy (resolution), its Kitty image transport status (kitty-status), and its post-process functions on the terminal path (post-process), and cell-pixel queries through primitive, queried, retained, and threaded renderers (cell-pixel, cell-pixel-queried, cell-pixel-retained, cell-pixel-threaded); markers go to unbuffered stderr and control bytes to line-buffered stdout so flush ordering is observable from outside the process",
    },
    ExampleSurface {
        stem: "77_audio_streaming",
        tier: SurfaceTier::Snapshot,
        reason: "streaming state machine with scripted dropouts and FFT spectrum over a synthetic source, the bounded port of upstream audio-streaming-demo; snapshot-locked in imported_demo_dualmode_snapshots",
    },
    // Phase 13 Tier 3 demos
    ExampleSurface {
        stem: "34_framebuffer",
        tier: SurfaceTier::Snapshot,
        reason: "half-block pixel rendering with per-cell foreground/background colors; deterministic headless JSON snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "35_ascii_font",
        tier: SurfaceTier::Snapshot,
        reason: "port of upstream fonts.ts on original glyphs: the pinned strings, x offsets and first colors on a 74-row page drawn from one 5x7 bitmap at two sizes, scrolled three rows by Up/Down or k/j and clamped to the page, under a fixed key hint that word-wraps at the screen width as the pinned core does; the deterministic headless JSON of the page and a 13-step scroll and resize script is snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "36_nested_zindex",
        tier: SurfaceTier::Snapshot,
        reason: "port of upstream nested-zindex-demo: three parent groups whose z-index orders whole groups while child z-index orders items inside each group, cycled through four timed phases, with +/= and -/_ setting the phase interval between 500 and 5000 ms; the deterministic headless JSON of one full phase cycle is snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "37_relative_positioning",
        tier: SurfaceTier::Snapshot,
        reason: "percentage-based element positioning with responsive viewport adaptation; deterministic headless JSON snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "38_vnode_composition",
        tier: SurfaceTier::Snapshot,
        reason: "virtual DOM tree with self-typed recursive children rendered as nested terminal boxes; deterministic headless JSON snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "39_sprite_particle",
        tier: SurfaceTier::Snapshot,
        reason: "port of upstream sprite-particle-generator-demo: five particle generators with the pinned spawn, lifetime, gravity, fade and expiry rules and the g, a, s, x and 1-5 keys, drawn one glyph per particle through the pinned camera; the deterministic headless JSON of the opening scene and a fixed key, frame and resize script is snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "40_hast_syntax",
        tier: SurfaceTier::Snapshot,
        reason: "self-typed HAST-like syntax tree to styled text mapping with recursive walk; deterministic headless JSON snapshot-locked in imported_demo_dualmode_snapshots",
    },
    ExampleSurface {
        stem: "41_focus_restore",
        tier: SurfaceTier::Snapshot,
        reason: "focus stack with overlay open/close and double-border highlight; deterministic headless JSON snapshot-locked in imported_demo_dualmode_snapshots",
    },
];

const BINARY_SURFACES: &[ExampleSurface] = &[
    ExampleSurface {
        stem: "demo_showcase",
        tier: SurfaceTier::Headless,
        reason: "flagship default path requires compile and headless behavior; default-off --review-v1 uses separate headless and real-PTY acceptance targets demo_showcase_review_snapshots and review_v1_pty (root found from any worktree directory; separate pane viewports; reload restores view state; a lone Escape is released after 30 ms)",
    },
    ExampleSurface {
        stem: "demo_showcase_snapshots",
        tier: SurfaceTier::Snapshot,
        reason: "snapshot suite locks layout and capability-sensitive headless parity",
    },
    ExampleSurface {
        stem: "demo_showcase_review_snapshots",
        tier: SurfaceTier::Snapshot,
        reason: "headless acceptance for the default-off demo_showcase --review-v1 path: review_v1_headless_contract reads the genesis.review.headless.v1 JSON from temporary Git repositories and locks four reviewed snapshots (unified 80x24, compact 40x12, status-only 39x12, clean repository)",
    },
    ExampleSurface {
        stem: "review_v1_pty",
        tier: SurfaceTier::Pty,
        reason: "real-PTY acceptance for demo_showcase --review-v1 behind the pty-tests feature: review_v1_pty_contract drives F6, every review key route, reload, resize to each presentation, and exit; also the review-v1-pty stage of the PTY validation suite",
    },
    ExampleSurface {
        stem: "demo_wow",
        tier: SurfaceTier::Headless,
        reason: "original optional wow showcase must compile and pass deterministic headless behavior",
    },
];

#[path = "examples_compile/checks.rs"]
mod checks;
