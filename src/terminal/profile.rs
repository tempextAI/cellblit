//! Bounded terminal graphics probe profile.
//!
//! Adds a typed, bounded probe result alongside the asynchronous query
//! architecture in `queries` and `capabilities`. It does
//! not displace [`Capabilities`](super::Capabilities) or [`ResponseScanner`](super::ResponseScanner): callers keep feeding
//! bytes through [`Terminal::feed_capability_input`](super::Terminal::feed_capability_input),
//! and replies update the profile automatically within an active
//! [`ActiveProbe`] window.
//!
//! ## Protocol limitation (no nonce)
//!
//! Terminal replies carry no request id, so the only signal available for
//! correlation is the reply's kind and whether it arrives inside the active
//! window. A late reply that arrives after [`ActiveProbe::deadline`] is not
//! attributed to the window even when its kind matches, because at that
//! point it might equally be a response to a later, unrelated query. The
//! existing [`ResponseScanner`](super::ResponseScanner) still consumes such late replies so they
//! cannot leak to the application as keystrokes — they simply do not
//! confirm a profile field.

#![forbid(unsafe_code)]

use std::time::Instant;

use crate::terminal::TerminalResponse;

// ============================================================
// Reported<T>
// ============================================================

/// `Unknown` until a probe reply within the active window supplies a value.
/// The library never infers a value from `TERM` or any other second-hand
/// signal.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Reported<T> {
    /// No value is on record: no reply arrived, or a duplicate reply
    /// cleared the field.
    #[default]
    Unknown,
    /// A value supplied by a correlated reply or set by the caller.
    Reported(T),
}

impl<T> Reported<T> {
    /// Returns a reference to the value, or `None` when it is `Unknown`.
    #[must_use]
    pub fn as_value(&self) -> Option<&T> {
        if let Self::Reported(v) = self {
            Some(v)
        } else {
            None
        }
    }
}

// ============================================================
// ProfileContext
// ============================================================

/// Where the data on a profile came from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProfileContext {
    /// Built by name via [`TerminalProfile::named`]; only the name and
    /// version the caller named explicitly are `Reported`.
    Named,
    /// Built to receive replies through [`TerminalProfile::apply_correlated`].
    #[default]
    Probed,
}

// ============================================================
// ActiveProbe
// ============================================================

/// Kinds of reply an [`ActiveProbe`] window can expect.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExpectedReply {
    /// An `XTVERSION` reply with a non-empty terminal name.
    TerminalVersion,
    /// A primary device attributes (`DA1`) reply; a `DA2` reply does not match.
    PrimaryDeviceAttributes,
    /// A text area size reply in pixels (`ESC [ 4 ; height ; width t`) with
    /// both dimensions above zero.
    PixelSize,
    /// An `XTSMGRAPHICS` color register reply (item 1) with status 0 and one
    /// non-zero value.
    ColorRegisters,
    /// An `XTSMGRAPHICS` sixel geometry reply (item 2) with status 0 and a
    /// non-zero width and height.
    MaxImageGeometry,
}

/// Result of [`ActiveProbe::correlate`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Correlation {
    /// First valid reply for this kind in the window; the caller populates
    /// the matching field.
    First(ExpectedReply),
    /// A second valid reply of an already-confirmed kind arrived; the kind
    /// is now ambiguous and the caller must clear the matching field.
    /// Subsequent duplicates keep the kind ambiguous and return `None`.
    Ambiguous(ExpectedReply),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum KindState {
    #[default]
    NotExpected,
    Pending,
    Confirmed,
    Ambiguous,
}

#[derive(Clone, Debug, Default)]
struct KindStates {
    terminal_version: KindState,
    primary_device_attributes: KindState,
    pixel_size: KindState,
    color_registers: KindState,
    max_image_geometry: KindState,
}

