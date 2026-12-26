//! Report cards for command-line tools (ADR 0003, stages 1 and 2).
//!
//! Two drawings and their plain forms:
//!
//! - [`StageStrip`]: named stages with live progress, two rows tall, for the
//!   region a tool redraws while it runs (for example a split footer). Pair
//!   it with [`Renderer::set_progress`](crate::Renderer::set_progress) so the
//!   tab shows the same progress.
//! - [`ResultCard`]: counts by severity with a bar each, the change against a
//!   baseline, a trend sparkline, and the top items, drawn once at the end.
//!
//! Each drawing is cells in an [`OptimizedBuffer`], so it works in every
//! terminal and in a pane of any width. [`StageStrip::to_text`] and
//! [`ResultCard::to_text`] return the same rows as plain text, for a pipe, a
//! log or CI. [`ResultCard::summary`] gives the short lines a tool prints
//! under the card. [`ResultCard::to_svg`] writes the same grid as SVG.
//!
//! The module draws; the tool decides where and when to print.

use std::borrow::Cow;
use std::fmt::Write as _;

use crate::buffer::{BoxStyle, OptimizedBuffer};
use crate::cell::CellContent;
use crate::color::Rgba;
use crate::style::Style;
use crate::unicode::display_width;
use unicode_segmentation::UnicodeSegmentation;

mod output;
mod svg;

pub use output::write_cells;
pub use svg::cells_to_svg;

/// Narrowest card or strip, in columns.
pub const MIN_WIDTH: u32 = 24;

/// Widest severity bar in a result card, in columns.
const BAR_WIDTH: u32 = 12;

/// Where a stage is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StageState {
    /// Not started.
    Pending,
    /// Running now.
    Running,
    /// Finished.
    Done,
    /// Finished with a failure.
    Failed,
    /// Not run.
    Skipped,
}

/// One named stage of a run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stage {
    /// Short name, drawn as written.
    pub name: String,
    /// Where the stage is.
    pub state: StageState,
    /// Progress of a running stage, 0 to 100. Ignored in other states.
    pub percent: Option<u8>,
}

impl Stage {
    /// A pending stage.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            state: StageState::Pending,
            percent: None,
        }
    }

    /// The same stage in `state`.
    #[must_use]
    pub fn with_state(mut self, state: StageState) -> Self {
        self.state = state;
        self
    }

    /// The same stage with progress `percent`, written as at most 100.
    #[must_use]
    pub fn with_percent(mut self, percent: u8) -> Self {
        self.percent = Some(percent.min(100));
        self
    }
}

/// The stages of a run, drawn as one row of stage names and one progress row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StageStrip {
    /// The tool or run name, drawn first.
    pub title: String,
    /// The stages, in run order.
    pub stages: Vec<Stage>,
}

/// How severe a finding is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Severity {
    /// Critical.
    Critical,
    /// High.
    High,
    /// Medium.
    Medium,
    /// Low.
    Low,
    /// Information only.
    Info,
}

impl Severity {
    /// The lower-case name: `critical`, `high`, `medium`, `low`, `info`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Critical => "critical",
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
            Self::Info => "info",
        }
    }
}

/// The count for one severity, with the baseline count when there is one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SeverityCount {
    /// The severity.
    pub severity: Severity,
    /// Findings in this run.
    pub count: u64,
    /// Findings in the baseline run, if any.
    pub baseline: Option<u64>,
}

/// One finding listed on a result card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportItem {
    /// Its severity.
    pub severity: Severity,
    /// Where it is, for example `src/lib.rs:12`.
    pub location: String,
    /// What it is.
    pub message: String,
}

/// The overall result, drawn in the card's top border.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Verdict {
    /// No verdict drawn.
    #[default]
    None,
    /// `PASS`.
    Pass,
    /// `WARN`.
    Warn,
    /// `FAIL`.
    Fail,
}

impl Verdict {
    const fn label(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Pass => Some("PASS"),
            Self::Warn => Some("WARN"),
            Self::Fail => Some("FAIL"),
        }
    }
}

