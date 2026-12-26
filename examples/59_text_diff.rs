//! Demo 59: Text Diff Viewer — port of the upstream `diff-demo.ts`
//!
//! Draws the seven unified patches of the pinned upstream demo, read with
//! `retained::parse_patch`, as one column or as old and new side by side,
//! with the upstream gutter, row colors and themes; this crate's tokenizers
//! color the text. Keys, as upstream: V split view, L line numbers, W word
//! wrap, T theme, C patch, M malformed patch, `?` keybindings panel. q, Esc
//! and Ctrl+C quit. Not ported: O (conceal), since this crate's tokenizers
//! report no concealed ranges, the shared debug keys and mouse-wheel scrolling.
//! Headless (`--headless`) replays a fixed key and resize script.
//!
//! Run with: cargo run --example `59_text_diff`

use cellblit as opentui;
use opentui::buffer::{BoxOptions, BoxStyle, TitleAlign};
use opentui::highlight::{LineState, Tokenizer};
use opentui::input::{Event, InputBuffer, InputParser, KeyCode};
use opentui::retained::{DiffParseError, DiffRow, parse_patch, split_rows, unified_rows};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::text::DiffMark::{Added, Removed};
use opentui::unicode::split_graphemes_with_widths;
use opentui::{OptimizedBuffer, Renderer, Rgba, Style, TextAttributes, TextBuffer};
use opentui::{TextBufferView, TokenKind, TokenizerRegistry, WrapMode};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "59_text_diff - unified and split text diff viewer

USAGE: 59_text_diff [OPTIONS]
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 1)

KEYS: v view, l line numbers, w wrap, t theme, c patch, m malformed patch,
      ? keybindings, q / Esc / Ctrl+C quit
";

#[derive(Clone, Debug, Default)]
struct Config {
    headless: bool,
    headless_size: Option<(u16, u16)>,
    headless_dump_json: bool,
    max_frames: Option<u64>,
}

/// The upstream keybindings panel, verbatim (it counts six examples).
const KEYBINDINGS: &str = "View Controls:
  V : Toggle view mode (Unified/Split)
  L : Toggle line numbers
  W : Toggle wrap mode (None/Word)
  O : Toggle conceal (hide/show markup)

Theme & Content:
  T : Cycle through themes (5 themes)
  C : Cycle through diff examples (6 examples)
  M : Toggle malformed diff example

Other:
  ? : Toggle this help screen
  ESC : Return to main menu";

