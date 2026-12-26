//! First-draw timing node. Upstream parity: `renderables/TimeToFirstDraw.ts`
//! in `@opentui/core`. The public types are re-exported from
//! [`crate::retained`]; their documentation describes the behavior.

use std::borrow::Cow;
use std::cell::Cell;
use std::time::Instant;

use crate::buffer::OptimizedBuffer;
use crate::clock::ManualClock;
use crate::color::Rgba;
use crate::renderer::Rect;
use crate::retained::base::{
    Renderable, RenderableOptions, RenderableState, draw_at_signed_origin, options_to_state,
    reach_to_frame_edge, rect_from_box,
};
use crate::style::Style;
use crate::unicode::is_terminal_control;

/// Upstream's default label.
const DEFAULT_LABEL: &str = "Time to first draw";
/// Upstream's default text color, `#AAAAAA`.
const DEFAULT_FG: Rgba = Rgba::from_rgb_u8(0xAA, 0xAA, 0xAA);
/// Upstream's default precision, also used for a non-finite precision.
const DEFAULT_PRECISION: usize = 2;
/// The largest precision JavaScript's `toFixed` accepts.
const MAX_PRECISION: usize = 100;
/// The smallest value that JavaScript's `toFixed` writes in exponent notation.
const JS_EXPONENT_LIMIT: f64 = 1e21;
/// A tab as upstream's native `drawText` draws it: two space cells
/// (`tab_width` in `buffer.zig`).
const TAB_CELLS: &str = "  ";

/// Options for a [`TimeToFirstDrawRenderable`].
///
/// Upstream: `TimeToFirstDrawOptions`. The struct is `#[non_exhaustive]`:
/// start from [`TimeToFirstDrawOptions::default`] and set fields.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct TimeToFirstDrawOptions {
    /// Text color. Default: `renderable.fg` when set, otherwise `#AAAAAA`.
    pub fg: Option<Rgba>,
    /// Text in front of the time. Default: `Time to first draw`.
    pub label: Option<String>,
    /// Digits after the decimal point. Default: 2. A non-finite value means
    /// 2. Other values are rounded down and clamped to `0..=100`.
    pub precision: Option<f64>,
    /// The instant the runtime counts from. Default: the moment the node is
    /// created. Ignored when `clock` is set.
    pub origin: Option<Instant>,
    /// A manual time source. When set, the runtime is the clock's elapsed
    /// time at the first draw.
    pub clock: Option<ManualClock>,
    /// Position, size, visibility, and the fallback text color. An unset
    /// height is 1. Text attribute flags and `bg` are not drawn; upstream
    /// draws the text with its color only.
    pub renderable: RenderableOptions,
}

/// Where the runtime is read from.
#[derive(Clone, Debug)]
enum TimeSource {
    /// The system clock, measured from an origin.
    Since(Instant),
    /// A clock the caller advances.
    Manual(ManualClock),
}

impl TimeSource {
    fn elapsed_ms(&self) -> f64 {
        let elapsed = match self {
            Self::Since(origin) => Instant::now().saturating_duration_since(*origin),
            Self::Manual(clock) => clock.elapsed(),
        };
        // Dividing whole nanoseconds keeps exact millisecond values exact.
        elapsed.as_nanos() as f64 / 1_000_000.0
    }
}

