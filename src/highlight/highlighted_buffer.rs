use crate::highlight::theme::Theme;
use crate::highlight::token::Token;
use crate::highlight::tokenizer::{LineState, Tokenizer};
use crate::style::Style;
use crate::text::{HighlightLayerId, StyledSegment, TextBuffer};
use std::sync::Arc;

const SYNTAX_HIGHLIGHT_REF_ID: u16 = 1;
const SYNTAX_LAYER_PRIORITY: u8 = 1;

/// Text buffer with syntax highlighting support.
///
/// Wraps a [`TextBuffer`] and manages a tokenizer and theme to produce
/// styled text segments. Caches tokenization results per line for performance.
pub struct HighlightedBuffer {
    buffer: TextBuffer,
    tokenizer: Option<Arc<dyn Tokenizer>>,
    theme: Theme,

    // Per-line token cache
    line_tokens: Vec<Vec<Token>>,
    line_states: Vec<LineState>, // State at END of each line

    // Dirty tracking for incremental updates
    dirty_span: Option<std::ops::Range<usize>>,
}

impl HighlightedBuffer {
    /// Create a new highlighted buffer wrapping a text buffer.
    #[must_use]
    pub fn new(mut buffer: TextBuffer) -> Self {
        let theme = Theme::default();
        buffer.set_default_style(theme.default_style());
        buffer.set_capture_theme(Arc::new(theme.clone()), None);
        let line_count = buffer.len_lines();

        Self {
            buffer,
            tokenizer: None,
            theme,
            line_tokens: vec![Vec::new(); line_count],
            line_states: vec![LineState::default(); line_count],
            dirty_span: Some(0..line_count),
        }
    }

    /// Set the tokenizer (builder pattern).
    #[must_use]
    pub fn with_tokenizer(mut self, tokenizer: Box<dyn Tokenizer>) -> Self {
        self.set_tokenizer(Some(Arc::from(tokenizer)));
        self
    }

    /// Set the theme (builder pattern).
    #[must_use]
    pub fn with_theme(mut self, theme: Theme) -> Self {
        self.set_theme(theme);
        self
    }

    /// Set the tokenizer. Triggers a full re-highlight on next update.
    pub fn set_tokenizer(&mut self, tokenizer: Option<Arc<dyn Tokenizer>>) {
        self.tokenizer = tokenizer;
        self.clear_syntax_highlights();
        self.sync_capture_theme();
        let len = self.buffer.len_lines();
        self.mark_dirty(0, len);
    }