impl KindStates {
    fn slot(&mut self, kind: ExpectedReply) -> &mut KindState {
        match kind {
            ExpectedReply::TerminalVersion => &mut self.terminal_version,
            ExpectedReply::PrimaryDeviceAttributes => &mut self.primary_device_attributes,
            ExpectedReply::PixelSize => &mut self.pixel_size,
            ExpectedReply::ColorRegisters => &mut self.color_registers,
            ExpectedReply::MaxImageGeometry => &mut self.max_image_geometry,
        }
    }
}

/// Bounded correlation window.
///
/// Open with [`ActiveProbe::open`], feed parsed replies via
/// [`TerminalProfile::apply_correlated`] (or, when integrating with the real
/// [`Terminal`](super::Terminal), via
/// [`feed_capability_input`](super::Terminal::feed_capability_input)).
///
/// Conditions for a First correlation:
/// - the window is still open at `now`;
/// - the response is not [`TerminalResponse::Unknown`] or
///   [`TerminalResponse::SequenceTooLong`];
/// - the response payload is valid for the matched kind (non-empty
///   XTVERSION name, non-zero pixel dimensions, status-success XTSMGRAPHICS
///   with the right value count and non-zero values);
/// - the kind was expected and not yet seen.
///
/// A second valid reply for an already-confirmed kind marks that kind
/// ambiguous: [`Correlation::Ambiguous`] is returned, the profile field is
/// cleared to `Unknown`, and [`ActiveProbe::is_complete`] stays false for
/// that kind for the rest of the window.
#[derive(Clone, Debug)]
pub struct ActiveProbe {
    deadline: Instant,
    states: KindStates,
}

impl ActiveProbe {
    /// Opens a window that expects one reply of each kind in `kinds` until
    /// `deadline`. Kinds not listed never correlate, and a kind listed twice
    /// is expected once.
    #[must_use]
    pub fn open(kinds: &[ExpectedReply], deadline: Instant) -> Self {
        let mut states = KindStates::default();
        for kind in kinds {
            *states.slot(*kind) = KindState::Pending;
        }
        Self { deadline, states }
    }

    /// Returns the instant at which the window closes.
    #[must_use]
    pub fn deadline(&self) -> Instant {
        self.deadline
    }

    /// Returns `true` while `now` is before the deadline; the window is
    /// closed at the deadline instant itself.
    #[must_use]
    pub fn is_open(&self, now: Instant) -> bool {
        now < self.deadline
    }

    /// Returns `true` when every expected kind has exactly one valid reply.
    /// A pending or ambiguous kind keeps it `false`; the deadline does not
    /// affect it, and a window opened with no kinds is complete.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        let s = &self.states;
        [
            s.terminal_version,
            s.primary_device_attributes,
            s.pixel_size,
            s.color_registers,
            s.max_image_geometry,
        ]
        .iter()
        .all(|k| matches!(k, KindState::NotExpected | KindState::Confirmed))
    }

    /// Validate, then mutate state. Validation happens entirely in the match
    /// arms before any state field is touched, so a malformed or invalid
    /// payload never marks a kind received.
    #[must_use]
    pub fn correlate(&mut self, response: &TerminalResponse, now: Instant) -> Option<Correlation> {
        if !self.is_open(now)
            || matches!(
                response,
                TerminalResponse::Unknown(_) | TerminalResponse::SequenceTooLong
            )
        {
            return None;
        }
        let kind = valid_kind(response)?;
        match *self.states.slot(kind) {
            KindState::NotExpected | KindState::Ambiguous => None,
            KindState::Pending => {
                *self.states.slot(kind) = KindState::Confirmed;
                Some(Correlation::First(kind))
            }
            KindState::Confirmed => {
                *self.states.slot(kind) = KindState::Ambiguous;
                Some(Correlation::Ambiguous(kind))
            }
        }
    }
}

