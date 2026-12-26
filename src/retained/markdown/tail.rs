use super::{MarkdownRenderable, MarkdownToken};

impl MarkdownRenderable {
    /// Whether `token` ends the text and the open-fence setting is on, so
    /// that a hosted child of it draws an open fence plain.
    pub(crate) fn plain_at_tail(&self, token: &MarkdownToken) -> bool {
        self.plain_open_fence
            && self.content.get(token.source.end..).is_some_and(|rest| {
                rest.bytes()
                    .all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
            })
    }
}
