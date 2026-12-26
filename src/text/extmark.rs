//! Extmarks for virtual text annotations anchored to text positions.
//!
//! Extmarks are lightweight metadata records keyed by stable IDs. They are useful
//! for diagnostics, code-lens hints, inline notes, and editor decorations that
//! should be stored alongside a [`TextBuffer`](crate::text::TextBuffer) without
//! becoming part of the underlying text.
//!
//! Anchors are plain integers stored exactly as given. The column is never
//! interpreted as a byte, character, or display offset, never clamped to the
//! current text bounds, and never adjusted when the text changes. Callers
//! choose the unit and apply it when they project marks onto rendered output.
//! Views do not draw extmarks; drawing is the consumer's job.
//!
//! A mark also carries a span, the number of columns after its anchor that it
//! covers. The span is in the same unit as the column and defaults to zero.
//! It is what makes a mark findable from a position — see
//! [`ExtmarkSet::mark_at`] and
//! [`EditorView::extmark_at_cell`](crate::text::EditorView::extmark_at_cell),
//! which is how a consumer turns a click into a mark.

use crate::style::Style;

/// Stable identifier for an extmark.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ExtmarkId(u64);

impl ExtmarkId {
    /// Create an extmark ID from a raw integer.
    #[must_use]
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    /// Return the raw integer backing this ID.
    #[must_use]
    pub const fn raw(self) -> u64 {
        self.0
    }
}

/// Semantic class for an extmark annotation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ExtmarkKind {
    /// Error diagnostic.
    Error,
    /// Warning diagnostic.
    Warning,
    /// Informational diagnostic or code lens.
    #[default]
    Info,
    /// Low-priority hint.
    Hint,
    /// General note.
    Note,
}

impl ExtmarkKind {
    /// Return the compact marker glyph used by demos and diagnostics.
    #[must_use]
    pub const fn marker(self) -> &'static str {
        match self {
            Self::Error => "✗",
            Self::Warning => "⚠",
            Self::Info => "ℹ",
            Self::Hint => "▸",
            Self::Note => "•",
        }
    }

    /// Return a stable lowercase label for snapshots and logs.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Info => "info",
            Self::Hint => "hint",
            Self::Note => "note",
        }
    }
}

/// A virtual text annotation anchored at a line/column position.
#[derive(Clone, Debug, PartialEq)]
pub struct Extmark {
    id: ExtmarkId,
    line: usize,
    col: usize,
    span: usize,
    text: String,
    kind: ExtmarkKind,
    style: Style,
    priority: u8,
}

impl Extmark {
    /// Create a new extmark record with a zero span.
    #[must_use]
    pub fn new(
        id: ExtmarkId,
        line: usize,
        col: usize,
        text: impl Into<String>,
        kind: ExtmarkKind,
        style: Style,
        priority: u8,
    ) -> Self {
        Self {
            id,
            line,
            col,
            span: 0,
            text: text.into(),
            kind,
            style,
            priority,
        }
    }

    /// Return this extmark with the given span, for builder-style setup.
    #[must_use]
    pub const fn with_span(mut self, span: usize) -> Self {
        self.span = span;
        self
    }

    /// Return this extmark's stable ID.
    #[must_use]
    pub const fn id(&self) -> ExtmarkId {
        self.id
    }

    /// Return the zero-indexed logical line anchor.
    #[must_use]
    pub const fn line(&self) -> usize {
        self.line
    }

    /// Return the zero-indexed column anchor.
    ///
    /// The column is an uninterpreted integer stored exactly as given.
    /// Callers choose whether it counts bytes, characters, or display
    /// columns.
    #[must_use]
    pub const fn col(&self) -> usize {
        self.col
    }

    /// Return the number of columns after the anchor that this mark covers.
    ///
    /// The span uses the same unit as [`col`](Self::col). Zero means the mark
    /// covers no column at all.
    #[must_use]
    pub const fn span(&self) -> usize {
        self.span
    }

    /// Return whether this mark covers a line and column.
    ///
    /// The covered range is half-open: `col` through `col + span`, excluding
    /// the end. A mark with a zero span therefore covers nothing and can never
    /// be found by position; a caller that wants a clickable mark gives it a
    /// span. The column must be in the same unit the mark was anchored with.
    #[must_use]
    pub const fn covers(&self, line: usize, col: usize) -> bool {
        self.line == line && col >= self.col && col < self.col.saturating_add(self.span)
    }

    /// Return the virtual text payload.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Return the semantic kind.
    #[must_use]
    pub const fn kind(&self) -> ExtmarkKind {
        self.kind
    }

