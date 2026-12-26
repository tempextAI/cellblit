use super::{MarkdownRenderNode, MarkdownRenderable, MarkdownToken, block_state, markdown_blocks};

impl MarkdownRenderable {
    /// How many leading [`block_states`](Self::block_states) a streaming
    /// update treats as final: all but the last two while streaming, all
    /// otherwise, as upstream's first parse gives.
    #[must_use]
    pub fn stable_block_count(&self) -> usize {
        let blocks = self.offered_blocks();
        let tokens = self.ensure_parsed_tokens();
        block_state::stable_block_count_of(&tokens, &blocks, self.streaming)
    }

    pub(crate) fn offered_blocks(&self) -> Vec<MarkdownToken> {
        let scoped = (self.render_node.as_ref()).is_some_and(MarkdownRenderNode::is_scoped);
        markdown_blocks(&self.content, self.top_level(), scoped)
    }
}
