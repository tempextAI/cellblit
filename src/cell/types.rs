use super::{Ansi16Color, CellColorIntent};
use crate::color::{Rgba, ThemedColor};
use crate::style::{ExtendedStyle, Style, TextAttributes};
use std::borrow::Cow;

/// Track the contributing plane using the same branches as `Rgba::blend_over`.
/// A computed mixture uses RGBA even when its channels equal a palette colour.
pub fn blend_color_intent(
    source: Rgba,
    source_intent: CellColorIntent,
    destination: Rgba,
    destination_intent: CellColorIntent,
) -> CellColorIntent {
    if source.a >= 1.0 {
        source_intent
    } else if source.a <= 0.0 {
        destination_intent
    } else if destination.a <= 0.0 {
        source_intent
    } else {
        CellColorIntent::Rgba
    }
}

/// The intent of a background colour that becomes a foreground colour.
///
/// Named and indexed colours mean the same palette entry on either plane.
/// A terminal's default background is not its default foreground, so that
/// intent becomes the plain RGBA fallback.
fn background_intent_as_foreground(intent: CellColorIntent) -> CellColorIntent {
    match intent {
        CellColorIntent::Default => CellColorIntent::Rgba,
        other => other,
    }
}

/// Encoded grapheme reference with cached display width.
///
/// Graphemes (multi-codepoint characters like emoji and ZWJ sequences) are stored
/// in a pool and referenced by ID. The ID encodes both the pool slot and the
/// display width to avoid lookups on the hot path.
///
/// # Encoding (per Zig spec)
///
/// ```text
/// [31: reserved][30-24: width (7 bits)][23-0: pool ID (24 bits)]
/// ```
///
/// - **Bits 0-23**: Pool slot ID (~16M possible slots)
/// - **Bits 24-30**: Cached display width (0-127, typically 1-2)
/// - **Bit 31**: Reserved (always 0)
///
/// # Performance
///
/// `GraphemeId` is `Copy`, enabling zero-allocation cell operations.
/// Display width is cached in the ID, avoiding pool lookups during rendering.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct GraphemeId(u32);

impl GraphemeId {
    const GLOBAL_FLAG: u32 = 1 << 31;
    const WIDTH_SHIFT: u32 = 24;
    const WIDTH_MASK: u32 = 0x7F << Self::WIDTH_SHIFT;
    const ID_MASK: u32 = 0x00FF_FFFF;

    /// Maximum width value that can be stored (7 bits = 127).
    pub const MAX_WIDTH: u8 = 127;

    /// Create a new grapheme ID with cached width.
    ///
    /// # Arguments
    ///
    /// * `pool_id` - The pool slot index (must be <= 0x00FF_FFFF)
    /// * `width` - Display width to cache (saturates to 127 if larger)
    #[must_use]
    pub const fn new(pool_id: u32, width: u8) -> Self {
        // Saturate width to 127 to prevent silent truncation
        // (only 7 bits available in the encoding)
        let safe_width = if width > Self::MAX_WIDTH {
            Self::MAX_WIDTH
        } else {
            width
        };
        Self((pool_id & Self::ID_MASK) | ((safe_width as u32) << Self::WIDTH_SHIFT))
    }

    /// Create an invalid/placeholder grapheme ID.
    ///
    /// Used for testing or when the pool is not yet available.
    #[must_use]
    pub const fn placeholder(width: u8) -> Self {
        Self::new(0, width)
    }

    /// Create a grapheme ID backed by the process-global default grapheme pool.
    #[must_use]
    pub const fn global(pool_id: u32, width: u8) -> Self {
        Self(Self::new(pool_id, width).raw() | Self::GLOBAL_FLAG)
    }

    /// Get the pool slot ID.
    #[must_use]
    pub const fn pool_id(self) -> u32 {
        self.0 & Self::ID_MASK
    }

    /// Get the cached display width.
    #[must_use]
    pub const fn width(self) -> usize {
        ((self.0 & Self::WIDTH_MASK) >> Self::WIDTH_SHIFT) as usize
    }

    /// Get the raw encoded value.
    #[must_use]
    pub const fn raw(self) -> u32 {
        self.0
    }

