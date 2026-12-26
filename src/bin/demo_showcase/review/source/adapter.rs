use super::{
    CancellationToken, ConfinedRoot, Instant, Path, PathBuf, ReloadCandidate, ReviewComparisonV1,
    ReviewRevisionV1, ReviewSourceError, ReviewSourceLimitsV1, ReviewSourceProvider,
    ReviewSourceRequestV1, TRUSTED_GIT_CANDIDATES, WorkspaceId, append_untracked,
    ensure_request_active, git_output_path, git_text_line, has_symlink_component, make_artifact,
    object_hex_len, parse_patch_for_request, remaining_limits, resolve_git_program, run_bounded,
    sanitized_git_command, validate_object_id,
};

#[cfg(test)]
use std::sync::Mutex;

#[cfg(test)]
type PostHeadResolutionHook = Box<dyn Fn() -> Result<(), ReviewSourceError> + Send>;

pub struct ShowcaseGitSourceAdapter {
    pub workspace_id: WorkspaceId,
    pub root: PathBuf,
    pub git_program: PathBuf,
    pub confined_root: ConfinedRoot,
    #[cfg(test)]
    post_head_resolution: Mutex<Option<PostHeadResolutionHook>>,
}
impl ShowcaseGitSourceAdapter {
    pub fn new(
        workspace_id: WorkspaceId,
        canonical_root: PathBuf,
        git_program_override: Option<&Path>,
    ) -> Result<Self, ReviewSourceError> {
        Self::new_with_git_candidates(
            workspace_id,
            canonical_root,
            git_program_override,
            TRUSTED_GIT_CANDIDATES,
        )
    }

    pub fn new_with_git_candidates(
        workspace_id: WorkspaceId,
        canonical_root: PathBuf,
        git_program_override: Option<&Path>,
        git_candidates: &[&str],
    ) -> Result<Self, ReviewSourceError> {
        if !canonical_root.is_absolute() {
            return Err(ReviewSourceError::NonCanonicalRoot(canonical_root));
        }
        let resolved = canonical_root.canonicalize()?;
        // Strict spelling comparison: `Path` equality normalizes trailing
        // separators, so a canonical root must match byte for byte.
        if canonical_root.as_os_str() != resolved.as_os_str() {
            return Err(if has_symlink_component(&canonical_root)? {
                ReviewSourceError::SymlinkRejected(canonical_root)
            } else {
                ReviewSourceError::NonCanonicalRoot(canonical_root)
            });
        }
        if !resolved.is_dir() {
            return Err(ReviewSourceError::InvalidMetadata("repository root"));
        }
        let git_program = resolve_git_program(git_program_override, git_candidates)?;
        let confined_root = ConfinedRoot::open(&resolved)?;
        Ok(Self {
            workspace_id,
            root: resolved,
            git_program,
            confined_root,
            #[cfg(test)]
            post_head_resolution: Mutex::new(None),
        })
    }

    #[cfg(test)]
    pub fn new_without_git_candidates(
        workspace_id: WorkspaceId,
        canonical_root: PathBuf,
    ) -> Result<Self, ReviewSourceError> {
        Self::new_with_git_candidates(workspace_id, canonical_root, None, &[])
    }

    /// Installs a test-only hook that runs after base resolution and before
    /// the diff, proving that a commit landing between the two cannot move the
    /// candidate base.
    #[cfg(test)]
    pub fn set_post_head_resolution(
        &self,
        hook: Box<dyn Fn() -> Result<(), ReviewSourceError> + Send>,
    ) -> Result<(), ReviewSourceError> {
        *self
            .post_head_resolution
            .lock()
            .map_err(|_| ReviewSourceError::Process("head hook lock".to_owned()))? = Some(hook);
        Ok(())
    }
    #[cfg(test)]
    pub fn run_post_head_resolution(&self) -> Result<(), ReviewSourceError> {
        {
            let guard = self
                .post_head_resolution
                .lock()
                .map_err(|_| ReviewSourceError::Process("head hook lock".to_owned()))?;
            if let Some(hook) = guard.as_ref() {
                hook()?;
            }
        }
        Ok(())
    }

    pub fn git(
        &self,
        arguments: &[&str],
        limits: ReviewSourceLimitsV1,
        cancellation: &CancellationToken,
    ) -> Result<Vec<u8>, ReviewSourceError> {
        let mut child = sanitized_git_command(
            &self.git_program,
            &self.confined_root,
            &self.root,
            arguments,
        )?
        .spawn()?;
        run_bounded(&mut child, limits, cancellation)
    }

