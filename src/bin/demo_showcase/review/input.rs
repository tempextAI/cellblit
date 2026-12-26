use cellblit::input::{KeyCode, KeyEvent, KeyModifiers};

use super::actions::{
    ActionArguments, ActionValue, ReviewCommand, ReviewFocus, ReviewPresentation, SearchScope,
};
use super::frame::search_draft_preview;
use super::reload::sync_controller_from_model;
use super::screen::ReviewFallback;
use super::{ReviewScreen, ReviewScreenError};

impl ReviewScreen {
    pub fn handle_search_key(&mut self, key: &KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                if let Some(ready) = self.ready.as_mut() {
                    let submitted = ready.model.search_query().to_owned();
                    ready.model.search_editor_mut().cancel(&submitted);
                }
                self.search_editing = false;
                self.state_marker("search-cancel");
            }
            KeyCode::Backspace => {
                if let Some(ready) = self.ready.as_mut() {
                    ready.model.search_editor_mut().backspace();
                    self.state_marker("search-edit");
                }
            }
            KeyCode::Enter => {
                let search = self.ready.as_ref().map(|ready| {
                    (
                        ready.model.search_editor().draft().to_owned(),
                        ready.model.search_scope(),
                    )
                });
                if let Some((query, scope)) = search
                    && self.submit_search(query, scope).is_ok()
                {
                    self.search_editing = false;
                    self.state_marker("search-submit");
                }
            }
            KeyCode::Char(value)
                if !value.is_control()
                    && !key.modifiers.intersects(
                        KeyModifiers::CTRL
                            | KeyModifiers::ALT
                            | KeyModifiers::SUPER
                            | KeyModifiers::HYPER
                            | KeyModifiers::META,
                    ) =>
            {
                if let Some(ready) = self.ready.as_mut() {
                    let mut encoded = [0_u8; 4];
                    let text = value.encode_utf8(&mut encoded);
                    if ready.model.search_editor_mut().insert(text).is_ok() {
                        self.state_marker("search-edit");
                    }
                }
            }
            _ => {}
        }
    }

    pub fn submit_search(
        &mut self,
        query: String,
        scope: SearchScope,
    ) -> Result<(), ReviewScreenError> {
        if query.is_empty() {
            let ready = self.ready.as_mut().ok_or(ReviewScreenError::InvalidState)?;
            ready.model.apply(&ReviewCommand::Search { query, scope })?;
            sync_controller_from_model(ready)?;
            return Ok(());
        }

        let mut arguments = ActionArguments::new();
        arguments.insert("query".to_owned(), ActionValue::String(query));
        arguments.insert(
            "scope".to_owned(),
            ActionValue::String(search_scope_label(scope).to_owned()),
        );
        self.dispatch("review.search", arguments)?;
        Ok(())
    }

    pub fn status_notice(&self) -> Option<String> {
        let search = self.search_editing.then(|| {
            let draft = self
                .ready
                .as_ref()
                .map_or("", |ready| ready.model.search_editor().draft());
            format!("search /{}", search_draft_preview(draft))
        });
        if self.pending_reload.is_some() {
            return Some(search.map_or_else(
                || "reloading".to_owned(),
                |search| format!("reloading; {search}"),
            ));
        }
        match (self.fallback, search) {
            (Some(ReviewFallback::SourceReload), Some(search)) => {
                Some(format!("reload failed; {search}"))
            }
            (Some(ReviewFallback::SourceReload), None) => Some("reload failed".to_owned()),
            (_, Some(search)) => Some(search),
            _ => None,
        }
    }

    pub fn key_action(&mut self, key: &KeyEvent) -> Option<(&'static str, ActionArguments)> {
        if plain_key(key, KeyCode::Esc) {
            return Some(("review.close", ActionArguments::new()));
        }
        if plain_char(key, '/') {
            let ready = self.ready.as_mut()?;
            if ready.model.presentation() == ReviewPresentation::StatusOnly {
                return None;
            }
            let submitted = ready.model.search_query().to_owned();
            ready.model.search_editor_mut().cancel(&submitted);
            self.search_editing = true;
            self.state_marker("search-start");
            return None;
        }
        let action = if exact_modifiers(key, KeyCode::Char('1'), KeyModifiers::ALT) {
            "review.focus-tree"
        } else if exact_modifiers(key, KeyCode::Char('2'), KeyModifiers::ALT) {
            "review.focus-diff"
        } else if plain_key(key, KeyCode::Down) {
            "review.tree-next"
        } else if plain_key(key, KeyCode::Up) {
            "review.tree-previous"
        } else if plain_char(key, ' ') {
            "review.tree-toggle"
        } else if plain_key(key, KeyCode::Enter) {
            "review.tree-open"
        } else if plain_char(key, 'n') {
            "review.search-next"
        } else if key.code == KeyCode::Char('N')
            && (key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT)
        {
            "review.search-previous"
        } else if plain_char(key, ']') {
            "review.diff-next-hunk"
        } else if plain_char(key, '[') {
            "review.diff-previous-hunk"
        } else if plain_char(key, 'k') {
            "review.scroll-up"
        } else if plain_char(key, 'j') {
            "review.scroll-down"
        } else if plain_key(key, KeyCode::PageUp) {
            "review.page-up"
        } else if plain_key(key, KeyCode::PageDown) {
            "review.page-down"
        } else if plain_key(key, KeyCode::Tab) {
            "review.compact-next-tab"
        } else if plain_key(key, KeyCode::BackTab)
            || exact_modifiers(key, KeyCode::Tab, KeyModifiers::SHIFT)
        {
            "review.compact-previous-tab"
        } else if exact_modifiers(key, KeyCode::Char('1'), KeyModifiers::CTRL)
            || exact_modifiers(key, KeyCode::Char('2'), KeyModifiers::CTRL)
            || exact_modifiers(key, KeyCode::Char('3'), KeyModifiers::CTRL)
        {
            let tab = match key.code {
                KeyCode::Char('1') => "tree",
                KeyCode::Char('2') => "diff",
                _ => "review",
            };
            let mut arguments = ActionArguments::new();
            arguments.insert("tab".to_owned(), ActionValue::String(tab.to_owned()));
            return Some(("review.compact-set-tab", arguments));
        } else if exact_modifiers(key, KeyCode::Char('l'), KeyModifiers::CTRL) {
            let mut arguments = ActionArguments::new();
            arguments.insert(
                "scope".to_owned(),
                ActionValue::String("all-changed-files".to_owned()),
            );
            return Some(("review.source-reload", arguments));
        } else if plain_char(key, 'a') || plain_char(key, 'r') || plain_char(key, 'x') {
            let anchor = self
                .ready
                .as_ref()?
                .model
                .source_anchor()?
                .spelling()
                .to_owned();
            let mut arguments = ActionArguments::new();
            arguments.insert("anchor".to_owned(), ActionValue::String(anchor));
            let action = match key.code {
                KeyCode::Char('a') => "review.hunk-accept",
                KeyCode::Char('r') => "review.hunk-reject",
                _ => "review.hunk-clear-decision",
            };
            return Some((action, arguments));
        } else {
            return None;
        };

        let mut arguments = ActionArguments::new();
        if matches!(action, "review.tree-next" | "review.tree-previous") {
            arguments.insert("extend_selection".to_owned(), ActionValue::Bool(false));
        } else if matches!(action, "review.scroll-up" | "review.scroll-down") {
            arguments.insert("rows".to_owned(), ActionValue::Unsigned(1));
        }
        Some((action, arguments))
    }
}

pub(super) const fn presentation_label(presentation: ReviewPresentation) -> &'static str {
    match presentation {
        ReviewPresentation::StatusOnly => "status-only",
        ReviewPresentation::Compact => "compact",
        ReviewPresentation::Unified => "unified",
    }
}

pub(super) const fn focus_label(focus: ReviewFocus) -> &'static str {
    match focus {
        ReviewFocus::Tree => "tree",
        ReviewFocus::Diff => "diff",
    }
}

pub(super) const fn search_scope_label(scope: SearchScope) -> &'static str {
    match scope {
        SearchScope::Tree => "tree",
        SearchScope::Diff => "diff",
        SearchScope::All => "all",
    }
}

pub(super) fn plain_key(key: &KeyEvent, code: KeyCode) -> bool {
    key.code == code && key.modifiers.is_empty()
}

pub(super) fn plain_char(key: &KeyEvent, value: char) -> bool {
    plain_key(key, KeyCode::Char(value))
}

pub(super) fn exact_modifiers(key: &KeyEvent, code: KeyCode, modifiers: KeyModifiers) -> bool {
    key.code == code && key.modifiers == modifiers
}
