use std::error::Error;
use std::fmt;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Receiver;

use cellblit::input::{Event, KeyCode};
use cellblit::{CellContent, GraphemePool, OptimizedBuffer, Rect, Rgba};

use super::REVIEW_SOURCE_LIMITS;
use super::actions::{ActionArguments, ActionController, ActionError, RegistryError};
use super::frame::{append_semantic_rows, frame_from_model, pane_viewports, push_json_string};
use super::input::{focus_label, plain_key, presentation_label};
use super::model::{ModelError, ReviewModel};
use super::reload::{controller_from_model, source_request, sync_controller_from_model};
use super::render::{self, PaneViewports, ReviewRenderError, RowViewport};
use super::source::{
    CancellationToken, InvocationId, ReloadCandidate, ReviewArtifactV1, ReviewSourceError,
    ReviewSourceProvider, ShowcaseGitSourceAdapter, WorkspaceId, accept_reload,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ReviewFallback {
    InitialSourceLoad,
    SourceReload,
    Render,
}

impl ReviewFallback {
    pub const fn label(self) -> &'static str {
        match self {
            Self::InitialSourceLoad => "source-load-failed",
            Self::SourceReload => "source-reload-failed",
            Self::Render => "render-failed",
        }
    }
}

pub struct ReadyReview {
    pub workspace_id: WorkspaceId,
    pub provider: Arc<ShowcaseGitSourceAdapter>,
    pub artifact: ReviewArtifactV1,
    pub controller: ActionController,
    pub model: ReviewModel,
}

/// Application-owned boundary for the default-off PRS-V1 surface.
pub struct ReviewScreen {
    pub ready: Option<ReadyReview>,
    pub(super) fallback: Option<ReviewFallback>,
    pub fallback_visible: bool,
    pub width: usize,
    pub height: usize,
    pub next_invocation_id: u64,
    pub search_editing: bool,
    pub pending_reload: Option<PendingReload>,
}

/// A source reload running on a worker thread. The frame loop polls it with
/// [`ReviewScreen::poll_reload`], so the source load never blocks key
/// handling. The model and controller allow only one reload in flight.
pub struct PendingReload {
    pub invocation_id: u64,
    pub generation: u64,
    pub expected_revision: u64,
    pub cancellation: CancellationToken,
    pub receiver: Receiver<Result<ReloadCandidate, ReviewSourceError>>,
}

impl Drop for ReviewScreen {
    fn drop(&mut self) {
        if let Some(pending) = self.pending_reload.take() {
            pending.cancellation.cancel();
        }
    }
}

impl fmt::Debug for ReviewScreen {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ReviewScreen")
            .field("ready", &self.ready.is_some())
            .field("fallback", &self.fallback)
            .field("fallback_visible", &self.fallback_visible)
            .field("visible", &self.visible())
            .field("width", &self.width)
            .field("height", &self.height)
            .field("next_invocation_id", &self.next_invocation_id)
            .field("search_editing", &self.search_editing)
            .field("reloading", &self.pending_reload.is_some())
            .finish()
    }
}

#[derive(Debug)]
pub enum ReviewScreenError {
    Action,
    Formatting(fmt::Error),
    Model,
    Registry,
    Render,
    Source(String),
    InvalidState,
    InvocationOverflow,
}

impl ReviewScreenError {
    pub const fn category(&self) -> &str {
        match self {
            Self::Action => "review action failed",
            Self::Formatting(_) => "review JSON formatting failed",
            Self::Model => "review model failed",
            Self::Registry => "review action registry failed",
            Self::Render => "review rendering failed",
            Self::Source(category) => category.as_str(),
            Self::InvalidState => "review state is unavailable",
            Self::InvocationOverflow => "review invocation limit reached",
        }
    }
}

impl fmt::Display for ReviewScreenError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.category())
    }
}

impl Error for ReviewScreenError {}

impl From<ActionError> for ReviewScreenError {
    fn from(_error: ActionError) -> Self {
        Self::Action
    }
}

impl From<fmt::Error> for ReviewScreenError {
    fn from(error: fmt::Error) -> Self {
        Self::Formatting(error)
    }
}

impl From<ModelError> for ReviewScreenError {
    fn from(_error: ModelError) -> Self {
        Self::Model
    }
}

impl From<RegistryError> for ReviewScreenError {
    fn from(_error: RegistryError) -> Self {
        Self::Registry
    }
}

impl From<ReviewRenderError> for ReviewScreenError {
    fn from(_error: ReviewRenderError) -> Self {
        Self::Render
    }
}