// The upstream patches, verbatim but for trailing spaces (a blank hunk line is context).
const TYPESCRIPT: &str = r#"--- a/calculator.ts
+++ b/calculator.ts
@@ -1,13 +1,20 @@
 class Calculator {
   add(a: number, b: number): number {
     return a + b;
   }

-  subtract(a: number, b: number): number {
-    return a - b;
+  subtract(a: number, b: number, c: number = 0): number {
+    return a - b - c;
   }

   multiply(a: number, b: number): number {
     return a * b;
   }
+
+  divide(a: number, b: number): number {
+    if (b === 0) {
+      throw new Error("Division by zero");
+    }
+    return a / b;
+  }
 }"#;
const TEXT_DEMO: &str = r#"Index: packages/examples/src/index.ts
===================================================================
--- packages/examples/src/index.ts	before
+++ packages/examples/src/index.ts	after
@@ -56,6 +56,7 @@
 import * as terminalDemo from "./terminal.js"
 import * as diffDemo from "./diff-demo.js"
 import * as keypressDebugDemo from "./keypress-debug-demo.js"
+import * as textTruncationDemo from "./text-truncation-demo.js"
 import { setupCommonDemoKeys } from "./lib/standalone-keys.js"

 interface Example {
@@ -85,6 +86,12 @@
     destroy: textSelectionExample.destroy,
   },
   {
+    name: "Text Truncation Demo",
+    description: "Middle truncation with ellipsis - toggle with 'T' key and resize to test responsive behavior",
+    run: textTruncationDemo.run,
+    destroy: textTruncationDemo.destroy,
+  },
+  {
     name: "ASCII Font Selection Demo",
     description: "Text selection with ASCII fonts - precise character-level selection across different font types",
     run: asciiFontSelectionExample.run,"#;
const MARKDOWN: &str = r"--- a/README.md
+++ b/README.md
@@ -1,12 +1,21 @@
 # Project Name

-A simple project description.
+A comprehensive project description with detailed features.

 ## Features

-- Feature 1
-- Feature 2
+- **Feature 1**: Enhanced with new capabilities
+- **Feature 2**: Now supports multiple formats
+- **Feature 3**: Added real-time synchronization

 ## Installation

-`npm install`
+```bash
+npm install
+# or
+yarn install
+```
+
+## Usage
+
+See the [documentation](./docs) for detailed usage instructions.";
const TRUNCATE: &str = r#"Index: packages/core/src/renderables/TextBufferRenderable.ts
===================================================================
--- packages/core/src/renderables/TextBufferRenderable.ts	before
+++ packages/core/src/renderables/TextBufferRenderable.ts	after
@@ -19,6 +19,7 @@
   wrapMode?: "none" | "char" | "word"
   tabIndicator?: string | number
   tabIndicatorColor?: string | RGBA
+  truncate?: boolean
 }

 export abstract class TextBufferRenderable extends Renderable implements LineInfoProvider {
@@ -35,6 +36,7 @@
   protected _tabIndicatorColor?: RGBA
   protected _scrollX: number = 0
   protected _scrollY: number = 0
+  protected _truncate: boolean = false

   protected textBuffer: TextBuffer
   protected textBufferView: TextBufferView"#;
const CONCEAL: &str = r"--- a/test.md
+++ b/test.md
@@ -1,2 +1,2 @@
-Some text **boldtext**
-Short
+Some text **boldtext**
+More text **formats**";
const JSON: &str = r#"--- a/config.json
+++ b/config.json
@@ -1,9 +1,15 @@
 {
-  "name": "my-app",
-  "version": "1.0.0",
+  "name": "my-awesome-app",
+  "version": "2.0.0",
   "config": {
-    "port": 3000,
-    "host": "localhost"
+    "port": 8080,
+    "host": "0.0.0.0",
+    "ssl": true,
+    "timeout": 30000
   },
-  "debug": false
+  "debug": true,
+  "features": {
+    "analytics": true,
+    "logging": "verbose"
+  }
 }"#;
const CJK: &str = r#"Index: packages/core/src/renderables/Text.test.ts
===================================================================
--- packages/core/src/renderables/Text.test.ts	before
+++ packages/core/src/renderables/Text.test.ts	after
@@ -1428,6 +1428,37 @@
       const frame = captureFrame()
       expect(frame).toMatchSnapshot()
     })