    /// Set the theme. Resolves capture highlights lazily with zero re-tokenization.
    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
        self.buffer.set_default_style(self.theme.default_style());
        self.sync_capture_theme();
    }

    fn sync_capture_theme(&mut self) {
        let language = self.tokenizer.as_ref().map(|t| t.name().to_owned());
        self.buffer
            .set_capture_theme(Arc::new(self.theme.clone()), language);
    }

    /// Get the current theme.
    #[must_use]
    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    /// Returns true if a tokenizer is set.
    #[must_use]
    pub fn has_tokenizer(&self) -> bool {
        self.tokenizer.is_some()
    }

    /// Select a tokenizer for fenced-code info `info` using dedicated lookup
    /// with universal (`auto`) fallback, and update highlighting.
    pub fn highlight_fence_or_auto(
        &mut self,
        registry: &crate::highlight::TokenizerRegistry,
        info: &str,
    ) -> bool {
        let Some(tokenizer) = registry.for_fence_info_or_auto_shared(info) else {
            return false;
        };
        self.set_tokenizer(Some(tokenizer));
        self.update_highlighting();
        true
    }

    /// Get the underlying text buffer.
    #[must_use]
    pub fn buffer(&self) -> &TextBuffer {
        &self.buffer
    }

    /// Get mutable access to the underlying text buffer.
    ///
    /// **Note:** Modifications must be followed by `mark_dirty` if not done via
    /// `HighlightedBuffer` methods.
    pub fn buffer_mut(&mut self) -> &mut TextBuffer {
        &mut self.buffer
    }

    /// Mark a range of lines as dirty.
    pub fn mark_dirty(&mut self, start: usize, end: usize) {
        if start >= end {
            return;
        }
        if let Some(current) = &self.dirty_span {
            self.dirty_span = Some(current.start.min(start)..current.end.max(end));
        } else {
            self.dirty_span = Some(start..end);
        }
    }

    /// Record a line-count-changing edit at `start_line` that removed
    /// `removed_newlines` line breaks and inserted `inserted_newlines` line
    /// breaks, splicing cached token/state vectors so subsequent
    /// [`update_highlighting`](Self::update_highlighting) only re-tokenizes
    /// the edited lines and any following lines whose incoming state changed.
    pub fn mark_lines_spliced(
        &mut self,
        start_line: usize,
        removed_newlines: usize,
        inserted_newlines: usize,
    ) {
        if removed_newlines == 0 && inserted_newlines == 0 {
            self.mark_dirty(start_line, start_line.saturating_add(1));
            return;
        }
        let expected_old_len = self.line_tokens.len();
        let target_len = self.buffer.len_lines();
        if expected_old_len == 0
            || self.line_states.len() != expected_old_len
            || start_line.saturating_add(removed_newlines) >= expected_old_len
            || expected_old_len
                .saturating_sub(removed_newlines)
                .saturating_add(inserted_newlines)
                != target_len
        {
            self.mark_dirty(0, target_len);
            return;
        }

        // Preserve the incoming state that the first surviving line after the
        // edit was tokenized with so state-change propagation stays exact.
        let after_incoming_state = self.line_states[start_line + removed_newlines];
        let splice_start = start_line + 1;
        let splice_end = splice_start + removed_newlines;

        self.line_tokens.splice(
            splice_start..splice_end,
            std::iter::repeat_with(Vec::new).take(inserted_newlines),
        );
        self.line_states.splice(
            splice_start..splice_end,
            std::iter::repeat_n(LineState::default(), inserted_newlines),
        );
        self.line_states[start_line + inserted_newlines] = after_incoming_state;

        if let Some(current) = self.dirty_span.take() {
            let shifted_start = if current.start > splice_end {
                current.start - removed_newlines + inserted_newlines
            } else {
                current.start.min(start_line)
            };
            let shifted_end = if current.end > splice_end {
                current.end - removed_newlines + inserted_newlines
            } else {
                current.end
            };
            self.dirty_span = Some(
                shifted_start.min(start_line)
                    ..shifted_end.max(start_line.saturating_add(inserted_newlines + 1)),
            );
        } else {
            self.dirty_span = Some(start_line..start_line.saturating_add(inserted_newlines + 1));
        }
    }

    /// Re-tokenize dirty lines and update highlight segments.
    ///
    /// Should be called before rendering if the buffer has changed.
    pub fn update_highlighting(&mut self) {
        let Some(tokenizer) = self.tokenizer.clone() else {
            return;
        };

        let buffer = &mut self.buffer;
        let line_count = buffer.len_lines();

        let line_tokens = &mut self.line_tokens;
        let line_states = &mut self.line_states;
        let count_changed = line_count != line_tokens.len();

        if count_changed {
            line_tokens.resize(line_count, Vec::new());
            line_states.resize(line_count, LineState::default());
            // Full re-tokenize if line count changed
            self.dirty_span = Some(0..line_count);
        }

        let Some(span) = self.dirty_span.take() else {
            return;
        };
        let start_line = span.start.min(line_count);
        let mandatory_end = span.end.min(line_count);
        let mut state = if start_line > 0 {
            line_states[start_line - 1]
        } else {
            LineState::Normal
        };
        let mut prev_end_state_changed = false;
        let mut stack_buf = [0u8; 512];
        let mut heap_buf = String::new();

        for i in start_line..line_count {
            if i >= mandatory_end && !prev_end_state_changed {
                break;
            }
            let Some(line_slice) = buffer.rope().line(i) else {
                break;
            };
            let raw = crate::text::borrow_or_copy_rope_slice(line_slice, &mut stack_buf)
                .unwrap_or_else(|| {
                    heap_buf.clear();
                    for chunk in line_slice.chunks() {
                        heap_buf.push_str(chunk);
                    }
                    heap_buf.as_str()
                });
            let line_content = raw.trim_end_matches(['\n', '\r']);
            let (tokens, new_state) = tokenizer.tokenize_line(line_content, state);
            if line_tokens[i] != tokens {
                line_tokens[i] = tokens;
            }
            prev_end_state_changed = line_states[i] != new_state;
            if prev_end_state_changed {
                line_states[i] = new_state;
            }
            state = new_state;
        }

        Self::sync_syntax_layer(buffer, line_tokens);
    }

    /// Get tokens for a line.
    #[must_use]
    pub fn tokens_for_line(&self, line: usize) -> &[Token] {
        self.line_tokens.get(line).map_or(&[], Vec::as_slice)
    }

    /// Get styled segments for a line, merging highlighting with existing styles.
    #[must_use]
    pub fn styled_line(&self, line: usize) -> Vec<StyledSegment> {
        let mut segments = Vec::new();
        let Some(line_str) = self.buffer.line(line) else {
            return segments;
        };

        let line_start = self.buffer.rope().line_to_char(line);
        let line_start_byte = self.buffer.rope().char_to_byte(line_start);
        let line_byte_len = line_str.len();

        let language = self.tokenizer.as_ref().map_or("", |t| t.name());
        if let Some(tokens) = self.line_tokens.get(line) {
            for token in tokens {
                // Validate token bounds: skip malformed tokens
                if token.start > token.end || token.end > line_byte_len {
                    continue;
                }

                let style = self.theme.style_for_language(language, token.kind);
                if *style != Style::default() {
                    let start = line_start_byte + token.start;
                    let end = line_start_byte + token.end;
                    segments.push(StyledSegment::new(start..end, *style));
                }
            }
        }

        segments
    }

    /// Get the underlying rope.
    #[must_use]
    pub fn rope(&self) -> &crate::text::RopeWrapper {
        self.buffer.rope()
    }

    /// Get mutable access to the rope.
    ///
    /// **Note:** Caller must call `mark_dirty` after modifications!
    pub fn rope_mut(&mut self) -> &mut crate::text::RopeWrapper {
        self.buffer.rope_mut()
    }

    /// Get the number of characters.
    #[must_use]
    pub fn len_chars(&self) -> usize {
        self.buffer.len_chars()
    }

    /// Get the number of lines.
    #[must_use]
    pub fn len_lines(&self) -> usize {
        self.buffer.len_lines()
    }

    /// Get a line by index.
    #[must_use]
    pub fn line(&self, idx: usize) -> Option<String> {
        self.buffer.line(idx)
    }

    /// Convert to string.
    #[must_use]
    pub fn to_string(&self) -> String {
        self.buffer.to_string()
    }

    /// Set the text content.
    pub fn set_text(&mut self, text: &str) {
        self.buffer.set_text(text);
        let line_count = self.buffer.len_lines();
        self.line_tokens.clear();
        self.line_tokens.resize(line_count, Vec::new());
        self.line_states.clear();
        self.line_states.resize(line_count, LineState::default());
        self.dirty_span = Some(0..line_count);
    }

    fn clear_syntax_highlights(&mut self) {
        self.buffer
            .remove_highlights_by_ref(SYNTAX_HIGHLIGHT_REF_ID);
        self.buffer.clear_highlight_layer(HighlightLayerId::SYNTAX);
    }

    /// Push all cached per-line tokens into the buffer's capture-named syntax
    /// highlight layer using borrowed `&'static str` capture names (zero
    /// per-token `String` allocations) so future theme swaps resolve lazily
    /// without re-tokenizing.
    fn sync_syntax_layer(buffer: &mut TextBuffer, line_tokens: &[Vec<Token>]) {
        let total_tokens: usize = line_tokens.iter().map(Vec::len).sum();
        let mut runs: Vec<(usize, usize, &'static str, u8)> = Vec::with_capacity(total_tokens);
        let mut line_start_byte = 0usize;

        for (line_slice, tokens) in buffer.rope().lines().zip(line_tokens.iter()) {
            let line_byte_len = line_slice.len_bytes();
            for token in tokens {
                if token.start >= token.end || token.end > line_byte_len {
                    continue;
                }
                let start_byte = line_start_byte + token.start;
                let end_byte = line_start_byte + token.end;
                runs.push((start_byte, end_byte, token.kind.scope_name(), 0));
            }
            line_start_byte += line_byte_len;
        }

        buffer.set_highlight_layer_borrowed(HighlightLayerId::SYNTAX, SYNTAX_LAYER_PRIORITY, runs);
    }
}