    /// Return the render style.
    #[must_use]
    pub const fn style(&self) -> Style {
        self.style
    }

    /// Return the priority used when callers sort or layer marks.
    #[must_use]
    pub const fn priority(&self) -> u8 {
        self.priority
    }

    /// Move this extmark to a new line/column anchor.
    pub fn move_to(&mut self, line: usize, col: usize) {
        self.line = line;
        self.col = col;
    }

    /// Replace this extmark's virtual text.
    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
    }

    /// Replace this extmark's semantic kind and render style.
    pub fn set_kind_and_style(&mut self, kind: ExtmarkKind, style: Style) {
        self.kind = kind;
        self.style = style;
    }

    /// Replace this extmark's priority.
    pub fn set_priority(&mut self, priority: u8) {
        self.priority = priority;
    }

    /// Replace the number of columns this mark covers.
    pub fn set_span(&mut self, span: usize) {
        self.span = span;
    }
}

/// Collection of extmarks with stable IDs and insertion-order iteration.
#[derive(Clone, Debug)]
pub struct ExtmarkSet {
    next_id: u64,
    marks: Vec<Extmark>,
}

impl Default for ExtmarkSet {
    fn default() -> Self {
        Self {
            next_id: 1,
            marks: Vec::new(),
        }
    }
}

impl ExtmarkSet {
    /// Create an empty extmark set.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Add an extmark and return its stable ID.
    pub fn add(
        &mut self,
        line: usize,
        col: usize,
        text: impl Into<String>,
        kind: ExtmarkKind,
        style: Style,
        priority: u8,
    ) -> ExtmarkId {
        let id = ExtmarkId::new(self.next_id);
        self.next_id = self.next_id.saturating_add(1).max(1);
        self.marks
            .push(Extmark::new(id, line, col, text, kind, style, priority));
        id
    }

    /// Insert an already-built extmark, preserving its ID.
    pub fn insert(&mut self, mark: Extmark) {
        self.next_id = self.next_id.max(mark.id().raw().saturating_add(1));
        self.marks.push(mark);
    }

    /// Get an extmark by ID.
    #[must_use]
    pub fn get(&self, id: ExtmarkId) -> Option<&Extmark> {
        self.marks.iter().find(|mark| mark.id == id)
    }

    /// Get mutable access to an extmark by ID.
    pub fn get_mut(&mut self, id: ExtmarkId) -> Option<&mut Extmark> {
        self.marks.iter_mut().find(|mark| mark.id == id)
    }

    /// Move an extmark to a new line/column anchor.
    pub fn move_mark(&mut self, id: ExtmarkId, line: usize, col: usize) -> bool {
        let Some(mark) = self.get_mut(id) else {
            return false;
        };
        mark.move_to(line, col);
        true
    }

    /// Replace the number of columns an extmark covers.
    pub fn set_span(&mut self, id: ExtmarkId, span: usize) -> bool {
        let Some(mark) = self.get_mut(id) else {
            return false;
        };
        mark.set_span(span);
        true
    }

    /// Replace an extmark's virtual text.
    pub fn update_text(&mut self, id: ExtmarkId, text: impl Into<String>) -> bool {
        let Some(mark) = self.get_mut(id) else {
            return false;
        };
        mark.set_text(text);
        true
    }

    /// Remove an extmark by ID.
    pub fn remove(&mut self, id: ExtmarkId) -> Option<Extmark> {
        let idx = self.marks.iter().position(|mark| mark.id == id)?;
        Some(self.marks.remove(idx))
    }

    /// Remove every extmark.
    pub fn clear(&mut self) {
        self.marks.clear();
    }

    /// Return the number of extmarks.
    #[must_use]
    pub fn len(&self) -> usize {
        self.marks.len()
    }

