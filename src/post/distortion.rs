//! A glitch effect that shifts, flips, and recolours random rows.
//!
//! Upstream parity: `DistortionEffect` and its `ActiveGlitch` record at
//! `post/effects.ts:23-262` of `@opentui/core` 0.5.14 (the file is the same
//! at upstream head `32d67005`). [`DistortionEffect::apply`] makes the same
//! random calls in the same order as upstream `apply`
//! (`post/effects.ts:53-261`), so a seeded source gives the same cells and
//! the same number of calls per frame.
//!
//! Written differences from upstream:
//!
//! - The random source is a closure passed to each
//!   [`apply`](DistortionEffect::apply) call. Upstream calls `Math.random`.
//! - A shift wraps inside the row with `rem_euclid`, so each row stays a
//!   reordering of its own cells, also when the shift is wider than the row.
//!   Upstream reads outside the row in that case: the cell gets character 0
//!   or colours from the end of the arrays.
//! - A shift or a flip moves whole [`Cell`] values: content, colours,
//!   attributes with the link id, and the extended style. Upstream copies the
//!   attributes through a `Uint8Array` and keeps only their low 8 bits.
//! - One burst rolls at most `MAX_GLITCH_ROLLS` (4,096) lines. Upstream has
//!   no bound.
//!
//! The random source should return values in `0.0..1.0`, as `Math.random`
//! does. For other values `apply` still stays inside the buffer and every
//! loop stays bounded, but the result can differ from upstream's. A row roll
//! that is not a number is skipped; upstream's bounds test lets it through,
//! so its colour glitch makes random calls that write nothing, and its shift
//! or flip overwrites the colours of the buffer's first cell. A colour run
//! that starts before column 0 starts at column 0; upstream paints the end of
//! the row above with the first calls.
//!
//! A wide character and its continuation cell move as two separate cells, as
//! upstream's do. The effect ignores the scissor and opacity stacks, as
//! upstream does.

use std::ops::Range;

use crate::buffer::OptimizedBuffer;
use crate::cell::{Cell, CellColorIntent};
use crate::color::Rgba;

use super::effects::store_channel;

/// The most glitch lines one burst rolls. Upstream has no bound.
const MAX_GLITCH_ROLLS: usize = 4096;

/// The row stored for a roll that names no row. It is at least the height of
/// every buffer, so `apply` skips it as upstream skips `y >= height`.
const NO_ROW: u32 = u32::MAX;

/// What a glitch does to its row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GlitchKind {
    /// Rotate the row by the glitch's amount of columns.
    Shift,
    /// Reverse the row.
    Flip,
    /// Paint random colours on a run of the row.
    Color,
}

/// One glitch line of the current burst.
///
/// Upstream parity: `ActiveGlitch` (`post/effects.ts:23-27`).
#[derive(Debug, Clone, Copy)]
struct ActiveGlitch {
    /// The row. A roll below 0, at or above `u32::MAX`, or not a number is
    /// stored as [`NO_ROW`].
    y: u32,
    /// What the glitch does.
    kind: GlitchKind,
    /// The shift in columns, positive to the right. 0 for a flip or a colour
    /// glitch.
    amount: i64,
}

/// A glitch effect: short bursts that shift, flip, or recolour random rows.
///
/// Upstream parity: `DistortionEffect` (`post/effects.ts:29`). The seven
/// parameters are public fields, as upstream's are. Times are in seconds, the
/// unit of `delta_time`. Upstream's constructor copies an options object onto
/// the defaults; in Rust, start from [`DistortionEffect::default`] and set the
/// fields.
#[derive(Debug, Clone)]
pub struct DistortionEffect {
    /// The chance per second that a burst starts while no glitch is active.
    /// Each such frame rolls once against `glitch_chance_per_second *
    /// delta_time`. Upstream default 0.5.
    pub glitch_chance_per_second: f64,
    /// The most lines one burst rolls: a burst rolls `1 + floor(random() *
    /// max_glitch_lines)` lines, at most 4,096. Upstream default 3.
    pub max_glitch_lines: f64,
    /// The shortest burst, in seconds. Upstream default 0.05.
    pub min_glitch_duration: f64,
    /// The longest burst, in seconds. Upstream default 0.2.
    pub max_glitch_duration: f64,
    /// The largest shift, in columns. A shift is
    /// `floor((random() - 0.5) * 2 * max_shift_amount)` columns. Upstream
    /// default 10.
    pub max_shift_amount: f64,
    /// The share of the glitches that are not colour glitches that shift; the
    /// rest flip. Upstream default 0.6.
    pub shift_flip_ratio: f64,
    /// The chance that a glitch line is a colour glitch. Upstream default 0.2.
    pub color_glitch_chance: f64,
    /// Seconds since the current burst started.
    last_glitch_time: f64,
    /// The length of the current burst, in seconds.
    glitch_duration: f64,
    /// The glitch lines of the current burst, in roll order. At most
    /// `MAX_GLITCH_ROLLS` long, because a burst starts only when the list is
    /// empty and pushes at most one line per roll.
    active_glitches: Vec<ActiveGlitch>,
}