/// A one-row node that records and shows the time of its first draw.
///
/// Upstream parity: `TimeToFirstDrawRenderable` in `@opentui/core`
/// (`renderables/TimeToFirstDraw.ts` at the stable pin `da5507e1`). The node
/// records the time on its first draw and keeps it until
/// [`reset`](Self::reset). Each draw shows `<label>: <ms>ms`. The number is
/// written as JavaScript's `toFixed` writes it, at every precision from 0 to
/// 100.
///
/// The cut and centering measure terminal cell width without splitting
/// grapheme clusters, matching upstream PR #1828 (`fit_text_to_width`). Text
/// wider than the row width stops before the first grapheme that would cross
/// the edge, never emits U+FFFD, draws over a transparent background, and
/// fades with its ancestors' opacity.
///
/// Control characters stay on one row, as upstream's native `drawText` draws
/// them. A tab draws as two spaces. The other C0 control characters and DEL,
/// including line feed and carriage return, draw nothing and move nothing. The
/// cut and the centering still count each control character as one code unit.
///
/// Upstream emits no event for the first draw, and neither does this node.
/// [`runtime_ms`](Self::runtime_ms) is `None` until the first draw
/// and then holds that draw's time. Later draws do not change it.
///
/// A draw is a call to [`Renderable::render`]. The default tree walk skips a
/// hidden node and its children, so a hidden node records nothing until it is
/// shown. A destroyed node does not draw and does not record. A node that is
/// removed from its parent before its first draw keeps `None`. If it is added
/// again, it records on its next draw. Removal does not clear a recorded
/// value; [`reset`](Self::reset) does.
///
/// A tree owns its nodes as `Box<dyn Renderable>`, which has no downcast. So
/// after the node is added to a [`CliRenderer`](crate::retained::CliRenderer)
/// tree, [`runtime_ms`](Self::runtime_ms), [`reset`](Self::reset) and the
/// setters cannot be reached through the tree. To keep them, hold the node in
/// an `Rc<RefCell<TimeToFirstDrawRenderable>>` and add a wrapper node to the
/// tree instead. The wrapper implements [`Renderable`] with its own
/// [`RenderableState`], and its `render` calls
/// `node.borrow().render_recursive(buffer, delta_time)`. A frame then records
/// the time, and `node.borrow().runtime_ms()` reads it.
///
/// Differences from upstream:
///
/// - Time origin. Upstream reads `performance.now()`, the milliseconds since
///   the JavaScript time origin. The Rust standard library has no process
///   start time, so the runtime counts from [`TimeToFirstDrawOptions::origin`],
///   which defaults to the moment the node is created. Pass an [`Instant`]
///   taken at the start of `main` to measure from process start. A
///   [`ManualClock`] in [`TimeToFirstDrawOptions::clock`] replaces the system
///   clock: the runtime is then the clock's elapsed time at the first draw.
/// - Layout. Upstream sets `width: "100%"`, `height: 1`, `flexShrink: 0` and
///   `alignSelf: "center"`. The retained tree has no flex layout. An unset
///   width fills the render target from `left` to the right edge, as for
///   [`TextRenderable`](crate::retained::TextRenderable), and an unset height
///   is 1.
/// - Color. `fg` is an [`Rgba`]. Convert an upstream color string with
///   [`parse_color_input`](crate::color::parse_color_input).
/// - Color fallback. An unset `fg` falls back to `renderable.fg` and then to
///   `#AAAAAA`. Upstream's options have no `renderable.fg`, so its fallback
///   is `#AAAAAA` only.
/// - Precision above 100. JavaScript's `toFixed` throws a `RangeError` and the
///   draw fails. This node clamps the precision to 100.
/// - C1 control characters (U+0080 to U+009F). They draw nothing here, because
///   the crate's `draw_text` never stores a control character in a cell.
///   Upstream draws some of them as cells.
#[derive(Debug)]
pub struct TimeToFirstDrawRenderable {
    /// Shared renderable state: ID, position, size, visibility and colors. Width of `None` reaches from `left` to the frame's right edge; height defaults to 1 row.
    pub state: RenderableState,
    label: String,
    precision: usize,
    time_source: TimeSource,
    runtime_ms: Cell<Option<f64>>,
}