    /// Return true when no extmarks are stored.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.marks.is_empty()
    }

    /// Iterate extmarks in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = &Extmark> {
        self.marks.iter()
    }

    /// Iterate extmarks anchored to one logical line.
    pub fn for_line(&self, line: usize) -> impl Iterator<Item = &Extmark> {
        self.marks.iter().filter(move |mark| mark.line == line)
    }

    /// Return the extmark covering a line and column, or `None`.
    ///
    /// This is what turns a position into a mark a consumer can act on. The
    /// column must be in the same unit the marks were anchored with. Marks
    /// with a zero span cover nothing and are never returned; see
    /// [`Extmark::covers`].
    ///
    /// Marks may overlap. The highest [`priority`](Extmark::priority) wins; on
    /// a tie the mark added last wins, because consumers draw marks in
    /// insertion order, so that is the one the user sees on top and expects to
    /// hit.
    #[must_use]
    pub fn mark_at(&self, line: usize, col: usize) -> Option<&Extmark> {
        self.marks
            .iter()
            .filter(|mark| mark.covers(line, col))
            .reduce(|best, mark| {
                if mark.priority >= best.priority {
                    mark
                } else {
                    best
                }
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Rgba;

    #[test]
    fn extmark_set_add_get_update_remove() {
        let mut set = ExtmarkSet::new();
        let style = Style::fg(Rgba::RED);
        let id = set.add(2, 4, "undefined name", ExtmarkKind::Error, style, 7);

        let mark = set.get(id).expect("mark exists");
        assert_eq!(mark.line(), 2);
        assert_eq!(mark.col(), 4);
        assert_eq!(mark.text(), "undefined name");
        assert_eq!(mark.kind(), ExtmarkKind::Error);
        assert_eq!(mark.style(), style);
        assert_eq!(mark.priority(), 7);

        assert!(set.move_mark(id, 3, 1));
        assert!(set.update_text(id, "renamed"));
        let moved = set.get(id).expect("mark still exists");
        assert_eq!((moved.line(), moved.col(), moved.text()), (3, 1, "renamed"));

        assert_eq!(set.remove(id).map(|mark| mark.id()), Some(id));
        assert!(set.is_empty());
    }

    #[test]
    fn mark_at_covers_a_half_open_range_on_one_line() {
        let mut set = ExtmarkSet::new();
        let id = set.add(1, 4, "range", ExtmarkKind::Info, Style::NONE, 0);
        assert_eq!(set.get(id).map(Extmark::span), Some(0));
        assert!(set.set_span(id, 3));

        assert_eq!(set.mark_at(1, 3), None, "before the start");
        assert_eq!(set.mark_at(1, 4).map(Extmark::id), Some(id));
        assert_eq!(set.mark_at(1, 6).map(Extmark::id), Some(id));
        assert_eq!(set.mark_at(1, 7), None, "the end is excluded");
        assert_eq!(set.mark_at(0, 4), None, "another line is not covered");

        let built = Extmark::new(
            ExtmarkId::new(99),
            1,
            0,
            "built",
            ExtmarkKind::Note,
            Style::NONE,
            0,
        )
        .with_span(2);
        assert!(built.covers(1, 1));
        assert!(!built.covers(1, 2), "the end is excluded here too");
    }

    #[test]
    fn mark_at_never_returns_a_zero_span_mark() {
        // A plain anchor marks a position for drawing. Treating it as a click
        // target would fire actions for clicks that missed it.
        let mut set = ExtmarkSet::new();
        set.add(0, 2, "anchor", ExtmarkKind::Note, Style::NONE, 0);

        assert_eq!(set.mark_at(0, 1), None);
        assert_eq!(set.mark_at(0, 2), None);
        assert_eq!(set.mark_at(0, 3), None);
    }

    #[test]
    fn mark_at_resolves_overlap_by_priority_then_insertion_order() {
        // Consumers draw in insertion order, so on a priority tie the mark the
        // user sees on top is the last one added.
        let mut set = ExtmarkSet::new();
        let low = set.add(0, 0, "low", ExtmarkKind::Hint, Style::NONE, 1);
        set.set_span(low, 10);
        let high = set.add(0, 2, "high", ExtmarkKind::Error, Style::NONE, 9);
        set.set_span(high, 4);
        let tied = set.add(0, 2, "tied", ExtmarkKind::Warning, Style::NONE, 9);
        set.set_span(tied, 4);

        assert_eq!(set.mark_at(0, 1).map(Extmark::id), Some(low));
        assert_eq!(set.mark_at(0, 3).map(Extmark::id), Some(tied));
    }

    #[test]
    fn extmark_ids_remain_stable_after_removal() {
        let mut set = ExtmarkSet::new();
        let first = set.add(0, 0, "first", ExtmarkKind::Info, Style::NONE, 0);
        let second = set.add(1, 0, "second", ExtmarkKind::Hint, Style::NONE, 0);

        assert_eq!(set.remove(first).map(|mark| mark.id()), Some(first));
        assert_eq!(set.get(second).map(Extmark::text), Some("second"));

        let third = set.add(2, 0, "third", ExtmarkKind::Note, Style::NONE, 0);
        assert!(third.raw() > second.raw());
    }
}