impl Default for DistortionEffect {
    /// The upstream defaults: glitch chance 0.5 per second, at most 3 lines,
    /// bursts of 0.05 to 0.2 seconds, shifts of up to 10 columns, shift ratio
    /// 0.6, and colour glitch chance 0.2. No burst is active.
    fn default() -> Self {
        Self {
            glitch_chance_per_second: 0.5,
            max_glitch_lines: 3.0,
            min_glitch_duration: 0.05,
            max_glitch_duration: 0.2,
            max_shift_amount: 10.0,
            shift_flip_ratio: 0.6,
            color_glitch_chance: 0.2,
            last_glitch_time: 0.0,
            glitch_duration: 0.0,
            active_glitches: Vec::new(),
        }
    }
}

impl DistortionEffect {
    /// Advance the effect by `delta_time` seconds and apply the active
    /// glitches to `buffer`.
    ///
    /// Upstream parity: `DistortionEffect.apply(buffer, deltaTime)`
    /// (`post/effects.ts:53-261`). A burst ends when its duration is over.
    /// While no glitch is active, each frame makes one random call for the
    /// chance to start a burst, also when `delta_time` is 0; while a glitch
    /// lasts, it makes none. `random` stands in for `Math.random` and is
    /// called in upstream's order.
    pub fn apply<R: FnMut() -> f64>(
        &mut self,
        buffer: &mut OptimizedBuffer,
        delta_time: f64,
        mut random: R,
    ) {
        let height = buffer.height();
        self.last_glitch_time += delta_time;

        if !self.active_glitches.is_empty() && self.last_glitch_time >= self.glitch_duration {
            self.active_glitches.clear();
            self.glitch_duration = 0.0;
        }

        // `&&` skips the chance roll while a glitch lasts, as upstream's does.
        if self.active_glitches.is_empty() && random() < self.glitch_chance_per_second * delta_time
        {
            self.start_burst(height, &mut random);
        }

        // One row copy serves every shift and flip of the frame. It holds at
        // most one row of cells.
        let mut row: Vec<Cell> = Vec::new();
        for glitch in &self.active_glitches {
            // Upstream: `if (y < 0 || y >= height) continue`. A negative roll
            // is stored as `NO_ROW`, so one test covers both.
            if glitch.y >= height {
                continue;
            }
            match glitch.kind {
                GlitchKind::Shift => shift_row(buffer, glitch.y, glitch.amount, &mut row),
                GlitchKind::Flip => flip_row(buffer, glitch.y, &mut row),
                GlitchKind::Color => color_row(buffer, glitch.y, &mut random),
            }
        }
    }

    /// Start a burst: roll its duration and its glitch lines.
    ///
    /// Upstream parity: `post/effects.ts:69-98`. Each line rolls its row, its
    /// kind and, for a shift, its amount before the duplicate test, so a line
    /// on a row that already has a glitch still makes its calls.
    fn start_burst<R: FnMut() -> f64>(&mut self, height: u32, random: &mut R) {
        self.last_glitch_time = 0.0;
        self.glitch_duration = self.min_glitch_duration
            + random() * (self.max_glitch_duration - self.min_glitch_duration);
        let line_count = 1.0 + (random() * self.max_glitch_lines).floor();
        let rows = f64::from(height);

        for _ in 0..roll_count(line_count) {
            let y = glitch_row((random() * rows).floor());
            let (kind, amount) = self.roll_kind(random);
            // Avoid glitching the same line twice in one burst.
            if !self.active_glitches.iter().any(|glitch| glitch.y == y) {
                self.active_glitches.push(ActiveGlitch { y, kind, amount });
            }
        }
        debug_assert!(self.active_glitches.len() <= MAX_GLITCH_ROLLS);
    }