impl Default for HighlightedBuffer {
    fn default() -> Self {
        Self::new(TextBuffer::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::highlight::languages::rust::RustTokenizer;
    use crate::highlight::token::TokenKind;

    #[test]
    fn test_highlighted_buffer_basic() {
        let mut buffer = HighlightedBuffer::new(TextBuffer::with_text("fn main() {}"));
        assert!(!buffer.has_tokenizer());
        buffer.set_tokenizer(Some(Arc::new(RustTokenizer::new())));
        assert!(buffer.has_tokenizer());
        buffer.update_highlighting();

        let tokens = buffer.tokens_for_line(0);
        assert_eq!(
            tokens,
            &[
                Token::new(TokenKind::Keyword, 0, 2),
                Token::new(TokenKind::Function, 3, 7),
                Token::new(TokenKind::Punctuation, 7, 8),
                Token::new(TokenKind::Punctuation, 8, 9),
                Token::new(TokenKind::Punctuation, 10, 11),
                Token::new(TokenKind::Punctuation, 11, 12),
            ]
        );
        let default_style = buffer.buffer().default_style();
        assert_eq!(
            buffer.buffer().style_at(0),
            default_style.merge(*buffer.theme().style_for(TokenKind::Keyword))
        );
        assert_eq!(
            buffer.buffer().style_at(3),
            default_style.merge(*buffer.theme().style_for(TokenKind::Function))
        );
        assert_ne!(buffer.buffer().style_at(0), buffer.buffer().style_at(3));
    }

    #[test]
    fn test_theme_change_updates_styles() {
        let mut buffer = HighlightedBuffer::new(TextBuffer::with_text("fn main() {}"));
        buffer.set_tokenizer(Some(Arc::new(RustTokenizer::new())));
        buffer.update_highlighting();

        let line_start = buffer.buffer().rope().line_to_char(0);
        let start_byte = buffer.buffer().rope().char_to_byte(line_start);
        let keyword_style = buffer.buffer().style_at(start_byte);

        let new_theme = Theme::light();
        buffer.set_theme(new_theme.clone());
        buffer.update_highlighting();

        let updated_style = buffer.buffer().style_at(start_byte);
        assert_ne!(keyword_style, updated_style);
        let expected = buffer
            .buffer()
            .default_style()
            .merge(*new_theme.style_for(TokenKind::Keyword));
        assert_eq!(updated_style, expected);
    }

    #[test]
    fn test_batched_range_clear_leaves_untouched_lines_alone() {
        // update_highlighting clears old syntax-highlight segments for the
        // lines it is about to reprocess in a single retain() over the
        // range it will touch, instead of one retain() per line. This test
        // pins the boundary of that range: editing only line 1 must leave
        // line 0's cached segments byte-for-byte identical, proving the
        // batched clear did not reach past its intended range.
        let mut buffer =
            HighlightedBuffer::new(TextBuffer::with_text("let a = 1;\nlet b = 2;\nlet c = 3;"));
        buffer.set_tokenizer(Some(Arc::new(RustTokenizer::new())));
        buffer.update_highlighting();

        let line0_before = buffer.styled_line(0);
        assert!(
            !line0_before.is_empty(),
            "line 0 should be highlighted before the edit"
        );

        // Edit only line 1, turning it into a comment; line 0 is not marked
        // dirty and sits before the edit, so its byte offsets do not shift.
        let line1_start = buffer.buffer().rope().line_to_char(1);
        buffer.buffer_mut().rope_mut().insert(line1_start, "// ");
        buffer.mark_dirty(1, 2);
        buffer.update_highlighting();

        assert!(
            buffer
                .tokens_for_line(1)
                .iter()
                .any(|t| t.kind == TokenKind::Comment),
            "edited line should re-tokenize as a comment"
        );

        let line0_after = buffer.styled_line(0);
        assert_eq!(
            line0_before, line0_after,
            "untouched line's segments must survive the batched clear unchanged"
        );
    }

    #[test]
    fn test_line_count_change_rehighlights_every_line() {
        // A line-count change forces update_highlighting onto its
        // full-buffer path (dirty_span = 0..line_count). The batched clear
        // must cover that entire range so no line — including ones after
        // the insertion point — is left without highlights.
        let mut buffer =
            HighlightedBuffer::new(TextBuffer::with_text("let a = 1;\nlet b = 2;\nlet c = 3;"));
        buffer.set_tokenizer(Some(Arc::new(RustTokenizer::new())));
        buffer.update_highlighting();

        // Insert a new line between line 0 and line 1 (an Enter keystroke),
        // growing the line count from 3 to 4, without calling mark_dirty
        // explicitly: update_highlighting must detect the count change itself.
        let line1_start = buffer.buffer().rope().line_to_char(1);
        buffer
            .buffer_mut()
            .rope_mut()
            .insert(line1_start, "let z = 9;\n");
        buffer.update_highlighting();

        assert_eq!(buffer.len_lines(), 4);
        for line in 0..4 {
            assert!(
                buffer
                    .tokens_for_line(line)
                    .iter()
                    .any(|t| t.kind == TokenKind::Keyword),
                "line {line} should have been re-tokenized after the line-count change"
            );
        }
    }

    #[test]
    fn test_incremental_update_single_line() {
        let mut buffer = HighlightedBuffer::new(TextBuffer::with_text("let a = 1;\nlet b = 2;"));
        buffer.set_tokenizer(Some(Arc::new(RustTokenizer::new())));
        buffer.update_highlighting();
        let tokens_before = buffer.tokens_for_line(1).to_vec();

        buffer.buffer_mut().rope_mut().insert(0, "const ");
        buffer.mark_dirty(0, 1);
        buffer.update_highlighting();

        let tokens_after = buffer.tokens_for_line(1).to_vec();
        assert_eq!(tokens_before, tokens_after);
    }

    /// Mock tokenizer that produces malformed tokens for testing bounds validation.
    struct MalformedTokenizer;

    impl crate::highlight::tokenizer::Tokenizer for MalformedTokenizer {
        fn name(&self) -> &'static str {
            "malformed-test"
        }

        fn extensions(&self) -> &'static [&'static str] {
            &[]
        }

        fn tokenize_line(&self, _line: &str, state: LineState) -> (Vec<Token>, LineState) {
            // Produce tokens with various invalid bounds:
            // - Token with start > end (inverted)
            // - Token with end exceeding line length
            // - Token at line boundary (valid)
            let tokens = vec![
                Token {
                    kind: TokenKind::Keyword,
                    start: 10,
                    end: 5,
                }, // Inverted
                Token {
                    kind: TokenKind::String,
                    start: 0,
                    end: 1000,
                }, // Exceeds line
                Token {
                    kind: TokenKind::Comment,
                    start: 0,
                    end: 2,
                }, // Valid
            ];
            (tokens, state)
        }
    }