    /// Whether this ID resolves via the process-global default grapheme pool.
    #[must_use]
    pub const fn is_global(self) -> bool {
        (self.0 & Self::GLOBAL_FLAG) != 0
    }

    /// Whether this ID is an unresolved placeholder.
    #[must_use]
    pub const fn is_placeholder(self) -> bool {
        !self.is_global() && self.pool_id() == 0
    }

    /// Create from raw encoded value.
    #[must_use]
    pub const fn from_raw(raw: u32) -> Self {
        Self(raw)
    }
}

/// Content of a terminal cell.
///
/// Represents what is displayed in a single cell position. Most cells contain
/// either a simple character or are empty. Wide characters and emoji use
/// grapheme clusters and leave continuation markers in following cells.
///
/// # Grapheme Pool Integration
///
/// Multi-codepoint graphemes (emoji, ZWJ sequences) are stored in a [`crate::GraphemePool`]
/// and referenced by [`GraphemeId`]. The actual string data is resolved via the pool
/// during rendering. This enables `Copy` semantics for cells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CellContent {
    /// Simple ASCII or single-codepoint character (display width 1-2).
    Char(char),
    /// Reference to a grapheme cluster in the pool.
    ///
    /// The `GraphemeId` contains both the pool slot ID and cached display width.
    /// To get the actual string, resolve via `GraphemePool::get(id)`.
    Grapheme(GraphemeId),
    /// Empty/cleared cell.
    #[default]
    Empty,
    /// Continuation of a wide character from the previous cell.
    Continuation,
}

impl CellContent {
    /// Get the display width of this content.
    ///
    /// For graphemes, returns the cached width from the [`GraphemeId`].
    /// This avoids pool lookups on the hot rendering path.
    #[must_use]
    pub fn display_width(&self) -> usize {
        match self {
            Self::Char(c) => crate::unicode::display_width_char(*c),
            Self::Grapheme(id) => id.width(),
            Self::Empty => 1,
            Self::Continuation => 0,
        }
    }

    /// Check if this is a continuation cell.
    #[must_use]
    pub fn is_continuation(&self) -> bool {
        matches!(self, Self::Continuation)
    }

    /// Check if this is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        matches!(self, Self::Empty)
    }

    /// Whether this glyph shows through an empty overlay cell whose colour
    /// is translucent: any visible glyph. A space or an empty cell gives way
    /// to the overlay's blank, as upstream `blendCells` does
    /// (`buffer.zig:752-761` at `da5507e1`). Both halves of a wide glyph show
    /// through, unlike upstream, so the glyph stays whole and readable
    /// (`8721253`, after upstream PR #791).
    #[must_use]
    pub(crate) fn shows_through_overlay(self) -> bool {
        match self {
            Self::Char(c) => c != ' ',
            Self::Grapheme(_) | Self::Continuation => true,
            Self::Empty => false,
        }
    }

    /// Check if this is a grapheme reference.
    #[must_use]
    pub fn is_grapheme(&self) -> bool {
        matches!(self, Self::Grapheme(_))
    }

    /// Get the grapheme ID if this is a grapheme reference.
    #[must_use]
    pub fn grapheme_id(&self) -> Option<GraphemeId> {
        match self {
            Self::Grapheme(id) => Some(*id),
            _ => None,
        }
    }

    /// Get the character if this is a single char.
    #[must_use]
    pub fn as_char(&self) -> Option<char> {
        match self {
            Self::Char(c) => Some(*c),
            _ => None,
        }
    }

    /// Get the string representation for non-grapheme content.
    ///
    /// Returns `None` for [`CellContent::Grapheme`] - use the pool to resolve
    /// grapheme strings via [`GraphemeId::pool_id`].
    ///
    /// # Returns
    ///
    /// - `Char`: The character as a string
    /// - `Empty`: A space character
    /// - `Continuation`: Empty string
    /// - `Grapheme`: `None` (requires pool lookup)
    #[must_use]
    pub fn as_str_without_pool(&self) -> Option<Cow<'static, str>> {
        match self {
            Self::Char(c) => {
                let mut buf = [0u8; 4];
                Some(Cow::Owned(c.encode_utf8(&mut buf).to_owned()))
            }
            Self::Grapheme(_) => None, // Requires pool lookup
            Self::Empty => Some(Cow::Borrowed(" ")),
            Self::Continuation => Some(Cow::Borrowed("")),
        }
    }
}