/// The end-of-run card.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResultCard {
    /// The tool or run name, drawn in the top border.
    pub title: String,
    /// The overall result.
    pub verdict: Verdict,
    /// Counts by severity, in the order to draw them.
    pub counts: Vec<SeverityCount>,
    /// Earlier totals, oldest first, for the trend sparkline. Empty draws no
    /// trend row.
    pub series: Vec<u64>,
    /// The findings to list, most important first.
    pub top: Vec<ReportItem>,
}

/// Colours and glyphs for the drawings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReportTheme {
    /// Border colour.
    pub border: Rgba,
    /// Main text colour.
    pub text: Rgba,
    /// Secondary text colour.
    pub dim: Rgba,
    /// Colour of a passing verdict and finished stages.
    pub pass: Rgba,
    /// Colour of a failing verdict and failed stages.
    pub fail: Rgba,
    /// Colour of a warning verdict.
    pub warn: Rgba,
    /// Colour of the running stage and the progress bar.
    pub running: Rgba,
    /// Colours of critical, high, medium, low and info, in that order.
    pub severity: [Rgba; 5],
    /// Fill behind the drawing, or `None` to keep the cells' background.
    pub background: Option<Rgba>,
    /// Use ASCII glyphs only (`+-|#`), for terminals and logs without
    /// box-drawing characters.
    pub ascii: bool,
}

impl Default for ReportTheme {
    fn default() -> Self {
        Self {
            border: Rgba::from_rgb_hex(0x30_36_3D),
            text: Rgba::from_rgb_hex(0xC9_D1_D9),
            dim: Rgba::from_rgb_hex(0x8B_94_9E),
            pass: Rgba::from_rgb_hex(0x3F_B9_50),
            fail: Rgba::from_rgb_hex(0xF8_51_49),
            warn: Rgba::from_rgb_hex(0xD2_99_22),
            running: Rgba::from_rgb_hex(0x58_A6_FF),
            severity: [
                Rgba::from_rgb_hex(0xF8_51_49),
                Rgba::from_rgb_hex(0xDB_6D_28),
                Rgba::from_rgb_hex(0xD2_99_22),
                Rgba::from_rgb_hex(0x58_A6_FF),
                Rgba::from_rgb_hex(0x8B_94_9E),
            ],
            background: None,
            ascii: false,
        }
    }
}

impl ReportTheme {
    /// The default colours with ASCII glyphs.
    #[must_use]
    pub fn ascii() -> Self {
        Self {
            ascii: true,
            ..Self::default()
        }
    }

    /// Shared Genesis dark palette with WCAG AA (`>= 4.5:1`) text and severity
    /// contrast over `#100F0F` and `>= 3.0:1` border contrast.
    #[must_use]
    pub fn genesis_dark() -> Self {
        let critical = Rgba::from_rgb_hex(0xE8_70_5F); // Flexoki red-300 (6.30:1 on #100F0F)
        let high = Rgba::from_rgb_hex(0xDA_70_2C); // Flexoki orange-400 (5.77:1)
        let medium = Rgba::from_rgb_hex(0xD0_A2_15); // Flexoki yellow-400 (8.08:1)
        let low = Rgba::from_rgb_hex(0x3A_A9_9F); // Flexoki cyan-400 / accent (6.70:1)
        let info = Rgba::from_rgb_hex(0x87_85_80); // Flexoki base-500 / tx-2 (5.19:1)
        Self {
            border: Rgba::from_rgb_hex(0x6F_6E_69), // Flexoki base-600 (3.75:1)
            text: Rgba::from_rgb_hex(0xCE_CD_C3),   // Flexoki tx (11.98:1)
            dim: info,
            pass: Rgba::from_rgb_hex(0x87_9A_39), // Flexoki green-400 (6.12:1)
            fail: critical,
            warn: medium,
            running: low,
            severity: [critical, high, medium, low, info],
            background: Some(Rgba::from_rgb_hex(0x10_0F_0F)),
            ascii: false,
        }
    }