+
+    it("should render word wrapped text with CJK and English correctly", async () => {
+      resize(60, 10)
+
+      const { text } = await createTextRenderable(currentRenderer, {
+        content: "🌟 Unicode test: こんにちは世界 Hello World 你好世界",
+        wrapMode: "word",
+        width: 35,
+        left: 0,
+        top: 0,
+      })
+
+      await renderOnce()
+
+      const frame = captureFrame()
+      const lines = frame.split("\n").filter((l) => l.trim().length > 0)
+
+      console.log("Frame:\n" + frame)
+      console.log("Line 0:", JSON.stringify(lines[0]))
+      console.log("Line 1:", JSON.stringify(lines[1]))
+
+      // Verify no character duplication - each character should appear only once
+      const line0 = lines[0] || ""
+      const line1 = lines[1] || ""
+
+      const line0_ends_with_kai = line0.trimEnd().endsWith("界")
+      const line1_starts_with_kai = line1.trimStart().startsWith("界")
+
+      // "界" should not appear on both lines (would indicate duplication bug)
+      expect(line0_ends_with_kai && line1_starts_with_kai).toBe(false)
+    })
   })

   describe("Text Node Dimension Updates", () => {"#;
const MALFORMED: &str = r"--- a/calculator.ts
+++ b/calculator.ts
@@ -a,b +c,d @@
 class Calculator {
   add(a: number, b: number): number {
     return a + b;
   }

-  subtract(a: number, b: number): number {
-    return a - b;
+  subtract(a: number, b: number, c: number = 0): number {
+    return a - b - c;
   }
 }";

/// Name, tokenizer extension, and patch text of each upstream example.
const CONTENTS: [(&str, &str, &str); 7] = [
    ("TypeScript", "ts", TYPESCRIPT),
    ("Real Session: Text Demo", "ts", TEXT_DEMO),
    ("Markdown", "md", MARKDOWN),
    ("Real Session: Truncate Feature", "ts", TRUNCATE),
    ("Markdown (Conceal Test)", "md", CONCEAL),
    ("JSON", "", JSON), // no JSON grammar ships upstream: drawn unhighlighted
    ("Real Session: CJK Wrap Test", "ts", CJK),
];

/// The theme colors, in upstream field order; the syntax colors follow.
#[derive(Clone, Copy)]
enum Ui {
    Background,
    Border,
    Added,
    Removed,
    AddedSign,
    RemovedSign,
    LineNumber,
    Gutter,
    AddedGutter,
    RemovedGutter,
}

/// One upstream theme: its name, the ten [`Ui`] colors, then the keyword,
/// string, comment, number, constant, function, type, operator, property,
/// punctuation and default colors of its syntax style.
struct DiffTheme(&'static str, [u32; 21]);

const THEMES: [DiffTheme; 5] = [
    DiffTheme("GitHub Dark", GITHUB_DARK),
    DiffTheme("Monokai", MONOKAI),
    DiffTheme("Dracula", DRACULA),
    DiffTheme("Solarized Dark", SOLARIZED_DARK),
    DiffTheme("One Dark", ONE_DARK),
];
const GITHUB_DARK: [u32; 21] = [
    0x0D1117, 0x4ECDC4, 0x1A4D1A, 0x4D1A1A, 0x22C55E, 0xEF4444, 0x6B7280, 0x161B22, 0x0D3A0D,
    0x3A0D0D, 0xFF7B72, 0xA5D6FF, 0x8B949E, 0x79C0FF, 0x79C0FF, 0xD2A8FF, 0xFFA657, 0xFF7B72,
    0x79C0FF, 0xF0F6FC, 0xE6EDF3,
];
const MONOKAI: [u32; 21] = [
    0x272822, 0xFD971F, 0x2D4A2B, 0x4A2B2B, 0xA6E22E, 0xF92672, 0x75715E, 0x1E1F1C, 0x1E3A1E,
    0x3A1E1E, 0xF92672, 0xE6DB74, 0x75715E, 0xAE81FF, 0xAE81FF, 0xA6E22E, 0x66D9EF, 0xF92672,
    0x66D9EF, 0xF8F8F2, 0xF8F8F2,
];
const DRACULA: [u32; 21] = [
    0x282A36, 0xBD93F9, 0x2D4737, 0x4D2D37, 0x50FA7B, 0xFF5555, 0x6272A4, 0x21222C, 0x1F3626,
    0x3A2328, 0xFF79C6, 0xF1FA8C, 0x6272A4, 0xBD93F9, 0xBD93F9, 0x50FA7B, 0x8BE9FD, 0xFF79C6,
    0x8BE9FD, 0xF8F8F2, 0xF8F8F2,
];
const SOLARIZED_DARK: [u32; 21] = [
    0x002B36, 0x2AA198, 0x1A4032, 0x4D2A30, 0x859900, 0xDC322F, 0x586E75, 0x073642, 0x0D3326,
    0x3A2026, 0x859900, 0x2AA198, 0x586E75, 0xD33682, 0xB58900, 0x268BD2, 0xCB4B16, 0x859900,
    0x268BD2, 0x839496, 0x839496,
];
const ONE_DARK: [u32; 21] = [
    0x282C34, 0x61AFEF, 0x2D4A2D, 0x4D2D2D, 0x98C379, 0xE06C75, 0x636D83, 0x21252B, 0x1E3A1E,
    0x3A1E1E, 0xC678DD, 0x98C379, 0x5C6370, 0xD19A66, 0xD19A66, 0x61AFEF, 0xE5C07B, 0x56B6C2,
    0xE06C75, 0xABB2BF, 0xABB2BF,
];

const KEYWORD: usize = 0;
const COMMENT: usize = 2;
const DEFAULT_TEXT: usize = 10;
/// Past the syntax colors: text without a grammar, drawn in upstream's white.
const PLAIN: usize = 11;

impl DiffTheme {
    const fn color(&self, slot: Ui) -> Rgba {
        Rgba::from_rgb_hex(self.1[slot as usize])
    }

    /// A syntax slot's style, with no background: keywords bold, comments italic.
    fn token_style(&self, slot: usize) -> Style {
        let hex = self.1.get(10 + slot).copied().unwrap_or(0xFFFFFF);
        let fg = Style::fg(Rgba::from_rgb_hex(hex));
        match slot {
            KEYWORD => fg.with_bold(),
            COMMENT => fg.with_italic(),
            _ => fg,
        }
    }
}

/// The syntax slot of a token kind; no upstream style names Markdown markup.
const fn syntax_slot(kind: TokenKind) -> usize {
    match kind {
        TokenKind::Keyword | TokenKind::KeywordControl | TokenKind::KeywordModifier => KEYWORD,
        TokenKind::KeywordType => KEYWORD,
        TokenKind::String | TokenKind::StringEscape => 1,
        TokenKind::Comment | TokenKind::CommentBlock | TokenKind::CommentDoc => COMMENT,
        TokenKind::Number | TokenKind::Boolean => 3,
        TokenKind::Constant => 4,
        TokenKind::Function | TokenKind::Macro => 5,
        TokenKind::Type => 6,
        TokenKind::Operator => 7,
        TokenKind::Attribute | TokenKind::Lifetime | TokenKind::Label => 8,
        TokenKind::Punctuation | TokenKind::Delimiter => 9,
        _ => DEFAULT_TEXT,
    }
}

/// The upstream demo's module variables; the patch texts never change.
#[derive(Clone, Copy, Debug, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "one field per upstream demo toggle: view, line numbers, wrap, malformed patch, help"
)]
struct Viewer {
    split: bool,
    hide_line_numbers: bool,
    wrap: bool,
    theme: usize,
    content: usize,
    malformed: bool,
    help: bool,
}

impl Viewer {
    /// Apply a key as upstream does: `?` by its text, letters in either case
    /// without Ctrl or Alt, and only `?` while the keybindings panel is open.
    const fn press(&mut self, ch: char, plain: bool) -> bool {
        if ch == '?' {
            self.help = !self.help;
            return true;
        }
        if self.help || !plain {
            return false;
        }
        match ch.to_ascii_lowercase() {
            'v' => self.split = !self.split,
            'l' => self.hide_line_numbers = !self.hide_line_numbers,
            'w' => self.wrap = !self.wrap,
            't' => self.theme = (self.theme + 1) % THEMES.len(),
            'c' => self.content = (self.content + 1) % CONTENTS.len(),
            'm' => self.malformed = !self.malformed,
            _ => return false,
        }
        true
    }
}

/// A screen rectangle: x, y, width, height.
type Area = (u32, u32, u32, u32);

/// A screen row of a side: its diff row (`None` if blank), byte range, first.
type Screen = (Option<usize>, (usize, usize), bool);

/// Draw `text` from (x, y), clipped to `w` columns by display width; `style`
/// gives the style of the grapheme that starts at each byte offset.
fn draw_glyphs(
    buffer: &mut OptimizedBuffer,
    (x, y, w): (u32, u32, u32),
    text: &str,
    style: impl Fn(usize) -> Style,
) {
    let (mut col, mut byte) = (0u32, 0usize);
    for (grapheme, width) in split_graphemes_with_widths(text) {
        let width = width as u32;
        if col + width > w {
            break;
        }
        buffer.draw_text(x + col, y, grapheme, style(byte));
        col += width;
        byte += grapheme.len();
    }
}

/// Byte ranges of the screen rows of a line, word-wrapped by the text buffer.
fn wrap_ranges(text: &str, w: u32, wrap: bool) -> Vec<(usize, usize)> {
    if wrap && w > 0 && !text.is_empty() {
        let buffer = TextBuffer::with_text(text);
        let view = TextBufferView::new(&buffer).wrap_mode(WrapMode::Word);
        let info = view.viewport(0, 0, w, 1).line_info();
        if !info.starts.is_empty() {
            return info.starts.into_iter().zip(info.ends).collect();
        }
    }
    vec![(0, text.len())]
}

/// Draw `text` in one color into `area`; returns the rows used.
fn draw_plain(buffer: &mut OptimizedBuffer, area: Area, text: &str, fg: u32, wrap: bool) -> u32 {
    let ((x, y, w, h), style) = (area, Style::fg(Rgba::from_rgb_hex(fg)));
    let ranges = wrap_ranges(text, w, wrap);
    let rows = (ranges.len() as u32).min(h);
    for (dy, (start, end)) in (0..rows).zip(ranges) {
        draw_glyphs(
            buffer,
            (x, y + dy, w),
            text.get(start..end).unwrap_or(""),
            |_| style,
        );
    }
    rows
}

/// A double-bordered box on the theme background with a centered title.
fn draw_panel(buffer: &mut OptimizedBuffer, (x, y, w, h): Area, theme: &DiffTheme, title: &str) {
    let border = Style::fg(theme.color(Ui::Border)).with_bg(theme.color(Ui::Background));
    let mut options = BoxOptions::new(BoxStyle::double(border));
    options.fill = Some(theme.color(Ui::Background));
    options.title = Some(title.to_string());
    options.title_align = TitleAlign::Center;
    buffer.draw_box_with_options(x, y, w, h, options);
}

/// The gutter (width, sign width): digits of max(highest line number, row count),
/// one column each side, at least 3, then any sign. Upstream counts wrapped rows.
fn gutter_width(rows: &[DiffRow], viewer: &Viewer) -> (u32, u32) {
    if viewer.hide_line_numbers {
        return (0, 0);
    }
    let numbers = rows.iter().filter_map(|row| row.line_number);
    let digits = numbers.max().unwrap_or(0).max(rows.len()).to_string().len() as u32;
    let sign = 2 * u32::from(rows.iter().any(|row| row.mark.is_some()));
    ((digits + 2).max(3) + sign, sign)
}

/// The syntax slot of every byte; the state carries from row to row, as
/// upstream highlights a side as one text.
fn highlight(rows: &[DiffRow], tokenizer: Option<&dyn Tokenizer>) -> Vec<Vec<usize>> {
    let (mut state, mut slots) = (LineState::Normal, Vec::with_capacity(rows.len()));
    let base = tokenizer.map_or(PLAIN, |_| DEFAULT_TEXT);
    for row in rows {
        let mut row_slots = vec![base; row.content.len()];
        if let Some(tokenizer) = tokenizer {
            let (tokens, next) = tokenizer.tokenize_line(&row.content, state);
            state = next;
            for token in tokens {
                let end = token.end.min(row_slots.len());
                if let Some(span) = row_slots.get_mut(token.start.min(end)..end) {
                    span.fill(syntax_slot(token.kind));
                }
            }
        }
        slots.push(row_slots);
    }
    slots
}

/// The screen rows of a side; each side's text is `span` less its own gutter
/// wide. Blank rows follow a row that wraps to fewer rows than the facing row.
fn screen_rows(rows: &[DiffRow], facing: &[DiffRow], span: u32, viewer: &Viewer) -> Vec<Screen> {
    let text_w = |rows: &[DiffRow]| span.saturating_sub(gutter_width(rows, viewer).0);
    let (mine_w, facing_w) = (text_w(rows), text_w(facing));
    let mut out = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let ranges = wrap_ranges(&row.content, mine_w, viewer.wrap);
        let level = facing.get(index).map_or(0, |other| {
            wrap_ranges(&other.content, facing_w, viewer.wrap).len()
        });
        for (k, &range) in ranges.iter().enumerate() {
            out.push((Some(index), range, k == 0));
        }
        out.extend((ranges.len()..level).map(|_| (None, (0, 0), false)));
    }
    out
}

/// Draw the rows of one side, kept level with the facing side's rows: per
/// screen row the gutter color, number and sign, then the highlighted text.
/// Row colors fill the area; the text is `span` less the gutter wide.
fn draw_side(
    buffer: &mut OptimizedBuffer,
    area: Area,
    span: u32,
    sides: [&[DiffRow]; 2],
    viewer: &Viewer,
) {
    let ((x, y, w, h), [rows, facing]) = (area, sides);
    let theme = &THEMES[viewer.theme];
    let (gutter, sign) = gutter_width(rows, viewer);
    let text_w = span.saturating_sub(gutter);
    let registry = TokenizerRegistry::with_builtins();
    let slots = highlight(rows, registry.for_extension(CONTENTS[viewer.content].1));
    let screen = screen_rows(rows, facing, span, viewer);
    for (row_y, &(index, (start, end), first)) in (y..y + h).zip(&screen) {
        let row = index.and_then(|index| rows.get(index));
        let (gutter_bg, text_bg, mark, mark_fg) = match row.and_then(|row| row.mark) {
            Some(Added) => (Ui::AddedGutter, Some(Ui::Added), " +", Ui::AddedSign),
            Some(Removed) => (Ui::RemovedGutter, Some(Ui::Removed), " -", Ui::RemovedSign),
            _ => (Ui::Gutter, None, "", Ui::LineNumber),
        };
        let gutter_bg = theme.color(gutter_bg);
        let text_bg = text_bg.map(|bg| theme.color(bg));
        buffer.fill_rect(x, row_y, gutter.min(w), 1, gutter_bg);
        if let Some(bg) = text_bg {
            buffer.fill_rect(x + gutter, row_y, w.saturating_sub(gutter), 1, bg);
        }
        let (Some(row), Some(index)) = (row, index) else {
            continue;
        };
        if gutter > 0 && first {
            let sign_x = x + gutter - sign - 1;
            let number = row.line_number.map_or_else(String::new, |n| n.to_string());
            let number_style = Style::fg(theme.color(Ui::LineNumber)).with_bg(gutter_bg);
            buffer.draw_text(sign_x - number.len() as u32, row_y, &number, number_style);
            let mark_style = Style::fg(theme.color(mark_fg)).with_bg(gutter_bg);
            buffer.draw_text(sign_x, row_y, mark, mark_style);
        }
        let text = row.content.get(start..end).unwrap_or("");
        let row_slots = slots.get(index).and_then(|slots| slots.get(start..end));
        draw_glyphs(buffer, (x + gutter, row_y, text_w), text, |byte| {
            let slot = row_slots.and_then(|slots| slots.get(byte)).copied();
            theme.token_style(slot.unwrap_or(DEFAULT_TEXT))
        });
    }
}

/// Draw the patch, or upstream's error view: red message, blank row, raw
/// text. A patch with no hunks (identical files) draws nothing, as upstream.
fn draw_diff(buffer: &mut OptimizedBuffer, area: Area, text: &str, viewer: &Viewer) {
    let (x, y, w, h) = area;
    let patch = match parse_patch(text) {
        Ok(patch) => patch,
        Err(DiffParseError::NoHunks) => return,
        Err(error) => {
            let message = format!("Error parsing diff: {error}");
            let mut row = y + draw_plain(buffer, area, &message, 0xEF4444, true) + 1;
            for line in text.lines() {
                let rest = (x, row, w, (y + h).saturating_sub(row));
                row += draw_plain(buffer, rest, line, 0xFFFFFF, viewer.wrap);
            }
            return;
        }
    };
    if !viewer.split {
        let rows = unified_rows(&patch);
        draw_side(buffer, area, w, [&rows, &[]], viewer);
        return;
    }
    // Each pane takes half the width. The layout engine rounds the shared
    // edge up, so an odd column goes to the left pane, and rounds each text
    // area's width up, so at an odd width the right pane's text area ends
    // one column past the pane, in the padding column.
    let (left, right) = split_rows(&patch);
    let span = w.div_ceil(2);
    let right_pane = (x + span, y, w / 2, h);
    draw_side(buffer, (x, y, span, h), span, [&left, &right], viewer);
    draw_side(buffer, right_pane, span, [&right, &left], viewer);
}

/// Draw the upstream layout: one cell of padding, a three-row title box, the
/// diff, and the keybindings panel, an absolute box at 10% sized 80%, whose
/// edges the layout engine rounds to the nearest cell.
fn render(buffer: &mut OptimizedBuffer, viewer: &Viewer) {
    let theme = &THEMES[viewer.theme];
    let (width, height) = buffer.size();
    buffer.clear(theme.color(Ui::Background));
    let (name, _, patch) = CONTENTS[viewer.content];
    let inner = width.saturating_sub(2);
    let title = format!("Diff Demo - {} - {name}", theme.0);
    draw_panel(buffer, (1, 1, inner, 3), theme, &title);
    let hint_area = (2, 2, inner.saturating_sub(2), 1);
    let hint = "ESC to return | Press ? for keybindings";
    draw_plain(buffer, hint_area, hint, 0x888888, true);
    let text = if viewer.malformed { MALFORMED } else { patch };
    let diff_area = (1, 4, inner, height.saturating_sub(5));
    draw_diff(buffer, diff_area, text, viewer);
    if viewer.help {
        let (left, top) = ((width + 5) / 10, (height + 5) / 10);
        let (w, h) = ((width * 9 + 5) / 10 - left, (height * 9 + 5) / 10 - top);
        draw_panel(buffer, (left, top, w, h), theme, "Keybindings");
        // One border cell and two cells of padding on every side.
        let (mut row, bottom) = (top + 3, (top + h).saturating_sub(3));
        for line in KEYBINDINGS.lines() {
            let area = (
                left + 3,
                row,
                w.saturating_sub(6),
                bottom.saturating_sub(row),
            );
            row += draw_plain(buffer, area, line, 0xE6EDF3, true);
        }
    }
}

fn main() -> io::Result<()> {
    let config = parse_args(env::args().skip(1))?;
    if config.headless {
        return run_headless(&config);
    }
    run_interactive()
}

fn run_interactive() -> io::Result<()> {
    let (term_w, term_h) = terminal_size().unwrap_or((80, 24));
    let mut renderer = Renderer::new(u32::from(term_w), u32::from(term_h))?;
    let _raw_guard = enable_raw_mode()?;
    let (mut viewer, mut size, mut redraw) = (Viewer::default(), (term_w, term_h), true);
    let (mut parser, mut input_buffer) = (InputParser::new(), InputBuffer::new());
    let mut buf = [0u8; 256];
    loop {
        // Few terminals report a resize in band, so poll the size on every
        // pass; the raw-mode read returns after 100 ms without input.
        if let Ok(current) = terminal_size()
            && current != size
        {
            size = current;
            renderer.resize(u32::from(current.0), u32::from(current.1))?;
            redraw = true;
        }
        if redraw {
            render(renderer.buffer(), &viewer);
            renderer.present()?;
            redraw = false;
        }
        let n = io::stdin().lock().read(&mut buf)?;
        // Probe replies are taken out (upstream #1034). A zero-length read (the
        // raw-mode timeout) is still fed, so a lone ESC is reported.
        let input = renderer.ingest(&buf[..n]);
        if n > 0 && input.is_empty() {
            continue;
        }
        for event in input_buffer.feed(&input, &mut parser) {
            match event {
                Event::Key(key) => {
                    let plain = !key.ctrl() && !key.alt();
                    match key.code {
                        _ if key.is_ctrl_c() || key.code == KeyCode::Esc => return Ok(()),
                        KeyCode::Char('q') if plain => return Ok(()),
                        KeyCode::Char(ch) => redraw |= viewer.press(ch, plain),
                        _ => {}
                    }
                }
                Event::Resize(resize) => {
                    size = (resize.width, resize.height);
                    renderer.resize(u32::from(size.0), u32::from(size.1))?;
                    redraw = true;
                }
                _ => {}
            }
        }
    }
}

/// The headless key script, sent through the interactive key handler: both
/// views with line numbers off and on and wrap on, all five themes, all
/// seven patches, the malformed patch, the panel ignoring V, and an odd
/// width. Digits resize: 1 40x10, 2 120x40, 3 45x24, 0 the headless size.
const SCRIPT: &str = "vllwvwtttttcccccccmvvm?v?1v2v03vw";

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size.unwrap_or((80, 24));
    let size = (u32::from(width), u32::from(height));
    let frames = config.max_frames.unwrap_or(1).max(1);
    let frame = |viewer: &Viewer, (w, h): (u32, u32)| {
        let mut buffer = OptimizedBuffer::new(w, h);
        render(&mut buffer, viewer);
        buffer
    };

    let mut buffer = OptimizedBuffer::new(size.0, size.1);
    for _ in 0..frames {
        render(&mut buffer, &Viewer::default());
    }
    let start_rows = sample_rows(&buffer, &[1, 2, 4, 9, 10, 11, 12, size.1.saturating_sub(2)]);
    // Gutter, sign and text cells of a context, a removed and an added row.
    let mut style_samples = Vec::new();
    for (x, y) in [(3, 4), (7, 4), (3, 9), (5, 9), (9, 9), (5, 11), (9, 11)] {
        let Some(cell) = buffer.get(x, y) else {
            continue;
        };
        let bold = cell.attributes.contains(TextAttributes::BOLD);
        let (fg, bg, ch) = (cell.fg, cell.bg, cell.content.as_char().unwrap_or(' '));
        style_samples.push(format!("({x},{y}) '{ch}' fg={fg} bg={bg} bold={bold}"));
    }
    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| cell.content.as_char().is_some_and(|ch| ch != ' '))
        .count();

    let (mut viewer, mut step_size, mut steps) = (Viewer::default(), size, Vec::new());
    for key in SCRIPT.chars() {
        match key {
            '0' => step_size = size,
            '1' => step_size = (40, 10),
            '2' => step_size = (120, 40),
            '3' => step_size = (45, 24),
            _ => _ = viewer.press(key, true),
        }
        steps.push(format!("{key} {}x{} {viewer:?}", step_size.0, step_size.1));
        let rows = sample_rows(&frame(&viewer, step_size), &[1, 4, 9, 11]);
        steps.extend(rows.into_iter().map(|row| format!("  |{row}")));
    }

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {frames}\n  }},\n  \"headless_size\": {{\n    \"width\": {width},\n    \"height\": {height}\n  }},\n  \"frames_rendered\": {frames},\n  \"non_space_cells\": {non_space_cells},\n  \"start_rows\": {},\n  \"style_samples\": {},\n  \"steps\": {}\n}}",
            json_string_array(&start_rows),
            json_string_array(&style_samples),
            json_string_array(&steps),
        );
    }
    Ok(())
}