impl TimeToFirstDrawRenderable {
    /// Build a timing node with upstream's defaults.
    #[must_use]
    pub fn new(id: impl Into<String>, options: TimeToFirstDrawOptions) -> Self {
        let TimeToFirstDrawOptions {
            fg,
            label,
            precision,
            origin,
            clock,
            renderable,
        } = options;
        let fg = fg.or(renderable.fg).unwrap_or(DEFAULT_FG);
        let mut state = options_to_state(renderable);
        state.id = id.into();
        state.fg = Some(fg);
        state.height = state.height.or(Some(1));
        let time_source = clock.map_or_else(
            || TimeSource::Since(origin.unwrap_or_else(Instant::now)),
            TimeSource::Manual,
        );
        Self {
            state,
            label: label.unwrap_or_else(|| DEFAULT_LABEL.to_owned()),
            precision: precision.map_or(DEFAULT_PRECISION, normalize_precision),
            time_source,
            runtime_ms: Cell::new(None),
        }
    }

    /// Milliseconds from the origin to the first draw, or `None` before the
    /// first draw and after [`reset`](Self::reset). Upstream: `runtimeMs`.
    #[must_use]
    pub const fn runtime_ms(&self) -> Option<f64> {
        self.runtime_ms.get()
    }

    /// Set the text color and mark the node dirty. Upstream: the `fg` setter.
    pub fn set_fg(&mut self, fg: Rgba) {
        self.state.fg = Some(fg);
        self.mark_dirty();
    }

    /// Same as [`set_fg`](Self::set_fg). Upstream: the `color` setter.
    pub fn set_color(&mut self, color: Rgba) {
        self.set_fg(color);
    }

    /// Set the label and mark the node dirty. The same label changes nothing.
    /// Upstream: the `textLabel` setter.
    pub fn set_text_label(&mut self, label: impl Into<String>) {
        let label = label.into();
        if label == self.label {
            return;
        }
        self.label = label;
        self.mark_dirty();
    }

    /// Set the digits after the decimal point and mark the node dirty.
    ///
    /// The value is normalized as in [`TimeToFirstDrawOptions::precision`].
    /// A value that normalizes to the current precision changes nothing.
    /// Upstream: the `decimals` setter.
    pub fn set_decimals(&mut self, decimals: impl Into<f64>) {
        let precision = normalize_precision(decimals.into());
        if precision == self.precision {
            return;
        }
        self.precision = precision;
        self.mark_dirty();
    }

    /// Clear the recorded time and mark the node dirty. The next draw records
    /// the time again, measured from the same origin. Upstream: `reset()`.
    pub fn reset(&mut self) {
        self.runtime_ms.set(None);
        self.mark_dirty();
    }

    /// The row width in cells: the set width, or the target width from the
    /// left column to the right edge.
    fn row_width(&self, target_width: u32) -> u32 {
        self.state
            .width
            .unwrap_or_else(|| reach_to_frame_edge(target_width, self.state.left))
    }
}

impl Renderable for TimeToFirstDrawRenderable {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn state(&self) -> &RenderableState {
        &self.state
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        &mut self.state
    }

    fn hit_rect(&self, frame_width: u32, _frame_height: u32) -> Option<Rect> {
        rect_from_box(
            self.state.left,
            self.state.top,
            self.row_width(frame_width),
            self.state.height.unwrap_or(1),
        )
    }

    fn render(&self, buffer: &mut OptimizedBuffer, _delta_time: f64) {
        if self.state.destroyed {
            return;
        }
        let runtime_ms = self.runtime_ms.get().unwrap_or_else(|| {
            let runtime_ms = self.time_source.elapsed_ms();
            self.runtime_ms.set(Some(runtime_ms));
            runtime_ms
        });

        let content = format!("{}: {}ms", self.label, to_fixed(runtime_ms, self.precision));
        let max_width = self.row_width(buffer.width());
        if max_width == 0 {
            return;
        }
        let single_row = one_row_text(&content);
        let (visible, visible_width) =
            crate::buffer::fit_text_to_width(&single_row, max_width, false);
        if visible.is_empty() {
            return;
        }
        let pad = max_width.saturating_sub(visible_width) / 2;
        let fg = self.state.fg.unwrap_or(DEFAULT_FG);
        // `draw_text` does not stop at the row width, so the scratch buffer
        // for a negative origin spans the frame's reach.
        draw_at_signed_origin(
            buffer,
            self.state.left,
            self.state.top,
            u32::MAX,
            1,
            |buffer, x, y| {
                let x = x.saturating_add(pad);
                buffer.draw_text(x, y, &visible, Style::fg(fg));
            },
        );
    }
}