    /// Shared Genesis light palette with WCAG AA (`>= 4.5:1`) text and severity
    /// contrast over `#FFFCF0` and `>= 3.0:1` border contrast.
    #[must_use]
    pub fn genesis_light() -> Self {
        let critical = Rgba::from_rgb_hex(0xAF_30_29); // Flexoki red-600 (6.23:1 on #FFFCF0)
        let high = Rgba::from_rgb_hex(0xBC_52_15); // Flexoki orange-600 (4.69:1)
        let medium = Rgba::from_rgb_hex(0x66_4D_01); // Flexoki yellow-800 (7.78:1)
        let low = Rgba::from_rgb_hex(0x1C_6C_66); // Flexoki cyan-700 / accent (6.03:1)
        let info = Rgba::from_rgb_hex(0x57_56_53); // Flexoki base-700 / tx-2 (7.14:1)
        Self {
            border: Rgba::from_rgb_hex(0x87_85_80), // Flexoki base-500 (3.59:1)
            text: Rgba::from_rgb_hex(0x10_0F_0F),   // Flexoki tx (18.62:1)
            dim: info,
            pass: Rgba::from_rgb_hex(0x53_69_07), // Flexoki green-700 (6.03:1)
            fail: critical,
            warn: medium,
            running: low,
            severity: [critical, high, medium, low, info],
            background: Some(Rgba::from_rgb_hex(0xFF_FC_F0)),
            ascii: false,
        }
    }

    /// Return the same palette using pure ASCII box and bar glyphs.
    #[must_use]
    pub const fn with_ascii(mut self) -> Self {
        self.ascii = true;
        self
    }

    const fn severity_color(&self, severity: Severity) -> Rgba {
        match severity {
            Severity::Critical => self.severity[0],
            Severity::High => self.severity[1],
            Severity::Medium => self.severity[2],
            Severity::Low => self.severity[3],
            Severity::Info => self.severity[4],
        }
    }

    const fn stage_glyph(&self, state: StageState) -> char {
        match (state, self.ascii) {
            (StageState::Done, false) => '✓',
            (StageState::Running, false) => '●',
            (StageState::Pending, false) => '○',
            (StageState::Failed, false) => '✗',
            (StageState::Skipped, false) => '–',
            (StageState::Done, true) => '+',
            (StageState::Running, true) => '>',
            (StageState::Pending, true) => '.',
            (StageState::Failed, true) => 'x',
            (StageState::Skipped, true) => '-',
        }
    }

    const fn stage_color(&self, state: StageState) -> Rgba {
        match state {
            StageState::Done => self.pass,
            StageState::Running => self.running,
            StageState::Failed => self.fail,
            StageState::Pending | StageState::Skipped => self.dim,
        }
    }

    const fn bar_full(&self) -> char {
        if self.ascii { '#' } else { '█' }
    }

    const fn bar_empty(&self) -> char {
        if self.ascii { '.' } else { '░' }
    }

    fn box_style(&self) -> BoxStyle {
        let style = Style::fg(self.border);
        if self.ascii {
            BoxStyle {
                top_left: '+',
                top_right: '+',
                bottom_left: '+',
                bottom_right: '+',
                horizontal: '-',
                vertical: '|',
                style,
            }
        } else {
            BoxStyle::rounded(style)
        }
    }

    const fn rule(&self) -> (char, char, char) {
        if self.ascii {
            ('+', '-', '+')
        } else {
            ('├', '─', '┤')
        }
    }

    fn spark(&self, level: usize) -> char {
        const BLOCKS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
        const RAMP: [char; 8] = ['_', '.', ':', '-', '=', '+', '*', '#'];
        let table = if self.ascii { &RAMP } else { &BLOCKS };
        table[level.min(table.len() - 1)]
    }

    fn style(&self, fg: Rgba) -> Style {
        self.background
            .map_or_else(|| Style::fg(fg), |bg| Style::fg(fg).with_bg(bg))
    }
}

