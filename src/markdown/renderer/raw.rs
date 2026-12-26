use super::{
    BlockQuoteKind, CodeBlockCapture, CowStr, MarkdownRenderer, OptimizedBuffer, display_width,
    graphemes,
};

impl MarkdownRenderer {
    /// Draw a display-math block on its own rows.
    ///
    /// The parser reports TeX between `$$` delimiters as one event; drawing it
    /// through the code-block path keeps line structure and clips at the edge
    /// rather than dropping the formula.
    pub(super) fn write_display_math(&mut self, buffer: &mut OptimizedBuffer, text: &CowStr) {
        self.end_line();
        let block = CodeBlockCapture {
            info: String::new(),
            text: text.to_string(),
        };
        self.draw_code_block(buffer, &block, false);
    }

    /// Draw the label for a GitHub-style alert blockquote.
    ///
    /// The parser consumes `[!NOTE]` and reports only the kind, so the word
    /// that names the alert has to be drawn here or it is lost.
    pub(super) fn write_alert_label(&mut self, buffer: &mut OptimizedBuffer, kind: BlockQuoteKind) {
        if self.table.is_some() {
            return;
        }
        self.end_line();
        let label = match kind {
            BlockQuoteKind::Note => "Note",
            BlockQuoteKind::Tip => "Tip",
            BlockQuoteKind::Important => "Important",
            BlockQuoteKind::Warning => "Warning",
            BlockQuoteKind::Caution => "Caution",
        };
        let style = self.style.blockquote.merge(self.style.bold);
        self.draw_run(buffer, label, style);
        self.end_line();
    }

    pub(super) fn write_raw(&mut self, buffer: &mut OptimizedBuffer, text: &str) {
        if self.table.is_some() {
            self.capture_cell_text(text, self.current_style, true, None);
            return;
        }
        for cluster in graphemes(text) {
            let width = u32::try_from(display_width(cluster)).unwrap_or(u32::MAX);
            if self.current_x.saturating_add(width) > self.right_edge {
                self.newline(buffer);
            }
            let style = self.current_style;
            self.draw_run(buffer, cluster, style);
        }
    }
}