/// A single terminal cell with content and styling.
///
/// Cells are the fundamental unit of terminal rendering. Each cell occupies
/// one column position and contains:
/// - Content: A character, grapheme cluster, or empty/continuation marker
/// - Foreground and background colors (with alpha for blending)
/// - Text attributes (bold, italic, etc.)
/// - Hyperlink ID packed into attributes for OSC 8 links
///
/// # Alpha Blending
///
/// Cells support alpha blending via [`Cell::blend_over`], which composites
/// one cell on top of another using Porter-Duff "over" compositing. This
/// enables transparent overlays and layered UI elements.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cell {
    /// The character or grapheme content.
    pub content: CellContent,
    /// Foreground color.
    pub fg: Rgba,
    /// Background color.
    pub bg: Rgba,
    /// Foreground terminal colour intent; defaults to resolved RGBA.
    pub fg_intent: CellColorIntent,
    /// Background terminal colour intent; independent of the foreground.
    pub bg_intent: CellColorIntent,
    /// Text rendering attributes (includes packed link ID).
    pub attributes: TextAttributes,
    /// Underline style, underline colour and overline, packed into one
    /// `u32`. [`ExtendedStyle::NONE`] renders exactly as a cell did before
    /// the field existed.
    pub ext: ExtendedStyle,
}

impl Cell {
    /// Create a new cell with a single character.
    #[must_use]
    pub fn new(ch: char, style: Style) -> Self {
        Self {
            content: CellContent::Char(ch),
            fg: style.fg.unwrap_or(Rgba::WHITE),
            bg: style.bg.unwrap_or(Rgba::TRANSPARENT),
            attributes: style.attributes,
            ext: ExtendedStyle::NONE,
            ..Self::default()
        }
    }

    /// Create a cell from a grapheme cluster string.
    ///
    /// For single-codepoint strings, creates a `Char` cell directly.
    /// For multi-codepoint graphemes, creates a placeholder `Grapheme` cell.
    ///
    /// **Note:** This creates a placeholder `GraphemeId` with the correct display
    /// width but pool_id 0. Use [`crate::GraphemePool::intern`] to get a real ID that
    /// can be resolved back to the string during rendering.
    #[must_use]
    pub fn from_grapheme(s: &str, style: Style) -> Self {
        let content = crate::unicode::sole_char(s).map_or_else(
            || {
                // Compute display width for the grapheme cluster
                let width = crate::unicode::display_width(s);
                // Create placeholder ID with correct width.
                // A width override can make `width` any `usize`; saturate it, as
                // `GraphemePool::intern` does, so 256 does not wrap to 0.
                // `GraphemeId` then caps it at `GraphemeId::MAX_WIDTH`.
                let cached = u8::try_from(width).unwrap_or(u8::MAX);
                CellContent::Grapheme(GraphemeId::placeholder(cached))
            },
            CellContent::Char,
        );

        Self {
            content,
            fg: style.fg.unwrap_or(Rgba::WHITE),
            bg: style.bg.unwrap_or(Rgba::TRANSPARENT),
            attributes: style.attributes,
            ext: ExtendedStyle::NONE,
            ..Self::default()
        }
    }

    /// Create a fully transparent cell.
    ///
    /// This is a true no-op for compositing: blending this cell over another cell
    /// leaves the background cell unchanged.
    ///
    /// Prefer this over `Cell::clear(Rgba::TRANSPARENT)` when you need a layer or
    /// buffer to start out fully transparent without unintentionally tinting the
    /// underlying foreground.
    #[must_use]
    pub fn transparent() -> Self {
        Self {
            content: CellContent::Empty,
            fg: Rgba::TRANSPARENT,
            bg: Rgba::TRANSPARENT,
            attributes: TextAttributes::empty(),
            ext: crate::style::ExtendedStyle::NONE,
            ..Self::default()
        }
    }

    /// Create a cleared/empty cell with the specified background.
    #[must_use]
    pub fn clear(bg: Rgba) -> Self {
        Self {
            content: CellContent::Empty,
            fg: Rgba::WHITE,
            bg,
            attributes: TextAttributes::empty(),
            ext: crate::style::ExtendedStyle::NONE,
            ..Self::default()
        }
    }

