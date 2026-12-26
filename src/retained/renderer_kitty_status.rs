//! The Kitty image transport status that
//! [`CliRenderer::kitty_image_transport_status`](super::CliRenderer::kitty_image_transport_status)
//! reports.
//!
//! Upstream sets the effective encoding and the fallback at each transfer,
//! and keeps the file medium's state across transport changes. This
//! crate reads each frame's graphics output for the Kitty transfer commands
//! (`a=t` or `a=T`) and sets the same two values from the last one: an
//! out-of-band file transfer (`t=f` or `t=t`) reports `File`, a PNG sent
//! unchanged (`f=100`) reports `Png`, a zlib-compressed pixel payload (`o=z`)
//! reports `Zlib`, and uncompressed raw pixels report `Raw`.

use super::{
    KittyFileTransportState, KittyImageEncoding, KittyImageTransport, KittyImageTransportFallback,
    KittyImageTransportStatus,
};
use crate::renderer::FrameSideband;
use crate::retained::kitty_file_transport::KittyFileTransport;

/// The Kitty `f=` value of a PNG.
const PNG_FORMAT: u32 = 100;

/// The requested transport, and what the transfers so far report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct KittyTransportTracker {
    requested: KittyImageTransport,
    effective: KittyImageEncoding,
    fallback: KittyImageTransportFallback,
    file_state: KittyFileTransportState,
    pending_files: u32,
    pending_bytes: u32,
}

impl KittyTransportTracker {
    /// A tracker for a raw request with no transfer yet.
    pub(super) const fn new() -> Self {
        Self {
            requested: KittyImageTransport::Raw,
            effective: KittyImageEncoding::Raw,
            fallback: KittyImageTransportFallback::None,
            file_state: KittyFileTransportState::Disabled,
            pending_files: 0,
            pending_bytes: 0,
        }
    }

    /// The transport last requested.
    pub(super) const fn requested(self) -> KittyImageTransport {
        self.requested
    }

    /// Synchronize cached `file_state`, `pending_files`, and `pending_bytes`
    /// from the live [`KittyFileTransport`] so [`status`](Self::status) stays
    /// `const fn` with zero SemVer breakage.
    pub(super) fn sync_file_transport(&mut self, transport: &KittyFileTransport) {
        self.file_state = transport.state();
        self.pending_files = transport.pending_files();
        self.pending_bytes = transport.pending_bytes();
    }

    /// Request `mode`; returns false when it is already requested.
    ///
    /// The effective encoding and the fallback stay as the last transfer set
    /// them. File-medium state transitions are synchronized from
    /// [`KittyFileTransport`].
    pub(super) fn request(&mut self, mode: KittyImageTransport, terminal: bool) -> bool {
        if mode == self.requested {
            return false;
        }
        self.requested = mode;
        if mode == KittyImageTransport::File
            && terminal
            && self.file_state == KittyFileTransportState::Disabled
        {
            self.file_state = KittyFileTransportState::Unsupported;
        }
        true
    }

    /// Cancel the pending file transfers.
    pub(super) fn cancel(&mut self) {
        if self.requested == KittyImageTransport::File
            && matches!(
                self.file_state,
                KittyFileTransportState::Disabled
                    | KittyFileTransportState::Probing
                    | KittyFileTransportState::Ready
            )
        {
            self.file_state = KittyFileTransportState::Cancelled;
        }
        self.pending_files = 0;
        self.pending_bytes = 0;
    }

    /// Read the Kitty transfers in one frame's graphics output, in order.
    pub(super) fn record_frame(
        &mut self,
        sideband: &FrameSideband,
        file_fallback: Option<KittyImageTransportFallback>,
    ) {
        for bytes in [sideband.before_cells(), sideband.after_cells()] {
            let mut from = 0;
            while let Some(offset) = find_command(&bytes[from..]) {
                let start = from + offset + 3;
                let control = &bytes[start..];
                let end = control
                    .iter()
                    .position(|&byte| byte == b';' || byte == 0x1b)
                    .unwrap_or(control.len());
                if let Some((format, compressed, is_file)) = transfer_info(&control[..end]) {
                    self.record_transfer(format, compressed, is_file, file_fallback);
                }
                from = start + end;
            }
        }
    }

    /// Set the effective encoding and the fallback for one transfer.
    const fn record_transfer(
        &mut self,
        format: u32,
        compressed: bool,
        is_file: bool,
        file_fallback: Option<KittyImageTransportFallback>,
    ) {
        self.effective = if is_file {
            KittyImageEncoding::File
        } else if format == PNG_FORMAT {
            KittyImageEncoding::Png
        } else if compressed {
            KittyImageEncoding::Zlib
        } else {
            KittyImageEncoding::Raw
        };
        self.fallback = match self.requested {
            KittyImageTransport::Raw => KittyImageTransportFallback::None,
            KittyImageTransport::Zlib => {
                if format == PNG_FORMAT || compressed {
                    KittyImageTransportFallback::None
                } else {
                    KittyImageTransportFallback::Compression
                }
            }
            KittyImageTransport::File => {
                if is_file {
                    KittyImageTransportFallback::None
                } else if let Some(reason) = file_fallback {
                    reason
                } else {
                    KittyImageTransportFallback::Unavailable
                }
            }
        };
    }

    /// The current Kitty image transport status snapshot.
    pub(super) const fn status(self) -> KittyImageTransportStatus {
        KittyImageTransportStatus {
            requested: self.requested,
            effective: self.effective,
            file_state: self.file_state,
            fallback: self.fallback,
            pending_files: self.pending_files,
            pending_bytes: self.pending_bytes,
        }
    }
}

/// The offset of the next Kitty graphics command, `ESC _ G`, in `bytes`.
fn find_command(bytes: &[u8]) -> Option<usize> {
    bytes.windows(3).position(|window| window == b"\x1b_G")
}

/// The `(f=, has_o_z, is_file_medium)` triple of a Kitty command's control data
/// when it is a transfer (`a=t` or `a=T`); `f=` defaults to 32 when omitted.
fn transfer_info(control: &[u8]) -> Option<(u32, bool, bool)> {
    let mut transfer = false;
    let mut format = 32;
    let mut compressed = false;
    let mut is_file = false;
    for key in control.split(|&byte| byte == b',') {
        if key == b"a=t" || key == b"a=T" {
            transfer = true;
        } else if key == b"o=z" {
            compressed = true;
        } else if key == b"t=f" || key == b"t=t" {
            is_file = true;
        } else if let Some(value) = key.strip_prefix(b"f=") {
            format = std::str::from_utf8(value).ok()?.parse().ok()?;
        }
    }
    transfer.then_some((format, compressed, is_file))
}
