//! Bounded local-pane Kitty file transfer (`t=f`) state machine and staging
//! manager.
//!
//! Mirrors upstream `packages/native/src/kitty-transport.zig`:
//! - Only local, non-tmux Kitty terminals are eligible (`remote == false`,
//!   `caps.tmux == false`, `caps.kitty_graphics == true`). Remote/SSH panes
//!   and tmux panes stay on inline transfer (`Unsupported`), avoiding remote
//!   host path mismatches.
//! - Probes file-medium support first via `a=q,f=32,s=1,v=1,t=f;<b64path>`
//!   (without `q=2` suppression) and waits for `\x1b_Gi=<probe>;OK\x1b\\`.
//! - Enforces upstream pending bounds: at most 8 pending files, 64 MiB total
//!   staged bytes, and a 5 s default timeout.
//! - Cleans up all staged files deterministically on acknowledgement, timeout,
//!   `cancel_kitty_image_transport`, and `Drop`.

#![forbid(unsafe_code)]

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::renderer::FrameSideband;
use crate::retained::renderer::{
    KittyFileTransportState, KittyImageTransport, KittyImageTransportFallback,
};
use crate::terminal::TerminalResponse;
use crate::terminal::graphics::{
    Encoder, ImageId, KittyMedium, KittyPayloadFormat, Protocol, Transport,
};

/// Upstream maximum simultaneous pending Kitty `t=f` transfer files
/// (`packages/native/src/kitty-transport.zig`).
pub const KITTY_FILE_MAX_PENDING_FILES: usize = 8;

/// Upstream maximum cumulative pending Kitty `t=f` transfer bytes (64 MiB).
pub const KITTY_FILE_MAX_PENDING_BYTES: usize = 64 * 1024 * 1024;

/// Upstream default timeout (5 s) for Kitty `t=f` capability probes and
/// pending staged files.
pub const KITTY_FILE_DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);

/// Dedicated Kitty image ID used for the local-pane `a=q,t=f` capability
/// probe, chosen away from the direct probe (`i=31`) and low sequential IDs.
pub use crate::terminal::graphics::KITTY_FILE_PROBE_IMAGE_ID;

/// 1 x 1 opaque pixel (4 bytes) written for the `a=q,f=32,s=1,v=1,t=f` probe.
const PROBE_RGBA_1X1: [u8; 4] = [0xff, 0x00, 0x00, 0xff];

/// Host platform support class for local-pane Kitty file transport (`t=f`).
///
/// Upstream (`anomalyco/opentui` `#2230` / `packages/native/src/kitty-transport.zig`)
/// refuses Kitty file transport on Windows before writing any probe file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KittyFileTransportPlatform {
    /// Unix-like host with local temporary file paths.
    Unix,
    /// Windows host where Kitty `t=f` probes are refused.
    Windows,
}

impl KittyFileTransportPlatform {
    /// Active compile-time host platform.
    #[must_use]
    pub const fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else {
            Self::Unix
        }
    }
}

/// Whether the current platform supports local-pane Kitty file transport (`t=f`).
#[must_use]
pub const fn kitty_file_transport_platform_supported() -> bool {
    matches!(
        KittyFileTransportPlatform::current(),
        KittyFileTransportPlatform::Unix
    )
}

/// Determine whether a terminal-backed session is eligible for local-pane
/// Kitty `t=f` file transport probes.
#[must_use]
pub const fn kitty_file_transport_eligible(
    platform: KittyFileTransportPlatform,
    remote: bool,
    tmux: bool,
    kitty_graphics: bool,
) -> bool {
    matches!(platform, KittyFileTransportPlatform::Unix) && !remote && !tmux && kitty_graphics
}

static NEXT_TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug)]
struct PendingFile {
    image_id: u32,
    path: PathBuf,
    byte_len: usize,
    created_at: Instant,
}

impl PendingFile {
    fn unlink(&self) {
        remove_temp_file(&self.path);
    }
}