    /// Create the blank cell that `fill_rect` writes, with a foreground
    /// that contrasts with `bg` (see [`Cell::contrast_blank_fg`]).
    #[must_use]
    pub(crate) fn fill(bg: Rgba) -> Self {
        let mut cell = Self::clear(bg);
        cell.contrast_blank_fg();
        cell
    }

    /// Give a blank cell a foreground that contrasts with its background:
    /// black on a light background, white on a dark or fully transparent
    /// one. A cell with a glyph keeps its foreground. A terminal keeps a
    /// blank cell's foreground, and an IME composition drawn there takes it,
    /// so white on a light fill is unreadable. As upstream PR #1482
    /// (`contrastingForeground`): BT.709 luminance of the byte channels,
    /// black at 128 and above. Upstream tests the fill colour; a fill that
    /// blends calls this after compositing, so the test reads the
    /// background the cell shows.
    pub(crate) fn contrast_blank_fg(&mut self) {
        if !self.content.is_empty() {
            return;
        }
        let (r, g, b, a) = self.bg.to_rgba_u8();
        let luminance = (u32::from(r) * 2126 + u32::from(g) * 7152 + u32::from(b) * 722) / 10_000;
        self.fg = if a > 0 && luminance >= 128 {
            Rgba::BLACK
        } else {
            Rgba::WHITE
        };
        self.fg_intent = CellColorIntent::Rgba;
    }

    /// Create a continuation cell (placeholder for wide characters).
    #[must_use]
    pub fn continuation(bg: Rgba) -> Self {
        Self {
            content: CellContent::Continuation,
            fg: Rgba::WHITE,
            bg,
            attributes: TextAttributes::empty(),
            ext: crate::style::ExtendedStyle::NONE,
            ..Self::default()
        }
    }

    /// Get the display width of this cell.
    #[must_use]
    pub fn display_width(&self) -> usize {
        self.content.display_width()
    }

    /// Check if this is a continuation cell.
    #[must_use]
    pub fn is_continuation(&self) -> bool {
        self.content.is_continuation()
    }