impl From<ReviewSourceError> for ReviewScreenError {
    fn from(error: ReviewSourceError) -> Self {
        let category = match error {
            ReviewSourceError::InvalidLimits
            | ReviewSourceError::InvalidMetadata(_)
            | ReviewSourceError::InvalidPath(_) => "review source is invalid".to_owned(),
            ReviewSourceError::NonCanonicalRoot(_) => "repository root is not canonical".to_owned(),
            ReviewSourceError::SymlinkRejected(_) => "repository symlink is rejected".to_owned(),
            ReviewSourceError::Escape(_) => "repository path escaped its root".to_owned(),
            ReviewSourceError::BoundExceeded(_) => "review source bound exceeded".to_owned(),
            #[cfg(not(unix))]
            ReviewSourceError::UnsupportedPlatform(_) => {
                "review source platform is unsupported".to_owned()
            }
            ReviewSourceError::UnsupportedObjectFormat(_) => {
                "repository object format is unsupported".to_owned()
            }
            ReviewSourceError::DigestMismatch => "review source digest mismatch".to_owned(),
            ReviewSourceError::Timeout => "review source timed out".to_owned(),
            ReviewSourceError::Cancelled => "review source was cancelled".to_owned(),
            ReviewSourceError::Process(_) => "review source process failed".to_owned(),
            ReviewSourceError::Parse(reason) => {
                format!("review source parse failed: {reason}")
            }
            ReviewSourceError::StaleInvocation | ReviewSourceError::StaleRevision => {
                "review source result is stale".to_owned()
            }
            ReviewSourceError::Io(_) => "review source I/O failed".to_owned(),
        };
        Self::Source(category)
    }
}

impl ReviewScreen {
    pub fn from_canonical_root(
        canonical_root: PathBuf,
        width: u32,
        height: u32,
    ) -> Result<Self, ReviewScreenError> {
        let width = usize::try_from(width).map_err(|_| ReviewScreenError::InvalidState)?;
        let height = usize::try_from(height).map_err(|_| ReviewScreenError::InvalidState)?;
        let workspace_id = WorkspaceId::new("demo-showcase")?;
        let provider = ShowcaseGitSourceAdapter::new(workspace_id.clone(), canonical_root, None)?;
        let invocation_id = InvocationId::new(1)?;
        let request = source_request(workspace_id.clone(), invocation_id, 0);
        let candidate = provider.load(&request)?;
        let artifact = accept_reload(None, invocation_id, &candidate, REVIEW_SOURCE_LIMITS)?;
        let page_rows = height.saturating_sub(3).max(1);
        let model = ReviewModel::from_artifact(&artifact, width, height, page_rows);
        let controller = controller_from_model(&model, page_rows);
        let screen = Self {
            ready: Some(ReadyReview {
                workspace_id,
                provider: Arc::new(provider),
                artifact,
                controller,
                model,
            }),
            fallback: None,
            fallback_visible: false,
            width,
            height,
            next_invocation_id: 2,
            search_editing: false,
            pending_reload: None,
        };
        screen.state_marker("ready");
        Ok(screen)
    }

    pub fn unavailable(width: u32, height: u32) -> Self {
        let screen = Self {
            ready: None,
            fallback: Some(ReviewFallback::InitialSourceLoad),
            fallback_visible: false,
            width: width as usize,
            height: height as usize,
            next_invocation_id: 1,
            search_editing: false,
            pending_reload: None,
        };
        screen.state_marker("ready");
        screen
    }

    pub fn valid_artifact(&self) -> bool {
        self.ready.is_some() && self.fallback != Some(ReviewFallback::InitialSourceLoad)
    }

    pub fn visible(&self) -> bool {
        self.ready
            .as_ref()
            .is_some_and(|ready| ready.model.visible())
            || (self.ready.is_none() && self.fallback_visible)
    }

    pub fn show(&mut self) {
        if let Some(ready) = self.ready.as_ref()
            && !ready.model.visible()
        {
            if self
                .dispatch("review.toggle", ActionArguments::new())
                .is_err()
            {
                self.fallback = Some(ReviewFallback::Render);
            }
        } else if self.ready.is_none() {
            self.fallback_visible = true;
        }
        self.state_marker("show");
    }

    /// Returns true when review owns the event and the showcase must not act.
    pub fn handle_event(&mut self, event: &Event) -> bool {
        let Event::Key(key) = event else {
            return self.visible() && matches!(event, Event::Mouse(_) | Event::Paste(_));
        };

        if plain_key(key, KeyCode::F(6)) {
            if self.ready.is_some() {
                if self
                    .dispatch("review.toggle", ActionArguments::new())
                    .is_ok()
                {
                    self.search_editing = false;
                    self.state_marker("toggle");
                }
            } else {
                self.fallback_visible = !self.fallback_visible;
                self.state_marker("toggle");
            }
            return true;
        }
        if !self.visible() {
            return false;
        }
        if self.ready.is_none() && plain_key(key, KeyCode::Esc) {
            self.fallback_visible = false;
            self.search_editing = false;
            self.state_marker("review.close");
            return true;
        }
        if self.search_editing {
            self.handle_search_key(key);
            return true;
        }

        let action = self.key_action(key);
        if let Some((action_id, arguments)) = action
            && self.dispatch(action_id, arguments).is_ok()
        {
            self.state_marker(action_id);
        }
        true
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.width = width as usize;
        self.height = height as usize;
        let page_rows = self.height.saturating_sub(3).max(1);
        if let Some(ready) = self.ready.as_mut() {
            ready.model.resize(self.width, self.height);
            ready
                .controller
                .resize(ready.model.presentation(), page_rows);
            if sync_controller_from_model(ready).is_err() {
                self.fallback = Some(ReviewFallback::SourceReload);
            }
        }
        self.state_marker("resize");
    }