    #[test]
    fn test_malformed_token_bounds_are_skipped() {
        // This test verifies that tokens with invalid bounds don't cause panics
        let mut buffer = HighlightedBuffer::new(TextBuffer::with_text("hello"));
        buffer.set_tokenizer(Some(Arc::new(MalformedTokenizer)));

        // Should not panic even with malformed tokens
        buffer.update_highlighting();

        // styled_line should also handle malformed tokens gracefully
        let segments = buffer.styled_line(0);

        // Only the valid token (Comment, 0..2) should produce a segment
        let expected_comment = *buffer.theme().style_for(TokenKind::Comment);
        assert_eq!(
            segments,
            vec![StyledSegment::new(0..2, expected_comment)],
            "Only valid tokens should produce segments"
        );

        let default_style = buffer.buffer().default_style();
        assert_eq!(
            buffer.buffer().style_at(0),
            default_style.merge(expected_comment)
        );
        assert_eq!(buffer.buffer().style_at(2), default_style);
        assert_ne!(buffer.buffer().style_at(0), buffer.buffer().style_at(2));
    }

    #[test]
    fn test_mark_lines_spliced_matches_full_tokenization_with_multiline_comment_control() {
        let initial = "let a = 1;\nlet b = 2;\nlet c = 3;\nlet d = 4;\n";
        let mut inc = HighlightedBuffer::new(TextBuffer::with_text(initial));
        inc.set_tokenizer(Some(Arc::new(RustTokenizer::new())));
        inc.update_highlighting();

        // Insert a newline with normal code on line 1.
        let insert_at = inc.rope().line_to_char(1) + 10;
        inc.rope_mut().insert(insert_at, "\nlet extra = 9;");
        inc.mark_lines_spliced(1, 0, 1);
        inc.update_highlighting();

        let mut fresh = HighlightedBuffer::new(TextBuffer::with_text(&inc.to_string()));
        fresh.set_tokenizer(Some(Arc::new(RustTokenizer::new())));
        fresh.update_highlighting();
        for line in 0..fresh.len_lines() {
            assert_eq!(inc.tokens_for_line(line), fresh.tokens_for_line(line));
            assert_eq!(inc.styled_line(line), fresh.styled_line(line));
        }

        // Negative control: inserting an unclosed block comment opener with a
        // newline must propagate BlockComment state into surviving lines below.
        let comment_at = inc.rope().line_to_char(1);
        inc.rope_mut().insert(comment_at, "/* open\n");
        inc.mark_lines_spliced(1, 0, 1);
        inc.update_highlighting();

        let mut fresh_comment = HighlightedBuffer::new(TextBuffer::with_text(&inc.to_string()));
        fresh_comment.set_tokenizer(Some(Arc::new(RustTokenizer::new())));
        fresh_comment.update_highlighting();
        for line in 0..fresh_comment.len_lines() {
            assert_eq!(
                inc.tokens_for_line(line),
                fresh_comment.tokens_for_line(line),
                "line {line} tokens must match full tokenization after block-comment splice"
            );
        }
        assert!(
            !inc.tokens_for_line(3).is_empty()
                && inc
                    .tokens_for_line(3)
                    .iter()
                    .all(|tok| tok.kind == TokenKind::CommentBlock),
            "surviving line below unclosed comment splice must be highlighted as CommentBlock"
        );

        // Delete the inserted comment opener newline and verify state recovers.
        let del_end = inc.rope().line_to_char(2);
        inc.rope_mut().remove(comment_at..del_end);
        inc.mark_lines_spliced(1, 1, 0);
        inc.update_highlighting();
        for line in 0..fresh.len_lines() {
            assert_eq!(inc.tokens_for_line(line), fresh.tokens_for_line(line));
        }
    }
}