fn sample_rows(buffer: &OptimizedBuffer, rows: &[u32]) -> Vec<String> {
    let at = |x, y| buffer.get(x, y).and_then(|cell| cell.content.as_char());
    let row = |y| {
        (0..buffer.width())
            .map(|x| at(x, y).unwrap_or(' '))
            .collect::<String>()
    };
    let rows = rows.iter().filter(|&&y| y < buffer.height());
    rows.map(|&y| row(y).trim_end().to_string()).collect()
}

fn json_string_array(values: &[String]) -> String {
    let quote = |v: &String| format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\""));
    let items: Vec<String> = values.iter().map(quote).collect();
    format!("[{}]", items.join(", "))
}

fn parse_args(mut args: impl Iterator<Item = String>) -> io::Result<Config> {
    let invalid = |message: String| io::Error::new(io::ErrorKind::InvalidInput, message);
    let mut config = Config::default();
    while let Some(arg) = args.next() {
        let missing = || invalid(format!("missing value for {arg}"));
        let mut value = || args.next().ok_or_else(missing);
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{HELP_TEXT}");
                std::process::exit(0);
            }
            "--headless" => config.headless = true,
            "--headless-dump-json" => config.headless_dump_json = true,
            "--max-frames" => {
                let frames = value()?.parse().ok();
                config.max_frames = Some(frames.ok_or_else(|| invalid(format!("bad {arg}")))?);
            }
            "--headless-size" => {
                let value = value()?;
                let size = value.split_once('x').map(|(w, h)| (w.parse(), h.parse()));
                let Some((Ok(w), Ok(h))) = size else {
                    return Err(invalid(format!("expected WxH, got {value}")));
                };
                config.headless_size = Some((u16::max(w, 1), u16::max(h, 1)));
            }
            other => return Err(invalid(format!("unknown argument: {other}"))),
        }
    }
    Ok(config)
}