/// Upstream's `normalizePrecision`, with JavaScript's `toFixed` limit of 100.
fn normalize_precision(value: f64) -> usize {
    if !value.is_finite() {
        return DEFAULT_PRECISION;
    }
    // The value is finite, so the clamp bounds it and the cast is exact.
    value.floor().clamp(0.0, MAX_PRECISION as f64) as usize
}

/// `text` as upstream's native `drawText` draws it on one row: each tab
/// becomes two spaces, and the other control characters are left out.
///
/// The crate's `draw_text` moves to the next row on a line feed, goes back to
/// the first column on a carriage return, and draws nothing for a tab.
fn one_row_text(text: &str) -> Cow<'_, str> {
    if !text.chars().any(is_terminal_control) {
        return Cow::Borrowed(text);
    }
    let mut drawn = String::with_capacity(text.len() + TAB_CELLS.len());
    for ch in text.chars() {
        if ch == '\t' {
            drawn.push_str(TAB_CELLS);
        } else if !is_terminal_control(ch) {
            drawn.push(ch);
        }
    }
    Cow::Owned(drawn)
}

/// JavaScript's `Number.prototype.toFixed` for a finite, non-negative `value`
/// and a `precision` of at most 100.
///
/// Below 1e21, JavaScript picks the integer `n` for which
/// `n / 10^precision - value` is closest to zero, from the exact value of the
/// double, and the larger `n` when two are equally close. Rust's formatting
/// also rounds the exact value, but it rounds a tie to even. A tie at
/// `precision` digits has an exact decimal expansion with `precision + 1`
/// fractional digits, the last of which is 5. Formatting with that many
/// digits therefore rounds nothing. Dropping the 5 and adding one unit in the
/// last place gives the JavaScript result.
///
/// From 1e21, `toFixed` returns the value as `Number.prototype.toString`
/// writes it: the shortest digits in exponent notation, such as `1e+21`.
fn to_fixed(value: f64, precision: usize) -> String {
    if value >= JS_EXPONENT_LIMIT {
        return format!("{value:e}").replacen('e', "e+", 1);
    }
    if !is_decimal_tie(value, precision) {
        return format!("{value:.precision$}");
    }
    let exact_digits = precision + 1;
    let exact = format!("{value:.exact_digits$}");
    // A tie's exact expansion always ends in 5; see `is_decimal_tie`.
    let Some(kept) = exact.strip_suffix('5') else {
        return format!("{value:.precision$}");
    };
    add_last_place_unit(kept.strip_suffix('.').unwrap_or(kept))
}

/// Add one unit in the last place of the non-negative decimal `text`. The
/// carry runs through nines and over the decimal point: `0.99` gives `1.00`
/// and `9` gives `10`.
fn add_last_place_unit(text: &str) -> String {
    let mut digits = text.as_bytes().to_vec();
    let mut carry = true;
    for digit in digits.iter_mut().rev() {
        match *digit {
            b'.' => {}
            b'9' => *digit = b'0',
            _ => {
                *digit += 1;
                carry = false;
                break;
            }
        }
    }
    let mut out = String::with_capacity(digits.len() + 1);
    if carry {
        out.push('1');
    }
    out.extend(digits.into_iter().map(char::from));
    out
}