    /// Check if this cell is empty/cleared.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.content.is_empty()
    }

    /// Write the cell content to a writer (without pool lookup).
    ///
    /// **Note:** For [`CellContent::Grapheme`], this writes a placeholder character
    /// since the actual string requires a [`crate::GraphemePool`] lookup. Use
    /// [`Cell::write_content_with_pool`] or the ANSI writer for proper grapheme rendering.
    pub fn write_content<W: std::io::Write>(&self, w: &mut W) -> std::io::Result<()> {
        match &self.content {
            CellContent::Char(c) => write!(w, "{c}"),
            CellContent::Grapheme(id) => {
                // Write placeholder spaces matching the display width
                // Proper rendering requires pool lookup (see write_content_with_pool)
                for _ in 0..id.width() {
                    write!(w, " ")?;
                }
                Ok(())
            }
            CellContent::Empty => write!(w, " "),
            CellContent::Continuation => Ok(()),
        }
    }

    /// Write the cell content to a writer with grapheme pool lookup.
    ///
    /// The `pool_lookup` function resolves a [`GraphemeId`] to its string representation.
    pub fn write_content_with_pool<W, F>(&self, w: &mut W, pool_lookup: F) -> std::io::Result<()>
    where
        W: std::io::Write,
        F: Fn(GraphemeId) -> Option<String>,
    {
        match &self.content {
            CellContent::Char(c) => write!(w, "{c}"),
            CellContent::Grapheme(id) => {
                if let Some(s) = pool_lookup(*id) {
                    write!(w, "{s}")
                } else {
                    // Fallback: write spaces matching display width
                    for _ in 0..id.width() {
                        write!(w, " ")?;
                    }
                    Ok(())
                }
            }
            CellContent::Empty => write!(w, " "),
            CellContent::Continuation => Ok(()),
        }
    }

    /// Set the foreground fallback and preserve its theme colour intent.
    pub fn set_fg_themed(&mut self, color: ThemedColor) {
        self.fg = color.color();
        self.fg_intent = color.into();
    }

    /// Set the background fallback and preserve its theme colour intent.
    pub fn set_bg_themed(&mut self, color: ThemedColor) {
        self.bg = color.color();
        self.bg_intent = color.into();
    }

    /// Set a named terminal foreground with an explicit RGBA fallback.
    pub fn set_fg_named(&mut self, color: Ansi16Color, fallback: Rgba) {
        self.fg = fallback;
        self.fg_intent = CellColorIntent::Named(color);
    }

    /// Set a named terminal background with an explicit RGBA fallback.
    pub fn set_bg_named(&mut self, color: Ansi16Color, fallback: Rgba) {
        self.bg = fallback;
        self.bg_intent = CellColorIntent::Named(color);
    }

    /// Apply a style to this cell.
    pub fn apply_style(&mut self, style: Style) {
        if let Some(fg) = style.fg {
            self.fg = fg;
            self.fg_intent = CellColorIntent::Rgba;
        }
        if let Some(bg) = style.bg {
            self.bg = bg;
            self.bg_intent = CellColorIntent::Rgba;
        }
        self.attributes = self.attributes.merge(style.attributes);
    }

    /// Blend this cell's colors with a global opacity factor.
    pub fn blend_with_opacity(&mut self, opacity: f32) {
        self.fg = self.fg.multiply_alpha(opacity);
        self.bg = self.bg.multiply_alpha(opacity);
    }

    /// Fast bitwise equality check for cell diffing.
    ///
    /// This is optimized for the diff detection hot path, using integer
    /// comparison for colors instead of floating-point. This is typically
    /// faster than derived `PartialEq` because:
    /// - Integer comparison is simpler than float comparison
    /// - No special handling for NaN needed in this context
    /// - Better branch prediction on simple integer ops
    #[inline]
    #[must_use]
    pub fn bits_eq(&self, other: &Self) -> bool {
        self.content == other.content
            && self.fg.bits_eq(other.fg)
            && self.bg.bits_eq(other.bg)
            && self.fg_intent == other.fg_intent
            && self.bg_intent == other.bg_intent
            && self.attributes == other.attributes
            && self.ext == other.ext
    }

    /// Whether [`Cell::blend_over`] composites this cell with its alpha
    /// path: either colour is below opaque, and not both are fully
    /// transparent. As upstream, which blends any colour with alpha below 255
    /// (`isRGBAWithAlpha`, `buffer.zig:93-95` at `da5507e1`) and skips a cell
    /// whose colours are both fully transparent (`isFullyTransparent`,
    /// `buffer.zig:101-103`). A buffer cleared to a transparent background
    /// holds such cells: an opaque foreground over a fully transparent
    /// background.
    #[must_use]
    pub(crate) fn blends_with_alpha(&self) -> bool {
        let fully_transparent = self.fg.a <= 0.0 && self.bg.a <= 0.0;
        !fully_transparent && (self.fg.a < 1.0 || self.bg.a < 1.0)
    }

    /// Blend this cell over a background cell using alpha compositing.
    ///
    /// Upstream parity: anomalyco/opentui commit `20e1d7c` (#1068) — when the
    /// source cell has content and its foreground has partial alpha, the
    /// foreground is blended against the *composited background* rather than
    /// the destination foreground. This prevents transparent glyphs (e.g. box
    /// borders) from rendering as black over opaque backgrounds.
    #[must_use]
    pub fn blend_over(self, background: &Cell) -> Cell {
        let is_kitty_placeholder = matches!(background.content, CellContent::Char('\u{10EEEE}'));
        self.blend_over_with_fg_preservation(background, is_kitty_placeholder)
    }

    /// Blend this cell over `background`, keeping `background.fg` untouched
    /// when `preserve_dest_fg_on_translucent` is set and a translucent empty
    /// overlay lets `background`'s glyph show through (upstream PR #2268: a
    /// Kitty Unicode placeholder carries its image ID in its foreground color).
    #[must_use]
    pub(crate) fn blend_over_with_fg_preservation(
        self,
        background: &Cell,
        preserve_dest_fg_on_translucent: bool,
    ) -> Cell {
        if self.blends_with_alpha() {
            return self.composite_alpha(background, true, preserve_dest_fg_on_translucent);
        }
        // Fast path: both colours opaque, or both fully transparent.
        // Rgba::blend_over handles a == 0 (returns other) and a >= 1
        // (returns self) without full blending math.
        let (content, attributes, ext) = if self.content.is_empty() {
            (background.content, background.attributes, background.ext)
        } else {
            (self.content, self.attributes, self.ext)
        };

        Cell {
            content,
            fg: self.fg.blend_over(background.fg),
            bg: self.bg.blend_over(background.bg),
            fg_intent: blend_color_intent(
                self.fg,
                self.fg_intent,
                background.fg,
                background.fg_intent,
            ),
            bg_intent: blend_color_intent(
                self.bg,
                self.bg_intent,
                background.bg,
                background.bg_intent,
            ),
            attributes,
            ext,
        }
    }

    /// Blend this cell over a background cell like [`Cell::blend_over`], but
    /// never keep the covered glyph: an empty or space overlay replaces it.
    /// As upstream `blendCellsWithoutPreservingChar` (PR #791), which a
    /// translucent box uses on its perimeter so no glyph crosses the edge.
    #[must_use]
    pub(crate) fn blend_over_replacing_glyph(self, background: &Cell) -> Cell {
        if self.blends_with_alpha() {
            self.composite_alpha(background, false, false)
        } else {
            self.blend_over(background)
        }
    }

    /// Alpha compositing path of [`Cell::blend_over`]. `preserve_glyph`
    /// lets an empty overlay keep a visible glyph under it.
    fn composite_alpha(
        self,
        background: &Cell,
        preserve_glyph: bool,
        preserve_dest_fg_on_translucent: bool,
    ) -> Cell {
        // Alpha compositing path — mirrors upstream Zig buffer.zig
        let has_fg_alpha = self.fg.a < 1.0;
        // A translucent BG blends over the background's BG; an opaque BG
        // replaces it, also under a translucent FG, as upstream
        // `blendCells` does (`buffer.zig:747-750` at `da5507e1`).
        let blended_bg = self.bg.blend_over(background.bg);
        let bg_intent =
            blend_color_intent(self.bg, self.bg_intent, background.bg, background.bg_intent);

        // An empty overlay keeps a visible glyph under it; a space or an
        // empty cell gives way to the overlay's blank, as upstream
        // `blendCells` does.
        let keeps_glyph =
            preserve_glyph && self.content.is_empty() && background.content.shows_through_overlay();
        // A Kitty Unicode placeholder's foreground encodes its image ID: a
        // blended foreground shows no image (upstream PR #2268).
        let preserve_placeholder_fg =
            keeps_glyph && preserve_dest_fg_on_translucent && self.bg.a < 1.0;

        let fg = if preserve_placeholder_fg {
            background.fg
        } else if keeps_glyph {
            // The overlay's BG acts as the visible surface blended over
            // the glyph that shows through.
            self.bg.blend_over(background.fg)
        } else if has_fg_alpha {
            // Upstream #1068: blend FG against composited background, not
            // destination foreground. Prevents transparent glyphs from
            // rendering black over opaque box backgrounds.
            self.fg.blend_over(blended_bg)
        } else {
            // Source FG is opaque; use directly.
            self.fg
        };

        let fg_intent = if preserve_placeholder_fg {
            background.fg_intent
        } else if keeps_glyph {
            blend_color_intent(
                self.bg,
                background_intent_as_foreground(self.bg_intent),
                background.fg,
                background.fg_intent,
            )
        } else if has_fg_alpha {
            blend_color_intent(
                self.fg,
                self.fg_intent,
                blended_bg,
                background_intent_as_foreground(bg_intent),
            )
        } else {
            self.fg_intent
        };

        // When the background glyph shows through, keep its style flags
        // but take the link from the overlay, as upstream blendCells does
        // (buffer.zig:773-782): a translucent overlay without a link
        // clears the background's link, so the covered text is no longer
        // clickable with the old URL.
        let (content, attributes, ext) = if keeps_glyph {
            let overlay_link = self.attributes.link_id().unwrap_or(0);
            (
                background.content,
                background.attributes.with_link_id(overlay_link),
                background.ext,
            )
        } else {
            (self.content, self.attributes, self.ext)
        };

        Cell {
            content,
            fg,
            bg: blended_bg,
            fg_intent,
            bg_intent,
            attributes,
            ext,
        }
    }
}