    /// The sanitized repository root check: `rev-parse --show-toplevel` must
    /// canonicalize exactly to the adapter root before any source loading.
    pub fn verify_root(
        &self,
        limits: ReviewSourceLimitsV1,
        cancellation: &CancellationToken,
    ) -> Result<(), ReviewSourceError> {
        let bytes = self.git(&["rev-parse", "--show-toplevel"], limits, cancellation)?;
        let toplevel = git_output_path(&bytes)?.canonicalize()?;
        if toplevel != self.root {
            return Err(ReviewSourceError::NonCanonicalRoot(toplevel));
        }
        Ok(())
    }

    pub fn object_format(
        &self,
        limits: ReviewSourceLimitsV1,
        cancellation: &CancellationToken,
    ) -> Result<usize, ReviewSourceError> {
        let bytes = self.git(&["rev-parse", "--show-object-format"], limits, cancellation)?;
        let value = git_text_line(&bytes, "object format utf-8")?;
        object_hex_len(value)
    }

    pub fn resolve_base(
        &self,
        hex_len: usize,
        limits: ReviewSourceLimitsV1,
        cancellation: &CancellationToken,
    ) -> Result<String, ReviewSourceError> {
        let bytes = self.git(
            &["rev-parse", "--verify", "HEAD^{commit}"],
            limits,
            cancellation,
        )?;
        let value = git_text_line(&bytes, "base identity utf-8")?;
        validate_object_id(value, hex_len)?;
        Ok(value.to_owned())
    }
}
impl ReviewSourceProvider for ShowcaseGitSourceAdapter {
    fn load(&self, request: &ReviewSourceRequestV1) -> Result<ReloadCandidate, ReviewSourceError> {
        let started = Instant::now();
        request.limits.validate()?;
        if request.cancellation.cancelled() {
            return Err(ReviewSourceError::Cancelled);
        }
        if request.invocation_id.0 == 0 {
            return Err(ReviewSourceError::InvalidMetadata("invocation id"));
        }
        if request.workspace_id != self.workspace_id {
            return Err(ReviewSourceError::InvalidMetadata("workspace id"));
        }
        if !matches!(request.comparison.target, ReviewRevisionV1::WorkingTree) {
            return Err(ReviewSourceError::InvalidMetadata("target"));
        }
        if !matches!(&request.comparison.base, ReviewRevisionV1::GitObject(value) if value == "HEAD")
        {
            return Err(ReviewSourceError::InvalidMetadata("base"));
        }
        self.verify_root(
            remaining_limits(request.limits, started)?,
            &request.cancellation,
        )?;
        let hex_len = self.object_format(
            remaining_limits(request.limits, started)?,
            &request.cancellation,
        )?;
        let base = self.resolve_base(
            hex_len,
            remaining_limits(request.limits, started)?,
            &request.cancellation,
        )?;
        #[cfg(test)]
        self.run_post_head_resolution()?;
        ensure_request_active(request.limits, started, &request.cancellation)?;
        // Diff against the exact resolved object, never symbolic HEAD.
        let diff_output = self.git(
            &[
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                "--no-relative",
                "--src-prefix=a/",
                "--dst-prefix=b/",
                "--diff-algorithm=default",
                "--no-indent-heuristic",
                "--unified=3",
                "--find-renames=50%",
                &base,
                "--",
            ],
            remaining_limits(request.limits, started)?,
            &request.cancellation,
        )?;
        ensure_request_active(request.limits, started, &request.cancellation)?;
        let mut files = parse_patch_for_request(
            &diff_output,
            &self.root,
            request.limits,
            started,
            &request.cancellation,
        )?;
        ensure_request_active(request.limits, started, &request.cancellation)?;
        let untracked_output = self.git(
            &["ls-files", "--others", "--exclude-standard", "-z"],
            remaining_limits(request.limits, started)?,
            &request.cancellation,
        )?;
        ensure_request_active(request.limits, started, &request.cancellation)?;
        append_untracked(
            &untracked_output,
            &self.root,
            &self.confined_root,
            request.limits,
            started,
            &request.cancellation,
            &mut files,
        )?;
        ensure_request_active(request.limits, started, &request.cancellation)?;
        let next_revision = request
            .expected_source_revision
            .checked_add(1)
            .ok_or(ReviewSourceError::InvalidMetadata("source revision"))?;
        let artifact = make_artifact(
            ReviewComparisonV1 {
                base: ReviewRevisionV1::GitObject(base),
                target: ReviewRevisionV1::WorkingTree,
            },
            files,
            next_revision,
            request.limits,
        )?;
        ensure_request_active(request.limits, started, &request.cancellation)?;
        Ok(ReloadCandidate {
            invocation_id: request.invocation_id,
            expected_source_revision: request.expected_source_revision,
            artifact,
        })
    }
}
