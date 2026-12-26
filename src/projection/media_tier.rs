//! Rich media capability negotiation ladder `M0`–`M3`.
//!
//! Resolves terminal capability once per attach and produces deterministic
//! tier-specific representations while keeping [`SemanticNodeId`], [`ActionId`],
//! bounds, and query identity 100% invariant across all four tiers.

#![forbid(unsafe_code)]

use crate::renderer::Rect;
use crate::terminal::{Capabilities, ColorSupport};

use super::blake3::blake3_hex;
use super::identity::{ActionId, SemanticNodeId, sanitize_untrusted_terminal_text};

/// Deterministic rich-media capability tier.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MediaTier {
    /// Full terminal graphics via Kitty Graphics Protocol (`APC G`).
    M0Kitty,
    /// Legacy raster graphics via Sixel (`DCS q`).
    M1Sixel,
    /// Cell sub-pixel fallback via Unicode half-block/quadrant/Braille cells.
    M2CellSubPixel,
    /// Plain / serial / audit mode: bounds, BLAKE3 digest, alt text, tabular data, captions.
    #[default]
    M3PlainSerial,
}

impl MediaTier {
    /// Canonical tier label (`"M0"`, `"M1"`, `"M2"`, `"M3"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::M0Kitty => "M0",
            Self::M1Sixel => "M1",
            Self::M2CellSubPixel => "M2",
            Self::M3PlainSerial => "M3",
        }
    }

    /// Negotiate the deterministic capability tier once at attach from probed
    /// terminal [`Capabilities`] without raising host prompts.
    #[must_use]
    pub const fn negotiate(
        capabilities: &Capabilities,
        has_pixel_resolution: bool,
        force_plain: bool,
    ) -> Self {
        if force_plain || matches!(capabilities.color, ColorSupport::None) {
            return Self::M3PlainSerial;
        }
        if capabilities.kitty_graphics && !capabilities.tmux && !capabilities.xterm_js {
            return Self::M0Kitty;
        }
        if capabilities.sixel && has_pixel_resolution && !capabilities.tmux {
            return Self::M1Sixel;
        }
        Self::M2CellSubPixel
    }

    /// Project one media item onto this tier while preserving its exact
    /// semantic identity, action binding, bounds, and plain fallback metadata.
    #[must_use]
    pub const fn project_media(
        self,
        node_id: SemanticNodeId,
        action_id: Option<ActionId>,
        bounds: Rect,
        media_class: MediaClass,
        fallback: MediaFallbackDescriptor,
    ) -> RenderedMediaProjection {
        RenderedMediaProjection {
            tier: self,
            node_id,
            action_id,
            bounds,
            media_class,
            fallback,
        }
    }
}

/// Five media classes governed by the `M0`–`M3` degradation ladder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MediaClass {
    /// Raster images, VM frames, GPU snapshots.
    RasterImage,
    /// Charts, waveforms, 3D scenes.
    ChartWaveform,
    /// Flowcharts, Mermaid diagrams, graphs.
    Diagram,
    /// Styled Markdown, diffs, code documents.
    Document,
    /// Alerts, voice, narration audio streams.
    Audio,
}

impl MediaClass {
    /// Canonical media-kind string aligned with `SceneAccessibilityMedia`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RasterImage => "image",
            Self::ChartWaveform => "chart",
            Self::Diagram => "diagram",
            Self::Document => "document",
            Self::Audio => "audio",
        }
    }
}

/// Complete plain/serial (`M3`) and accessibility fallback descriptor carried
/// alongside every media projection.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MediaFallbackDescriptor {
    /// Raster image bounds, content-addressed BLAKE3-256 digest, and alt text.
    RasterImage {
        /// Source image width in pixels.
        width_px: u32,
        /// Source image height in pixels.
        height_px: u32,
        /// 64-character lowercase hexadecimal BLAKE3-256 digest of pixel/encoded bytes.
        blake3: String,
        /// Sanitized human-readable alternative text.
        alt_text: String,
    },
    /// Tabular numeric summary (`--fields`) for charts and waveforms.
    Chart {
        /// Ordered `(field, value)` pairs summarizing the chart numerically.
        fields: Vec<(String, String)>,
        /// Sanitized human-readable alternative text.
        alt_text: String,
    },
    /// Canonical text/JSON tree summary for diagrams and flowcharts.
    Diagram {
        /// Canonical structural text or JSON tree representation.
        canonical_tree: String,
        /// Sanitized human-readable alternative text.
        alt_text: String,
    },
    /// Plain UTF-8 document content without ANSI escapes.
    Document {
        /// Sanitized plain UTF-8 text.
        plain_utf8: String,
    },
    /// Text event caption for audio alerts and narration.
    AudioCaption {
        /// Sanitized caption text emitted to the CFR strip / plain console.
        caption: String,
    },
}

