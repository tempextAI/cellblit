use cellblit::unicode::{grapheme_indices, graphemes};

use super::{
    MAX_SEARCH_BYTES, MAX_SEARCH_GRAPHEMES, ModelError, ReviewCommand, SEARCH_ACTION_ID,
    SearchScope,
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchEdit {
    pub(super) draft: String,
}

impl SearchEdit {
    pub fn draft(&self) -> &str {
        &self.draft
    }

    pub fn insert(&mut self, text: &str) -> Result<(), ModelError> {
        let mut candidate = self.draft.clone();
        candidate.push_str(text);
        if graphemes(&candidate).count() > MAX_SEARCH_GRAPHEMES {
            return Err(ModelError::SearchBoundExceeded("graphemes"));
        }
        if candidate.len() > MAX_SEARCH_BYTES {
            return Err(ModelError::SearchBoundExceeded("bytes"));
        }
        self.draft = candidate;
        Ok(())
    }

    /// Removes exactly one grapheme cluster from the end.
    pub fn backspace(&mut self) {
        if let Some((boundary, _)) = grapheme_indices(&self.draft).last() {
            self.draft.truncate(boundary);
        }
    }

    /// Enter submits the draft to `review.search` as a typed command.
    pub fn submit(&self, scope: SearchScope) -> Result<(&'static str, ReviewCommand), ModelError> {
        if graphemes(&self.draft).count() > MAX_SEARCH_GRAPHEMES {
            return Err(ModelError::SearchBoundExceeded("graphemes"));
        }
        if self.draft.len() > MAX_SEARCH_BYTES {
            return Err(ModelError::SearchBoundExceeded("bytes"));
        }
        Ok((
            SEARCH_ACTION_ID,
            ReviewCommand::Search {
                query: self.draft.clone(),
                scope,
            },
        ))
    }

    /// Escape cancels editing and restores the last submitted query.
    pub fn cancel(&mut self, submitted: &str) {
        submitted.clone_into(&mut self.draft);
    }
}
