//! The editor capture and editor traits types of
//! [`EditBufferRenderable`](super::EditBufferRenderable), kept apart so that
//! the trait file stays small. They are re-exported from the parent module.

use std::fmt;

/// A key group that an editor can capture for itself.
///
/// Upstream `EditorCapture`. An application's keymap reads the captures from
/// [`EditorTraits`]. A captured group goes to the editor before the keymap's
/// own bindings for that group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum EditorCapture {
    /// The Escape key (upstream `"escape"`).
    Escape,
    /// Navigation keys (upstream `"navigate"`).
    Navigate,
    /// The submit key (upstream `"submit"`).
    Submit,
    /// The Tab key (upstream `"tab"`).
    Tab,
}

impl EditorCapture {
    /// The upstream string name of this capture.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Escape => "escape",
            Self::Navigate => "navigate",
            Self::Submit => "submit",
            Self::Tab => "tab",
        }
    }

    /// The capture with the upstream string name `name`, if there is one.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "escape" => Some(Self::Escape),
            "navigate" => Some(Self::Navigate),
            "submit" => Some(Self::Submit),
            "tab" => Some(Self::Tab),
            _ => None,
        }
    }
}

impl fmt::Display for EditorCapture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Metadata that an editor gives to the application's keymap.
///
/// Upstream `EditorTraits`. Each field is optional, as in upstream. Equality
/// is upstream's `sameTraits` comparison: `capture: None` and
/// `capture: Some(vec![])` are different traits.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct EditorTraits {
    /// The key groups the editor captures, in order.
    pub capture: Option<Vec<EditorCapture>>,
    /// Whether the editor's key bindings are suspended.
    pub suspend: Option<bool>,
    /// A status text for the application to show.
    pub status: Option<String>,
}

impl EditorTraits {
    /// Traits with no field set, the same as upstream `{}`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the captured key groups.
    #[must_use]
    pub fn with_capture(mut self, capture: impl IntoIterator<Item = EditorCapture>) -> Self {
        self.capture = Some(capture.into_iter().collect());
        self
    }

    /// Set whether the editor's key bindings are suspended.
    #[must_use]
    pub const fn with_suspend(mut self, suspend: bool) -> Self {
        self.suspend = Some(suspend);
        self
    }

    /// Set the status text.
    #[must_use]
    pub fn with_status(mut self, status: impl Into<String>) -> Self {
        self.status = Some(status.into());
        self
    }

    /// Whether the captures include `capture`.
    #[must_use]
    pub fn captures(&self, capture: EditorCapture) -> bool {
        self.capture
            .as_ref()
            .is_some_and(|captures| captures.contains(&capture))
    }

    /// Whether the editor's key bindings are currently suspended.
    #[must_use]
    pub const fn is_suspended(&self) -> bool {
        matches!(self.suspend, Some(true))
    }
}