/// Cut `text` to at most `width` columns, ending in `…` (or `~` in ASCII)
/// when it was cut.
fn fit(text: &str, width: usize, ascii: bool) -> Cow<'_, str> {
    if display_width(text) <= width {
        return Cow::Borrowed(text);
    }
    if width == 0 {
        return Cow::Borrowed("");
    }
    let mark = if ascii { "~" } else { "…" };
    let mut out = String::with_capacity(text.len().min(width.saturating_mul(4)) + mark.len());
    let mut used = 0;
    for grapheme in text.graphemes(true) {
        let w = display_width(grapheme);
        if used + w + 1 > width {
            break;
        }
        out.push_str(grapheme);
        used += w;
    }
    out.push_str(mark);
    Cow::Owned(out)
}

fn columns(text: &str) -> u32 {
    u32::try_from(display_width(text)).unwrap_or(u32::MAX)
}

/// The rows of `buffer` from `y` for `height` rows, as text with trailing
/// spaces removed.
fn buffer_rows(buffer: &OptimizedBuffer, y: u32, height: u32) -> String {
    let rows = height as usize;
    let cols = buffer.width() as usize;
    let mut out = String::with_capacity(rows.saturating_mul(cols.saturating_add(1)));
    let mut line = String::with_capacity(cols);
    for row in y..y.saturating_add(height) {
        line.clear();
        for x in 0..buffer.width() {
            match buffer.get(x, row).map(|cell| cell.content) {
                Some(CellContent::Continuation) => {}
                Some(CellContent::Empty) | None => line.push(' '),
                Some(_) => match buffer.cell_text(x, row, None) {
                    Some(text) => line.push_str(&text),
                    None => line.push(' '),
                },
            }
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

impl StageStrip {
    /// Rows the strip takes: the stage row and the progress row.
    pub const HEIGHT: u32 = 2;

    /// Overall progress, 0 to 100: finished, failed and skipped stages count
    /// in full, the running stage by its percent.
    #[must_use]
    pub fn percent(&self) -> u8 {
        if self.stages.is_empty() {
            return 0;
        }
        let total: u32 = self
            .stages
            .iter()
            .map(|stage| match stage.state {
                StageState::Done | StageState::Failed | StageState::Skipped => 100,
                StageState::Running => u32::from(stage.percent.unwrap_or(0).min(100)),
                StageState::Pending => 0,
            })
            .sum();
        let count = u32::try_from(self.stages.len()).unwrap_or(u32::MAX);
        u8::try_from(total / count).unwrap_or(100)
    }

    /// Draw the strip at (`x`, `y`), `width` columns wide (at least
    /// [`MIN_WIDTH`]), and return the rows drawn.
    ///
    /// Row one is the title and each stage as a glyph and its name; when the
    /// names do not fit, the stages are glyphs only and the running stage's
    /// name follows. Row two is a progress bar with `done/total` and the
    /// percent.
    pub fn draw(
        &self,
        buffer: &mut OptimizedBuffer,
        x: u32,
        y: u32,
        width: u32,
        theme: &ReportTheme,
    ) -> u32 {
        let width = width.max(MIN_WIDTH);
        if let Some(bg) = theme.background {
            buffer.fill_rect(x, y, width, Self::HEIGHT, bg);
        }
        let limit = x.saturating_add(width);
        let mut col = x;
        let title = fit(&self.title, (width / 3) as usize, theme.ascii);
        if !title.is_empty() {
            buffer.draw_text(col, y, &title, theme.style(theme.text).with_bold());
            col = col.saturating_add(columns(&title) + 2);
        }
        let full: u32 = self
            .stages
            .iter()
            .map(|stage| columns(&stage.name) + 2 + Self::percent_label(stage).len() as u32 + 2)
            .sum();
        let compact = col.saturating_add(full) > limit;
        for stage in &self.stages {
            let glyph = theme.stage_glyph(stage.state);
            let style = theme.style(theme.stage_color(stage.state));
            if col >= limit {
                break;
            }
            buffer.draw_text(col, y, &glyph.to_string(), style);
            col += 1;
            if compact {
                continue;
            }
            let label = format!(" {}{}", stage.name, Self::percent_label(stage));
            let room = limit.saturating_sub(col) as usize;
            let label = fit(&label, room, theme.ascii);
            let text_style = if stage.state == StageState::Running {
                theme.style(theme.text).with_bold()
            } else {
                theme.style(theme.dim)
            };
            buffer.draw_text(col, y, &label, text_style);
            col = col.saturating_add(columns(&label) + 2);
        }
        if compact && let Some(stage) = self.stages.iter().find(|s| s.state == StageState::Running)
        {
            let label = format!("  {}{}", stage.name, Self::percent_label(stage));
            let room = limit.saturating_sub(col) as usize;
            let label = fit(&label, room, theme.ascii);
            buffer.draw_text(col, y, &label, theme.style(theme.text).with_bold());
        }

        let done = self
            .stages
            .iter()
            .filter(|s| matches!(s.state, StageState::Done | StageState::Skipped))
            .count();
        let percent = self.percent();
        let tail = format!(" {done}/{} {percent:>3}%", self.stages.len());
        let bar_width = width.saturating_sub(columns(&tail));
        let filled = bar_width * u32::from(percent) / 100;
        let failed = self.stages.iter().any(|s| s.state == StageState::Failed);
        let bar_color = if failed { theme.fail } else { theme.running };
        let full_bar: String = std::iter::repeat_n(theme.bar_full(), filled as usize).collect();
        let empty_bar: String =
            std::iter::repeat_n(theme.bar_empty(), (bar_width - filled) as usize).collect();
        buffer.draw_text(x, y + 1, &full_bar, theme.style(bar_color));
        buffer.draw_text(x + filled, y + 1, &empty_bar, theme.style(theme.border));
        buffer.draw_text(x + bar_width, y + 1, &tail, theme.style(theme.dim));
        Self::HEIGHT
    }

    fn percent_label(stage: &Stage) -> String {
        match (stage.state, stage.percent) {
            (StageState::Running, Some(percent)) => format!(" {percent}%"),
            _ => String::new(),
        }
    }

    /// The strip as plain text, `width` columns wide: the same rows
    /// [`draw`](Self::draw) draws, without colour.
    #[must_use]
    pub fn to_text(&self, width: u32, theme: &ReportTheme) -> String {
        let width = width.max(MIN_WIDTH);
        let mut buffer = OptimizedBuffer::new(width, Self::HEIGHT);
        let plain = ReportTheme {
            background: None,
            ..*theme
        };
        self.draw(&mut buffer, 0, 0, width, &plain);
        buffer_rows(&buffer, 0, Self::HEIGHT)
    }
}

impl ResultCard {
    /// The sum of all counts.
    #[must_use]
    pub fn total(&self) -> u64 {
        self.counts.iter().map(|c| c.count).sum()
    }

    /// The sum of all baseline counts, when every count has one.
    #[must_use]
    pub fn baseline_total(&self) -> Option<u64> {
        if self.counts.is_empty() {
            return None;
        }
        self.counts.iter().map(|c| c.baseline).sum()
    }

    /// Rows the card takes at any width.
    #[must_use]
    pub fn height(&self) -> u32 {
        let counts = u32::try_from(self.counts.len()).unwrap_or(u32::MAX);
        let trend = u32::from(!self.series.is_empty());
        let top = u32::try_from(self.top.len()).unwrap_or(u32::MAX);
        let list = if top == 0 { 0 } else { top + 1 };
        // Borders, the total row, the counts, the trend, the list and its rule.
        2u32.saturating_add(1)
            .saturating_add(counts)
            .saturating_add(trend)
            .saturating_add(list)
    }

    /// Draw the card at (`x`, `y`), `width` columns wide (at least
    /// [`MIN_WIDTH`]), and return the rows drawn, [`height`](Self::height).
    pub fn draw(
        &self,
        buffer: &mut OptimizedBuffer,
        x: u32,
        y: u32,
        width: u32,
        theme: &ReportTheme,
    ) -> u32 {
        let width = width.max(MIN_WIDTH);
        let height = self.height();
        if let Some(bg) = theme.background {
            buffer.fill_rect(x, y, width, height, bg);
        }
        buffer.draw_box(x, y, width, height, theme.box_style());
        let inner = width - 4;
        let left = x + 2;

        // Title and verdict in the top border.
        let verdict = self.verdict.label();
        let verdict_room = verdict.map_or(0, |v| v.len() as u32 + 3);
        let title = fit(
            &self.title,
            inner.saturating_sub(verdict_room + 3) as usize,
            theme.ascii,
        );
        if !title.is_empty() {
            buffer.draw_text(
                left,
                y,
                &format!(" {title} "),
                theme.style(theme.text).with_bold(),
            );
        }
        if let Some(label) = verdict {
            let color = match self.verdict {
                Verdict::Pass => theme.pass,
                Verdict::Warn => theme.warn,
                Verdict::Fail | Verdict::None => theme.fail,
            };
            let at = x + width - 2 - label.len() as u32 - 2;
            buffer.draw_text(at, y, &format!(" {label} "), theme.style(color).with_bold());
        }

        // Total and change against the baseline.
        let mut row = y + 1;
        let total = self.total();
        let noun = if total == 1 { "finding" } else { "findings" };
        let mut line = format!("{total} {noun}");
        if let Some(base) = self.baseline_total() {
            let _ = write!(line, "   {} vs baseline", signed_change(total, base));
        }
        buffer.draw_text(
            left,
            row,
            &fit(&line, inner as usize, theme.ascii),
            theme.style(theme.text).with_bold(),
        );
        row += 1;

        // One row per severity: name, count, bar, change.
        let max = self.counts.iter().map(|c| c.count).max().unwrap_or(0);
        let count_width = self
            .counts
            .iter()
            .map(|c| c.count.to_string().len())
            .max()
            .unwrap_or(1);
        let bar_room = BAR_WIDTH.min(inner.saturating_sub(10 + count_width as u32 + 6));
        for count in &self.counts {
            let color = theme.severity_color(count.severity);
            let name = format!(
                "{:<8} {:>count_width$}",
                count.severity.as_str(),
                count.count
            );
            let name = fit(&name, inner as usize, theme.ascii);
            buffer.draw_text(left, row, &name, theme.style(theme.text));
            let mut col = left + columns(&name) + 1;
            if bar_room > 0 && max > 0 {
                let cells = if count.count == 0 {
                    0
                } else {
                    let scaled = count.count.saturating_mul(u64::from(bar_room)) / max;
                    u32::try_from(scaled).unwrap_or(bar_room).clamp(1, bar_room)
                };
                let bar: String = std::iter::repeat_n(theme.bar_full(), cells as usize).collect();
                buffer.draw_text(col, row, &bar, theme.style(color));
                col += bar_room + 1;
            }
            if let Some(base) = count.baseline {
                let change = signed_change(count.count, base);
                let room = (left + inner).saturating_sub(col) as usize;
                let change_color = match count.count.cmp(&base) {
                    std::cmp::Ordering::Greater => theme.fail,
                    std::cmp::Ordering::Less => theme.pass,
                    std::cmp::Ordering::Equal => theme.dim,
                };
                buffer.draw_text(
                    col,
                    row,
                    &fit(&change, room, theme.ascii),
                    theme.style(change_color),
                );
            }
            row += 1;
        }

        // Trend sparkline.
        if !self.series.is_empty() {
            let label = "trend ";
            buffer.draw_text(left, row, label, theme.style(theme.dim));
            let room = inner.saturating_sub(columns(label)) as usize;
            let start = self.series.len().saturating_sub(room);
            let shown = &self.series[start..];
            let low = shown.iter().copied().min().unwrap_or(0);
            let high = shown.iter().copied().max().unwrap_or(0);
            let spark: String = shown
                .iter()
                .map(|&value| {
                    let level = if high == low {
                        3
                    } else {
                        usize::try_from((value - low).saturating_mul(7) / (high - low)).unwrap_or(7)
                    };
                    theme.spark(level)
                })
                .collect();
            buffer.draw_text(
                left + columns(label),
                row,
                &spark,
                theme.style(theme.running),
            );
            row += 1;
        }

        // The top findings under a rule.
        if !self.top.is_empty() {
            let (l, h, r) = theme.rule();
            let rule: String = std::iter::once(l)
                .chain(std::iter::repeat_n(h, (width - 2) as usize))
                .chain(std::iter::once(r))
                .collect();
            buffer.draw_text(x, row, &rule, theme.style(theme.border));
            row += 1;
            for item in &self.top {
                let tag = format!("{:<8} ", item.severity.as_str());
                buffer.draw_text(
                    left,
                    row,
                    &tag,
                    theme.style(theme.severity_color(item.severity)),
                );
                let rest = format!("{}  {}", item.location, item.message);
                let room = inner.saturating_sub(columns(&tag)) as usize;
                buffer.draw_text(
                    left + columns(&tag),
                    row,
                    &fit(&rest, room, theme.ascii),
                    theme.style(theme.text),
                );
                row += 1;
            }
        }
        height
    }

    /// The card as plain text, `width` columns wide: the same rows
    /// [`draw`](Self::draw) draws, without colour.
    #[must_use]
    pub fn to_text(&self, width: u32, theme: &ReportTheme) -> String {
        let width = width.max(MIN_WIDTH);
        let height = self.height();
        let mut buffer = OptimizedBuffer::new(width, height);
        let plain = ReportTheme {
            background: None,
            ..*theme
        };
        self.draw(&mut buffer, 0, 0, width, &plain);
        buffer_rows(&buffer, 0, height)
    }

    /// Short lines for a log or the copy under a card: the verdict and
    /// counts on one line, then one line per listed finding.
    #[must_use]
    pub fn summary(&self) -> String {
        let mut out = self.title.clone();
        if let Some(label) = self.verdict.label() {
            let _ = write!(out, ": {label}");
        }
        let parts: Vec<String> = self
            .counts
            .iter()
            .filter(|c| c.count > 0)
            .map(|c| format!("{} {}", c.count, c.severity.as_str()))
            .collect();
        let total = self.total();
        let noun = if total == 1 { "finding" } else { "findings" };
        let _ = write!(out, ", {total} {noun}");
        if !parts.is_empty() {
            let _ = write!(out, " ({})", parts.join(", "));
        }
        if let Some(base) = self.baseline_total() {
            let _ = write!(out, ", {} vs baseline", signed_change(total, base));
        }
        out.push('\n');
        for item in &self.top {
            let _ = writeln!(
                out,
                "  {} {} {}",
                item.severity.as_str(),
                item.location,
                item.message
            );
        }
        out
    }

    /// The card as SVG, `width` columns wide, each cell `cell_width` by
    /// `cell_height` pixels, in a monospace font. The grid is the one
    /// [`draw`](Self::draw) draws, so the SVG and the cells match.
    #[must_use]
    pub fn to_svg(
        &self,
        width: u32,
        cell_width: u32,
        cell_height: u32,
        theme: &ReportTheme,
    ) -> String {
        let width = width.max(MIN_WIDTH);
        let height = self.height();
        let mut buffer = OptimizedBuffer::new(width, height);
        self.draw(&mut buffer, 0, 0, width, theme);
        cells_to_svg(&buffer, cell_width.max(1), cell_height.max(1))
    }
}

/// `+N`, `-N` or `=`, the change from `base` to `now`.
fn signed_change(now: u64, base: u64) -> String {
    match now.cmp(&base) {
        std::cmp::Ordering::Greater => format!("+{}", now - base),
        std::cmp::Ordering::Less => format!("-{}", base - now),
        std::cmp::Ordering::Equal => "=".to_owned(),
    }
}