/// Map a parsed response to its expected kind, but only if the payload is
/// valid for that kind. Anything else returns `None` and the caller never
/// mutates state.
fn valid_kind(response: &TerminalResponse) -> Option<ExpectedReply> {
    match response {
        TerminalResponse::XtVersion { name, .. } if !name.is_empty() => {
            Some(ExpectedReply::TerminalVersion)
        }
        TerminalResponse::DeviceAttributes { primary: true, .. } => {
            Some(ExpectedReply::PrimaryDeviceAttributes)
        }
        TerminalResponse::PixelSize { width, height } if *width > 0 && *height > 0 => {
            Some(ExpectedReply::PixelSize)
        }
        TerminalResponse::GraphicsAttributes {
            item: 1,
            status: 0,
            values,
        } if values.len() == 1 && values[0] > 0 => Some(ExpectedReply::ColorRegisters),
        TerminalResponse::GraphicsAttributes {
            item: 2,
            status: 0,
            values,
        } if values.len() >= 2 && values[0] > 0 && values[1] > 0 => {
            Some(ExpectedReply::MaxImageGeometry)
        }
        _ => None,
    }
}

// ============================================================
// TerminalProfile
// ============================================================

/// Bounded terminal graphics probe result. Every field is [`Reported<T>`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TerminalProfile {
    /// Terminal name: the `XTVERSION` text before the first space, or the
    /// first word of the name given to [`TerminalProfile::named`].
    pub terminal_name: Reported<String>,
    /// Terminal version: the text after the first space, or an empty string
    /// when the name has no space.
    pub terminal_version: Reported<String>,
    /// Width of the text grid in cells, set by the renderer through
    /// [`TerminalProfile::set_text_cell_geometry`] and never from a reply.
    pub text_columns: Reported<u16>,
    /// Height of the text grid in cells, set by the renderer through
    /// [`TerminalProfile::set_text_cell_geometry`] and never from a reply.
    pub text_rows: Reported<u16>,
    /// Width of the text area in pixels from the pixel size reply; cleared to
    /// `Unknown` when the cell grid changes size.
    pub pixel_width: Reported<u32>,
    /// Height of the text area in pixels from the pixel size reply; cleared
    /// to `Unknown` when the cell grid changes size.
    pub pixel_height: Reported<u32>,
    /// `true` when the `DA1` reply lists parameter 4 (sixel graphics) and
    /// `false` when a `DA1` reply arrived without it.
    pub sixel_supported: Reported<bool>,
    /// Number of sixel color registers from the `XTSMGRAPHICS` item 1 reply.
    pub color_registers: Reported<u32>,
    /// Largest sixel image as `(width, height)` in pixels from the
    /// `XTSMGRAPHICS` item 2 reply.
    pub max_image_geometry: Reported<(u32, u32)>,
    /// How the profile was built; the default is [`ProfileContext::Probed`].
    pub context: ProfileContext,
}

impl TerminalProfile {
    /// Returns a profile with every field `Unknown` and the context
    /// [`ProfileContext::Probed`]; this equals `TerminalProfile::default()`.
    #[must_use]
    pub fn unknown() -> Self {
        Self {
            context: ProfileContext::Probed,
            ..Self::default()
        }
    }

    /// Build a profile by name. Only the name and version the name proves
    /// become `Reported`; every other field stays `Unknown`. Names are
    /// evidence labels only, never inferred capability.
    #[must_use]
    pub fn named(name: &str) -> Self {
        let (program, version) = name.split_once(' ').unwrap_or((name, ""));
        Self {
            terminal_name: Reported::Reported(program.to_string()),
            terminal_version: Reported::Reported(version.to_string()),
            context: ProfileContext::Named,
            ..Self::default()
        }
    }

    /// Apply a probe reply, correlating it against `probe` at instant `now`.
    /// A first valid hit populates the matching field; a duplicate of an
    /// already-confirmed kind clears the field and marks the kind ambiguous;
    /// anything else (window closed, kind not expected, kind already
    /// ambiguous, payload invalid) is a no-op.
    pub fn apply_correlated(
        &mut self,
        response: &TerminalResponse,
        probe: &mut ActiveProbe,
        now: Instant,
    ) {
        match probe.correlate(response, now) {
            Some(Correlation::First(kind)) => self.populate(kind, response),
            Some(Correlation::Ambiguous(kind)) => self.clear_kind(kind),
            None => {}
        }
    }