    /// Roll the kind of one glitch line and, for a shift, its amount.
    ///
    /// Upstream parity: `post/effects.ts:79-91`.
    fn roll_kind<R: FnMut() -> f64>(&self, random: &mut R) -> (GlitchKind, i64) {
        let type_roll = random();
        if type_roll < self.color_glitch_chance {
            return (GlitchKind::Color, 0);
        }
        // Split the remaining chance between shift and flip.
        let shift_roll = (type_roll - self.color_glitch_chance) / (1.0 - self.color_glitch_chance);
        if shift_roll < self.shift_flip_ratio {
            let amount = ((random() - 0.5) * 2.0 * self.max_shift_amount).floor();
            // `as` saturates a huge amount and turns NaN into 0; the shift
            // wraps inside the row either way.
            (GlitchKind::Shift, amount as i64)
        } else {
            (GlitchKind::Flip, 0)
        }
    }
}

/// The number of passes of upstream's `for (let i = 0; i < count; i++)`,
/// at most [`MAX_GLITCH_ROLLS`]. NaN and counts at or below 0 give none.
fn roll_count(count: f64) -> usize {
    if count > 0.0 {
        count.ceil().min(MAX_GLITCH_ROLLS as f64) as usize
    } else {
        0
    }
}

/// The row a `Math.floor` row roll names. A roll at or above 0 converts with
/// saturation, so a roll past `u32::MAX` becomes [`NO_ROW`]; a negative roll
/// or NaN is [`NO_ROW`] and never indexes a row.
fn glitch_row(roll: f64) -> u32 {
    if roll >= 0.0 { roll as u32 } else { NO_ROW }
}

/// JavaScript `Math.min` of two values: NaN when either value is NaN.
fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}

/// Copy row `y` of `buffer` into `row`, one cell per column.
fn copy_row(buffer: &OptimizedBuffer, y: u32, row: &mut Vec<Cell>) {
    row.clear();
    row.extend((0..buffer.width()).filter_map(|x| buffer.get(x, y).copied()));
}

/// Write the copied cell at `source` to column `x` of row `y`.
///
/// The shift and the flip only reorder a row: each cell, and so each pooled
/// grapheme id, appears in the row as often as before, so the grapheme pool's
/// reference counts stay correct. The write goes through `get_mut`, which
/// leaves the pool alone; `set` would take and release references.
fn move_cell(buffer: &mut OptimizedBuffer, x: u32, y: u32, row: &[Cell], source: usize) {
    if let (Some(cell), Some(target)) = (row.get(source), buffer.get_mut(x, y)) {
        *target = *cell;
    }
}

/// Rotate row `y` by `amount` columns, wrapping inside the row.
///
/// Upstream parity: the shift branch at `post/effects.ts:136-150`, with
/// `srcX = (x - shift + width) % width`. The Rust form first reduces the
/// amount with `rem_euclid`, so the sum cannot overflow and the source column
/// is always inside the row. For a shift no wider than the row the result is
/// upstream's.
fn shift_row(buffer: &mut OptimizedBuffer, y: u32, amount: i64, row: &mut Vec<Cell>) {
    let width = buffer.width();
    if width == 0 {
        return;
    }
    copy_row(buffer, y, row);
    let span = i64::from(width);
    let shift = amount.rem_euclid(span);
    for x in 0..width {
        let source = (i64::from(x) - shift + span).rem_euclid(span);
        move_cell(buffer, x, y, row, source as usize);
    }
}

/// Reverse row `y`.
///
/// Upstream parity: the flip branch at `post/effects.ts:151-167`, with
/// `srcX = width - 1 - x`.
fn flip_row(buffer: &mut OptimizedBuffer, y: u32, row: &mut Vec<Cell>) {
    let width = buffer.width();
    copy_row(buffer, y, row);
    for x in 0..width {
        move_cell(buffer, x, y, row, (width - 1 - x) as usize);
    }
}