/// Whether the positive `value` lies exactly halfway between two numbers with
/// `precision` decimal places.
///
/// Write `value` as `m * 2^e` with `m` odd. Then `2 * value * 10^precision`
/// is `m * 5^precision * 2^(e + precision + 1)`, which is an odd integer
/// exactly when `e == -(precision + 1)`.
fn is_decimal_tie(value: f64, precision: usize) -> bool {
    if !value.is_finite() || value <= 0.0 {
        return false;
    }
    let bits = value.to_bits();
    let biased_exponent = ((bits >> 52) & 0x7ff) as i64;
    let fraction = bits & ((1_u64 << 52) - 1);
    let (mantissa, exponent) = if biased_exponent == 0 {
        (fraction, -1074)
    } else {
        (fraction | (1_u64 << 52), biased_exponent - 1075)
    };
    let lowest_set_bit = exponent + i64::from(mantissa.trailing_zeros());
    lowest_set_bit == -(precision as i64 + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cell::CellContent;
    use std::time::Duration;

    /// GH #48 (upstream PR #1828): `TimeToFirstDraw` fits by cell width without
    /// cutting mid-grapheme or emitting U+FFFD, centers on fitted cell width,
    /// keeps a transparent background, and fades with ancestor opacity.
    #[test]
    fn wide_cjk_and_emoji_label_fits_by_cell_width_and_fades_with_opacity() {
        let clock = ManualClock::new();
        clock.advance(Duration::from_millis(12));
        let mut node = TimeToFirstDrawRenderable::new(
            "ttfd-wide",
            TimeToFirstDrawOptions {
                label: Some("initial".to_owned()),
                precision: Some(2.0),
                clock: Some(clock.clone()),
                fg: Some(Rgba::RED),
                renderable: RenderableOptions {
                    left: 0,
                    top: 0,
                    width: Some(5),
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        assert_eq!(node.runtime_ms(), None);
        node.set_fg(Rgba::GREEN);
        node.set_color(Rgba::WHITE);
        node.set_text_label("🚀日本語");
        node.set_decimals(0.0);
        // "🚀日本語: 12ms" starts with 🚀 (2 cells) + 日 (2 cells) = 4 cells.
        // At width 5, 本 (2 cells) would reach 6 > 5, so fitted text is "🚀日"
        // (4 cells), centered with pad (5 - 4) / 2 = 0; cell 4 stays empty and
        // no U+FFFD appears.
        let mut buf = OptimizedBuffer::new(10, 1);
        let bg = Rgba::from_rgb_u8(20, 40, 60);
        buf.clear(bg);
        buf.push_opacity(0.5);
        node.render(&mut buf, 0.0);
        buf.pop_opacity();
        assert_eq!(node.runtime_ms(), Some(12.0));

        assert_eq!(
            buf.get(0, 0).map(|c| c.content),
            Some(CellContent::Char('🚀'))
        );
        assert_eq!(
            buf.get(2, 0).map(|c| c.content),
            Some(CellContent::Char('日'))
        );
        assert_ne!(
            buf.get(4, 0).map(|c| c.content),
            Some(CellContent::Char('本')),
            "wide CJK glyph must not overflow row width"
        );
        assert_ne!(
            buf.get(4, 0).map(|c| c.content),
            Some(CellContent::Char(char::REPLACEMENT_CHARACTER)),
            "fitted draw must never emit U+FFFD"
        );
        // Transparent background preserves underlying clear color.
        assert_eq!(buf.get(0, 0).map(|c| c.bg), Some(bg));
        // Ancestor opacity (0.5) blends white fg halfway toward bg.
        let fg = buf.get(0, 0).map_or(Rgba::TRANSPARENT, |c| c.fg);
        assert!(
            fg.r < 0.8 && fg.r > 0.2,
            "ancestor opacity must fade foreground, got {fg:?}"
        );
        // Reset clears the recorded first-draw timestamp so the next draw re-samples.
        node.reset();
        assert_eq!(node.runtime_ms(), None);
        clock.advance(Duration::from_millis(5));
        node.render(&mut buf, 0.0);
        assert_eq!(node.runtime_ms(), Some(17.0));
    }
}