    fn populate(&mut self, kind: ExpectedReply, response: &TerminalResponse) {
        match (kind, response) {
            (ExpectedReply::TerminalVersion, TerminalResponse::XtVersion { name, version }) => {
                self.terminal_name = Reported::Reported(name.clone());
                self.terminal_version = Reported::Reported(version.clone());
            }
            (
                ExpectedReply::PrimaryDeviceAttributes,
                TerminalResponse::DeviceAttributes { params, .. },
            ) => {
                self.sixel_supported = Reported::Reported(params.contains(&4));
            }
            (ExpectedReply::PixelSize, TerminalResponse::PixelSize { width, height }) => {
                self.pixel_width = Reported::Reported(u32::from(*width));
                self.pixel_height = Reported::Reported(u32::from(*height));
            }
            (
                ExpectedReply::ColorRegisters,
                TerminalResponse::GraphicsAttributes { values, .. },
            ) => {
                self.color_registers = Reported::Reported(values[0]);
            }
            (
                ExpectedReply::MaxImageGeometry,
                TerminalResponse::GraphicsAttributes { values, .. },
            ) => {
                self.max_image_geometry = Reported::Reported((values[0], values[1]));
            }
            _ => {}
        }
    }

    fn clear_kind(&mut self, kind: ExpectedReply) {
        match kind {
            ExpectedReply::TerminalVersion => {
                self.terminal_name = Reported::Unknown;
                self.terminal_version = Reported::Unknown;
            }
            ExpectedReply::PrimaryDeviceAttributes => {
                self.sixel_supported = Reported::Unknown;
            }
            ExpectedReply::PixelSize => {
                self.pixel_width = Reported::Unknown;
                self.pixel_height = Reported::Unknown;
            }
            ExpectedReply::ColorRegisters => self.color_registers = Reported::Unknown,
            ExpectedReply::MaxImageGeometry => self.max_image_geometry = Reported::Unknown,
        }
    }

    /// Update the text cell grid. Call from renderer construction/resize.
    /// A change in `(columns, rows)`, including the first assignment,
    /// clears the pixel size; a same-size re-assignment keeps any pixel
    /// reply already on record.
    pub fn set_text_cell_geometry(&mut self, columns: u16, rows: u16) {
        let unchanged = matches!(
            (self.text_columns.as_value(), self.text_rows.as_value()),
            (Some(&c), Some(&r)) if c == columns && r == rows
        );
        self.text_columns = Reported::Reported(columns);
        self.text_rows = Reported::Reported(rows);
        if !unchanged {
            self.pixel_width = Reported::Unknown;
            self.pixel_height = Reported::Unknown;
        }
    }

    /// Exact per-cell pixel size, only when `pixel_w % cols == 0` and
    /// `pixel_h % rows == 0`. Never floors: callers needing placement must
    /// use [`Self::cell_occupancy`], which computes directly and does not
    /// round the cell size first.
    #[must_use]
    pub fn cell_pixel_size(&self) -> Option<(u32, u32)> {
        let cols = u32::from(*self.text_columns.as_value()?);
        let rows = u32::from(*self.text_rows.as_value()?);
        let pixel_w = *self.pixel_width.as_value()?;
        let pixel_h = *self.pixel_height.as_value()?;
        if cols == 0 || rows == 0 || pixel_w == 0 || pixel_h == 0 {
            return None;
        }
        if pixel_w % cols != 0 || pixel_h % rows != 0 {
            return None;
        }
        Some((pixel_w / cols, pixel_h / rows))
    }