    pub fn render(
        &self,
        buffer: &mut OptimizedBuffer,
        pool: &mut GraphemePool,
    ) -> Result<(), ReviewScreenError> {
        buffer.clear_with_pool(pool, Rgba::BLACK);
        let notice = self.status_notice();
        let frame = if self.fallback == Some(ReviewFallback::InitialSourceLoad) {
            self.fallback_frame(ReviewFallback::InitialSourceLoad)
        } else {
            let ready = self.ready.as_ref().ok_or(ReviewScreenError::InvalidState)?;
            frame_from_model(&ready.model, notice.as_deref())?
        };
        let viewports = self.ready.as_ref().map_or_else(
            || PaneViewports::same(RowViewport::from_start(0)),
            |ready| pane_viewports(&ready.model, buffer.height() as usize),
        );
        render::render_review_frame_with_pool_panes(
            buffer,
            pool,
            Rect::new(0, 0, buffer.width(), buffer.height()),
            &frame,
            viewports,
        )?;
        Ok(())
    }

    pub fn render_error_fallback(&self, buffer: &mut OptimizedBuffer, pool: &mut GraphemePool) {
        buffer.clear_with_pool(pool, Rgba::BLACK);
        let frame = self.fallback_frame(ReviewFallback::Render);
        match render::render_review_frame_with_pool(
            buffer,
            pool,
            Rect::new(0, 0, buffer.width(), buffer.height()),
            &frame,
            RowViewport::from_start(0),
        ) {
            Ok(()) | Err(_) => {}
        }
    }

    pub fn headless_json(
        &self,
        buffer: &OptimizedBuffer,
        pool: &GraphemePool,
    ) -> Result<String, ReviewScreenError> {
        if !self.valid_artifact() || !self.visible() || self.fallback.is_some() {
            return Err(ReviewScreenError::InvalidState);
        }
        let ready = self.ready.as_ref().ok_or(ReviewScreenError::InvalidState)?;
        let model = &ready.model;
        let status = model.status_header();
        let mut output = String::new();
        output.push_str("{\"schema\":\"genesis.review.headless.v1\",\"size\":{");
        write!(
            &mut output,
            "\"width\":{},\"height\":{}",
            buffer.width(),
            buffer.height()
        )?;
        output.push_str("},\"presentation\":");
        push_json_string(&mut output, presentation_label(model.presentation()));
        output.push_str(",\"resolved_base_identity\":");
        push_json_string(&mut output, &status.base);
        output.push_str(",\"target_descriptor\":");
        push_json_string(&mut output, &status.target);
        output.push_str(",\"target_artifact_identity\":");
        push_json_string(&mut output, &status.artifact);
        write!(
            &mut output,
            ",\"source_revision\":{},\"active_file\":",
            model.source_revision()
        )?;
        if let Some(path) = model.active_file() {
            push_json_string(&mut output, path.as_str());
        } else {
            output.push_str("null");
        }
        output.push_str(",\"focus\":");
        push_json_string(&mut output, focus_label(model.focus()));
        output.push_str(",\"semantic_rows\":[");
        append_semantic_rows(&mut output, model);
        output.push_str("],\"cells\":[");
        for (index, (x, y, cell)) in buffer.iter_cells().enumerate() {
            if index > 0 {
                output.push(',');
            }
            let text = match cell.content {
                CellContent::Char(value) => value.to_string(),
                CellContent::Grapheme(id) => pool
                    .get(id)
                    .ok_or(ReviewScreenError::InvalidState)?
                    .to_owned(),
                CellContent::Empty => " ".to_owned(),
                CellContent::Continuation => String::new(),
            };
            let (fr, fg, fb, fa) = cell.fg.to_rgba_u8();
            let (br, bg, bb, ba) = cell.bg.to_rgba_u8();
            write!(&mut output, "{{\"x\":{x},\"y\":{y},\"text\":")?;
            push_json_string(&mut output, &text);
            write!(
                &mut output,
                ",\"fg\":[{fr},{fg},{fb},{fa}],\"bg\":[{br},{bg},{bb},{ba}],\"attributes\":{}}}",
                cell.attributes.bits()
            )?;
        }
        output.push_str("]}");
        Ok(output)
    }
}