fn remove_temp_file(path: &Path) {
    if let Err(err) = std::fs::remove_file(path)
        && err.kind() != std::io::ErrorKind::NotFound
    {
        tracing::debug!(%err, path = %path.display(), "failed to remove Kitty temporary file");
    }
}

/// Manages local-pane Kitty `t=f` probing, bounded file staging, and cleanup.
#[derive(Debug)]
pub struct KittyFileTransport {
    state: KittyFileTransportState,
    timeout: Duration,
    max_pending_files: usize,
    max_pending_bytes: usize,
    temp_dir: Option<PathBuf>,
    probe: Option<PendingFile>,
    pending_probe_sideband: Option<FrameSideband>,
    pending: Vec<PendingFile>,
    pending_bytes: usize,
    last_fallback: Option<KittyImageTransportFallback>,
}

impl KittyFileTransport {
    /// Construct a disabled file transport with upstream default bounds.
    pub(crate) fn new() -> Self {
        Self {
            state: KittyFileTransportState::Disabled,
            timeout: KITTY_FILE_DEFAULT_TIMEOUT,
            max_pending_files: KITTY_FILE_MAX_PENDING_FILES,
            max_pending_bytes: KITTY_FILE_MAX_PENDING_BYTES,
            temp_dir: None,
            probe: None,
            pending_probe_sideband: None,
            pending: Vec::new(),
            pending_bytes: 0,
            last_fallback: None,
        }
    }

    pub(crate) const fn state(&self) -> KittyFileTransportState {
        self.state
    }

    pub(crate) fn pending_files(&self) -> u32 {
        u32::try_from(self.pending.len()).unwrap_or(u32::MAX)
    }

    pub(crate) fn pending_bytes(&self) -> u32 {
        u32::try_from(self.pending_bytes).unwrap_or(u32::MAX)
    }