    /// Deterministic terminal cell occupancy for an image of the given
    /// raster dimensions at the given [`ImageScale`]. Computes directly as
    /// `ceil(raster_px * scale_num * text_cells / terminal_px)` per axis
    /// using checked integer arithmetic throughout — no floating point, no
    /// intermediate per-cell floor.
    ///
    /// Scroll does not enter this calculation: scrolling the application's
    /// view of the terminal never changes the reported pixel or cell
    /// geometry, so the occupancy of an image placed at a fixed anchor is
    /// invariant under scroll. The caller's scroll offset is never an input.
    pub fn cell_occupancy(
        &self,
        raster_width: u32,
        raster_height: u32,
        scale: ImageScale,
    ) -> Result<Occupancy, OccupancyError> {
        if raster_width == 0 || raster_height == 0 {
            return Err(OccupancyError::ZeroDimension);
        }
        let cols = u32::from(
            *self
                .text_columns
                .as_value()
                .ok_or(OccupancyError::CellGeometryUnknown)?,
        );
        let rows = u32::from(
            *self
                .text_rows
                .as_value()
                .ok_or(OccupancyError::CellGeometryUnknown)?,
        );
        let pixel_w = *self
            .pixel_width
            .as_value()
            .ok_or(OccupancyError::PixelGeometryUnknown)?;
        let pixel_h = *self
            .pixel_height
            .as_value()
            .ok_or(OccupancyError::PixelGeometryUnknown)?;
        if cols == 0 || rows == 0 || pixel_w == 0 || pixel_h == 0 {
            return Err(OccupancyError::DegenerateGeometry);
        }
        let scale_num = scale.numerator();
        let product_w = raster_width
            .checked_mul(scale_num)
            .ok_or(OccupancyError::Overflow)?
            .checked_mul(cols)
            .ok_or(OccupancyError::Overflow)?;
        let product_h = raster_height
            .checked_mul(scale_num)
            .ok_or(OccupancyError::Overflow)?
            .checked_mul(rows)
            .ok_or(OccupancyError::Overflow)?;
        let cells_wide = product_w.div_ceil(pixel_w);
        let cells_tall = product_h.div_ceil(pixel_h);
        // Declared bound: total cell count must fit in u32.
        let _total = cells_wide
            .checked_mul(cells_tall)
            .ok_or(OccupancyError::Overflow)?;
        Ok(Occupancy {
            cells_wide,
            cells_tall,
        })
    }
}

// ============================================================
// ImageScale / Occupancy / OccupancyError
// ============================================================

/// Device-pixel scale. `Scale1x` keeps the raster at native size; `Scale2x`
/// doubles each axis (a 50x60 raster occupies the cells of a 100x120 image).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageScale {
    /// Native size: one raster pixel per terminal pixel.
    Scale1x,
    /// Double size: each raster axis counts as twice its pixel length.
    Scale2x,
}

impl ImageScale {
    /// Returns the factor that multiplies each raster axis: 1 for `Scale1x`
    /// and 2 for `Scale2x`.
    #[must_use]
    pub fn numerator(self) -> u32 {
        match self {
            Self::Scale1x => 1,
            Self::Scale2x => 2,
        }
    }
}

/// Terminal cell occupancy returned by [`TerminalProfile::cell_occupancy`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Occupancy {
    /// Columns the image covers, rounded up; at least 1 and not limited to
    /// the terminal width.
    pub cells_wide: u32,
    /// Rows the image covers, rounded up; at least 1 and not limited to the
    /// terminal height.
    pub cells_tall: u32,
}

/// Reason [`TerminalProfile::cell_occupancy`] cannot compute an occupancy.
///
/// The checks run in this order: `ZeroDimension`, `CellGeometryUnknown`,
/// `PixelGeometryUnknown`, `DegenerateGeometry`, `Overflow`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OccupancyError {
    /// `pixel_width` or `pixel_height` is `Unknown`.
    PixelGeometryUnknown,
    /// `text_columns` or `text_rows` is `Unknown`.
    CellGeometryUnknown,
    /// The reported cell grid or pixel geometry has a zero in it. Distinct
    /// from `*Unknown` (no reply arrived) and from `ZeroDimension` (the
    /// caller supplied a zero raster size): this is a degenerate reply that
    /// the parser accepted but which cannot underpin any placement.
    DegenerateGeometry,
    /// The caller passed a raster width or height of zero.
    ZeroDimension,
    /// An intermediate product or the total cell count does not fit in `u32`.
    Overflow,
}

#[cfg(test)]
#[path = "profile_tests.rs"]
mod tests;