/// Paint random colours on a run of row `y`.
///
/// Upstream parity: the colour branch at `post/effects.ts:168-258`. The run
/// starts at `floor(random() * width)` and is `floor(random() * rest) + 1`
/// cells long, where `rest` is the rest of the row; one run in five is
/// instead `floor(random() * (width / 4)) + 1` cells long. Each cell of the
/// run rolls its own colours.
fn color_row<R: FnMut() -> f64>(buffer: &mut OptimizedBuffer, y: u32, random: &mut R) {
    let width = buffer.width();
    let columns = f64::from(width);
    let glitch_start = (random() * columns).floor();
    // Make the run at least one cell long, up to the rest of the row.
    let max_possible_length = columns - glitch_start;
    let long_length = (random() * max_possible_length).floor() + 1.0;
    // A 20% chance of a shorter, more intense run.
    let glitch_length = if random() < 0.2 {
        (random() * (columns / 4.0)).floor() + 1.0
    } else {
        long_length
    };
    let glitch_end = glitch_start + js_min(glitch_length, max_possible_length);

    for x in column_span(glitch_start, glitch_end, width) {
        let (fg, bg) = glitch_colors(random);
        if let Some(cell) = buffer.get_mut(x, y) {
            cell.fg = with_rgb(cell.fg, fg);
            cell.fg_intent = CellColorIntent::Rgba;
            cell.bg = with_rgb(cell.bg, bg);
            cell.bg_intent = CellColorIntent::Rgba;
        }
    }
}

/// The columns inside the row that upstream's colour loop visits:
/// `for (x = start; x < end; x++) { if (x >= width) break }`. A run that
/// starts before column 0 starts at column 0. The range is never longer than
/// the row.
fn column_span(start: f64, end: f64, width: u32) -> Range<u32> {
    // A start that is not finite, or an end that is NaN, never enters
    // upstream's loop.
    if !start.is_finite() || end.is_nan() {
        return 0..0;
    }
    let last = f64::from(width);
    let first = start.clamp(0.0, last);
    let stop = end.clamp(first, last);
    (first as u32)..(stop as u32)
}

/// Roll the foreground and background of one colour-glitch cell.
///
/// Upstream parity: `post/effects.ts:189-254`. Rust evaluates the elements of
/// an array expression from left to right, so each array below makes its
/// calls in upstream's red, green, blue order.
fn glitch_colors<R: FnMut() -> f64>(random: &mut R) -> ([f64; 3], [f64; 3]) {
    let color_mode = random();
    if color_mode < 0.33 {
        // Pure random.
        let fg = [random(), random(), random()];
        let bg = [random(), random(), random()];
        (fg, bg)
    } else if color_mode < 0.66 {
        let fg = emphasis_color(random);
        // The background is the inverse of the foreground or a darker shade
        // of it.
        let bg = if random() < 0.5 {
            fg.map(|channel| 1.0 - channel)
        } else {
            [
                fg[0] * (random() * 0.5 + 0.2),
                fg[1] * (random() * 0.5 + 0.2),
                fg[2] * (random() * 0.5 + 0.2),
            ]
        };
        (fg, bg)
    } else {
        // Inverted or high contrast.
        let fg = [on_off(random()), on_off(random()), on_off(random())];
        (fg, fg.map(|channel| 1.0 - channel))
    }
}

/// A foreground with one channel emphasised, or a bright glitch colour.
///
/// Upstream parity: `post/effects.ts:200-234`.
fn emphasis_color<R: FnMut() -> f64>(random: &mut R) -> [f64; 3] {
    let emphasis = random();
    if emphasis < 0.25 {
        [random(), 0.0, 0.0]
    } else if emphasis < 0.5 {
        [0.0, random(), 0.0]
    } else if emphasis < 0.75 {
        [0.0, 0.0, random()]
    } else {
        let glitch_color_roll = random();
        if glitch_color_roll < 0.33 {
            [1.0, 0.0, 1.0] // Magenta
        } else if glitch_color_roll < 0.66 {
            [0.0, 1.0, 1.0] // Cyan
        } else {
            [1.0, 1.0, 0.0] // Yellow
        }
    }
}

/// Upstream's `Math.random() > 0.5 ? 1 : 0`.
fn on_off(roll: f64) -> f64 {
    if roll > 0.5 { 1.0 } else { 0.0 }
}

/// Upstream `setRgb`: store three channels as 8-bit values and keep alpha.
fn with_rgb(color: Rgba, [r, g, b]: [f64; 3]) -> Rgba {
    Rgba::new(
        store_channel(r),
        store_channel(g),
        store_channel(b),
        color.a,
    )
}