impl MediaFallbackDescriptor {
    /// Build a raster-image fallback computing its BLAKE3-256 hex digest.
    #[must_use]
    pub fn raster_image(
        width_px: u32,
        height_px: u32,
        content_bytes: &[u8],
        alt_text: impl Into<String>,
    ) -> Self {
        Self::RasterImage {
            width_px,
            height_px,
            blake3: blake3_hex(content_bytes),
            alt_text: sanitize_untrusted_terminal_text(&alt_text.into()),
        }
    }

    /// Build a tabular numeric chart fallback.
    #[must_use]
    pub fn chart(fields: Vec<(String, String)>, alt_text: impl Into<String>) -> Self {
        let sanitized_fields = fields
            .into_iter()
            .map(|(k, v)| {
                (
                    sanitize_untrusted_terminal_text(&k),
                    sanitize_untrusted_terminal_text(&v),
                )
            })
            .collect();
        Self::Chart {
            fields: sanitized_fields,
            alt_text: sanitize_untrusted_terminal_text(&alt_text.into()),
        }
    }

    /// Build a canonical text/JSON diagram fallback.
    #[must_use]
    pub fn diagram(canonical_tree: impl Into<String>, alt_text: impl Into<String>) -> Self {
        Self::Diagram {
            canonical_tree: sanitize_untrusted_terminal_text(&canonical_tree.into()),
            alt_text: sanitize_untrusted_terminal_text(&alt_text.into()),
        }
    }

    /// Build a plain UTF-8 document fallback.
    #[must_use]
    pub fn document(plain_utf8: impl Into<String>) -> Self {
        Self::Document {
            plain_utf8: sanitize_untrusted_terminal_text(&plain_utf8.into()),
        }
    }

    /// Build a text audio caption fallback.
    #[must_use]
    pub fn audio_caption(caption: impl Into<String>) -> Self {
        Self::AudioCaption {
            caption: sanitize_untrusted_terminal_text(&caption.into()),
        }
    }

    /// Human-readable alternative text suitable for accessibility and `SolvedScene`.
    #[must_use]
    pub fn alt_text(&self) -> &str {
        match self {
            Self::RasterImage { alt_text, .. }
            | Self::Chart { alt_text, .. }
            | Self::Diagram { alt_text, .. } => alt_text,
            Self::Document { plain_utf8 } => plain_utf8,
            Self::AudioCaption { caption } => caption,
        }
    }

    /// Canonical single-line plain/serial (`M3`) representation.
    #[must_use]
    pub fn plain_representation(&self) -> String {
        match self {
            Self::RasterImage {
                width_px,
                height_px,
                blake3,
                alt_text,
            } => format!("[image {width_px}x{height_px} blake3:{blake3}] {alt_text}"),
            Self::Chart { fields, alt_text } => {
                let mut parts = Vec::with_capacity(fields.len());
                for (k, v) in fields {
                    parts.push(format!("{k}={v}"));
                }
                format!("[chart {}] {alt_text}", parts.join(" "))
            }
            Self::Diagram {
                canonical_tree,
                alt_text,
            } => format!("[diagram {alt_text}] {canonical_tree}"),
            Self::Document { plain_utf8 } => plain_utf8.clone(),
            Self::AudioCaption { caption } => format!("[audio] {caption}"),
        }
    }
}

/// Media item projected at one negotiated [`MediaTier`] while preserving
/// invariant semantic identity and actions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderedMediaProjection {
    /// Active visual fidelity tier (`M0`–`M3`).
    pub tier: MediaTier,
    /// Stable semantic node identifier (invariant across `M0`–`M3`).
    pub node_id: SemanticNodeId,
    /// Optional bound action identifier (invariant across `M0`–`M3`).
    pub action_id: Option<ActionId>,
    /// Logical cell bounds within the viewport.
    pub bounds: Rect,
    /// Media class (`image`, `chart`, `diagram`, `document`, `audio`).
    pub media_class: MediaClass,
    /// Deterministic plain/serial and accessibility descriptor.
    pub fallback: MediaFallbackDescriptor,
}

impl RenderedMediaProjection {
    /// Deterministic `M3` plain/serial string representation.
    #[must_use]
    pub fn plain_representation(&self) -> String {
        self.fallback.plain_representation()
    }

    /// Alternative text for assistive technology and `SolvedScene` export.
    #[must_use]
    pub fn alt_text(&self) -> &str {
        self.fallback.alt_text()
    }
}