    pub(crate) fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }

    pub(crate) fn set_temp_dir(&mut self, dir: PathBuf) {
        self.temp_dir = Some(dir);
    }

    pub(crate) fn take_last_fallback(&mut self) -> Option<KittyImageTransportFallback> {
        self.last_fallback.take()
    }

    /// Update state when the caller requests `mode`.
    ///
    /// - Headless (`!terminal`): stays `Disabled` (K4 contract).
    /// - Terminal-backed, ineligible (`remote`, `tmux`, or no `kitty_graphics`):
    ///   transitions `Disabled -> Unsupported`.
    /// - Terminal-backed, eligible local Kitty pane: stages a 1x1 probe file,
    ///   queues the `a=q,f=32,s=1,v=1,t=f` probe command, and enters `Probing`.
    pub(crate) fn on_request(
        &mut self,
        mode: KittyImageTransport,
        terminal: bool,
        eligible_local_kitty: bool,
        now: Instant,
    ) {
        if mode != KittyImageTransport::File || !terminal {
            return;
        }
        if !eligible_local_kitty {
            if self.state == KittyFileTransportState::Disabled {
                self.state = KittyFileTransportState::Unsupported;
            }
            return;
        }
        if self.state != KittyFileTransportState::Disabled {
            return;
        }
        self.begin_probe(now);
    }

    /// Emit any queued `a=q,t=f` probe bytes once (prepended to the next
    /// primitive frame's `before_cells`) and anchor the probe timeout to `now`.
    pub(crate) fn take_probe_sideband(&mut self, now: Instant) -> Option<FrameSideband> {
        let sideband = self.pending_probe_sideband.take()?;
        if let Some(probe) = self.probe.as_mut() {
            probe.created_at = now;
        }
        Some(sideband)
    }

    /// Process a terminal response parsed by `filter_input`.
    ///
    /// Returns `true` when state changed or a staged file was acknowledged so
    /// the renderer can request a redraw.
    pub(crate) fn handle_response(&mut self, response: &TerminalResponse) -> bool {
        let TerminalResponse::KittyGraphicsResponse { id, ok, .. } = response else {
            return false;
        };
        if let Some(probe) = self.probe.as_ref()
            && probe.image_id == *id
        {
            if let Some(finished) = self.probe.take() {
                finished.unlink();
            }
            self.pending_probe_sideband = None;
            self.state = if *ok {
                KittyFileTransportState::Ready
            } else {
                KittyFileTransportState::Unsupported
            };
            return true;
        }
        if let Some(pos) = self.pending.iter().position(|entry| entry.image_id == *id) {
            let entry = self.pending.remove(pos);
            self.pending_bytes = self.pending_bytes.saturating_sub(entry.byte_len);
            entry.unlink();
            if !*ok && self.state == KittyFileTransportState::Ready {
                self.state = KittyFileTransportState::Unsupported;
            }
            return true;
        }
        false
    }

    /// Expire timed-out probe and staged files relative to `now`.
    ///
    /// Returns `true` when the transport state changed.
    pub(crate) fn poll_timeouts(&mut self, now: Instant) -> bool {
        let mut changed = false;
        if self.pending_probe_sideband.is_none()
            && let Some(probe) = self.probe.as_ref()
            && now.saturating_duration_since(probe.created_at) >= self.timeout
        {
            if let Some(expired) = self.probe.take() {
                expired.unlink();
            }
            self.pending_probe_sideband = None;
            if self.state == KittyFileTransportState::Probing {
                self.state = KittyFileTransportState::Timeout;
                changed = true;
            }
        }
        let timeout = self.timeout;
        let mut kept = Vec::with_capacity(self.pending.len());
        for entry in self.pending.drain(..) {
            if now.saturating_duration_since(entry.created_at) >= timeout {
                self.pending_bytes = self.pending_bytes.saturating_sub(entry.byte_len);
                entry.unlink();
            } else {
                kept.push(entry);
            }
        }
        self.pending = kept;
        changed
    }

    /// Cancel pending probe and staged files.
    ///
    /// Preserves the upstream K4 contract: `Unsupported` stays `Unsupported`,
    /// and `Disabled` under a non-`File` request stays `Disabled`.
    pub(crate) fn cancel(&mut self, requested: KittyImageTransport) {
        self.cleanup_all_files();
        self.pending_probe_sideband = None;
        if requested == KittyImageTransport::File
            && matches!(
                self.state,
                KittyFileTransportState::Disabled
                    | KittyFileTransportState::Probing
                    | KittyFileTransportState::Ready
            )
        {
            self.state = KittyFileTransportState::Cancelled;
        }
    }

    /// Stage `payload` into a bounded local temporary file for `image_id` and
    /// return the raw path bytes for [`KittyMedium::File`].
    ///
    /// On any ineligible state, duplicate image, budget overflow, or I/O error,
    /// records the exact fallback reason and returns `None` so the renderable
    /// falls back cleanly to inline transfer.
    pub(crate) fn try_stage_file(
        &mut self,
        image_id: ImageId,
        payload: &[u8],
        now: Instant,
    ) -> Option<Vec<u8>> {
        self.poll_timeouts(now);
        match self.state {
            KittyFileTransportState::Ready => {}
            KittyFileTransportState::Probing => {
                self.last_fallback = Some(KittyImageTransportFallback::NotReady);
                return None;
            }
            KittyFileTransportState::Disabled
            | KittyFileTransportState::Unsupported
            | KittyFileTransportState::Timeout
            | KittyFileTransportState::IoError
            | KittyFileTransportState::Cancelled => {
                self.last_fallback = Some(KittyImageTransportFallback::Unavailable);
                return None;
            }
        }
        if self
            .pending
            .iter()
            .any(|entry| entry.image_id == image_id.get())
        {
            self.last_fallback = Some(KittyImageTransportFallback::Busy);
            return None;
        }
        if self.pending.len() >= self.max_pending_files
            || self
                .pending_bytes
                .checked_add(payload.len())
                .is_none_or(|total| total > self.max_pending_bytes)
        {
            self.last_fallback = Some(KittyImageTransportFallback::Budget);
            return None;
        }
        if let Ok((path, path_bytes)) = self.write_temp_file("img", payload) {
            self.pending_bytes = self.pending_bytes.saturating_add(payload.len());
            self.pending.push(PendingFile {
                image_id: image_id.get(),
                path,
                byte_len: payload.len(),
                created_at: now,
            });
            Some(path_bytes)
        } else {
            self.state = KittyFileTransportState::IoError;
            self.last_fallback = Some(KittyImageTransportFallback::Preparation);
            None
        }
    }

    /// Roll back a just-staged file if encoding its APC frame failed.
    pub(crate) fn abort_staged(&mut self, image_id: ImageId) {
        if let Some(pos) = self
            .pending
            .iter()
            .rposition(|entry| entry.image_id == image_id.get())
        {
            let entry = self.pending.remove(pos);
            self.pending_bytes = self.pending_bytes.saturating_sub(entry.byte_len);
            entry.unlink();
        }
        self.last_fallback = Some(KittyImageTransportFallback::Preparation);
    }

    fn begin_probe(&mut self, now: Instant) {
        let Ok(probe_id) = ImageId::new(KITTY_FILE_PROBE_IMAGE_ID) else {
            self.state = KittyFileTransportState::Unsupported;
            return;
        };
        let Ok((path, path_bytes)) = self.write_temp_file("probe", &PROBE_RGBA_1X1) else {
            self.state = KittyFileTransportState::IoError;
            return;
        };
        let encoder = Encoder::new(Protocol::Kitty, Transport::Direct);
        if let Ok(sideband) = encoder.encode_kitty_query_medium(
            probe_id,
            KittyPayloadFormat::Rgba {
                width: 1,
                height: 1,
            },
            KittyMedium::File { path: &path_bytes },
        ) {
            self.probe = Some(PendingFile {
                image_id: probe_id.get(),
                path,
                byte_len: PROBE_RGBA_1X1.len(),
                created_at: now,
            });
            self.pending_probe_sideband = Some(sideband);
            self.state = KittyFileTransportState::Probing;
        } else {
            remove_temp_file(&path);
            self.state = KittyFileTransportState::Unsupported;
        }
    }

    fn write_temp_file(&self, tag: &str, bytes: &[u8]) -> std::io::Result<(PathBuf, Vec<u8>)> {
        let dir = self.temp_dir.clone().unwrap_or_else(std::env::temp_dir);
        let pid = std::process::id();
        for _ in 0..16 {
            let seq = NEXT_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let path = dir.join(format!("cellblit-kitty-{tag}-{pid}-{seq}.bin"));
            match create_private_file(&path) {
                Ok(mut file) => {
                    if let Err(err) = file.write_all(bytes).and_then(|()| file.flush()) {
                        drop(file);
                        remove_temp_file(&path);
                        return Err(err);
                    }
                    let path_bytes = path_to_bytes(&path)?;
                    return Ok((path, path_bytes));
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(err) => return Err(err),
            }
        }
        Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "exhausted unique Kitty temp file names",
        ))
    }

    fn cleanup_all_files(&mut self) {
        if let Some(probe) = self.probe.take() {
            probe.unlink();
        }
        for entry in self.pending.drain(..) {
            entry.unlink();
        }
        self.pending_bytes = 0;
    }
}

impl Drop for KittyFileTransport {
    fn drop(&mut self) {
        self.cleanup_all_files();
    }
}

fn create_private_file(path: &Path) -> std::io::Result<std::fs::File> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)
}

#[cfg(unix)]
fn path_to_bytes(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::os::unix::ffi::OsStrExt;
    Ok(path.as_os_str().as_bytes().to_vec())
}

#[cfg(not(unix))]
fn path_to_bytes(path: &Path) -> std::io::Result<Vec<u8>> {
    path.to_str()
        .map(|s| s.as_bytes().to_vec())
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "non-UTF-8 temp path"))
}
