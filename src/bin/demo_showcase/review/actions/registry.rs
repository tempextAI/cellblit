use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt;

pub const ACTION_COUNT: usize = 24;
pub const EXPECTED_IDS: [&str; ACTION_COUNT] = [
    "review.toggle",
    "review.close",
    "review.focus-tree",
    "review.focus-diff",
    "review.tree-next",
    "review.tree-previous",
    "review.tree-toggle",
    "review.tree-open",
    "review.search",
    "review.search-next",
    "review.search-previous",
    "review.diff-next-hunk",
    "review.diff-previous-hunk",
    "review.scroll-up",
    "review.scroll-down",
    "review.page-up",
    "review.page-down",
    "review.compact-next-tab",
    "review.compact-previous-tab",
    "review.compact-set-tab",
    "review.hunk-accept",
    "review.hunk-reject",
    "review.hunk-clear-decision",
    "review.source-reload",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ActionKind {
    Toggle,
    Close,
    FocusTree,
    FocusDiff,
    TreeNext,
    TreePrevious,
    TreeToggle,
    TreeOpen,
    Search,
    SearchNext,
    SearchPrevious,
    DiffNextHunk,
    DiffPreviousHunk,
    ScrollUp,
    ScrollDown,
    PageUp,
    PageDown,
    CompactNextTab,
    CompactPreviousTab,
    CompactSetTab,
    HunkAccept,
    HunkReject,
    HunkClearDecision,
    SourceReload,
}

impl ActionKind {
    pub const ALL: [Self; ACTION_COUNT] = [
        Self::Toggle,
        Self::Close,
        Self::FocusTree,
        Self::FocusDiff,
        Self::TreeNext,
        Self::TreePrevious,
        Self::TreeToggle,
        Self::TreeOpen,
        Self::Search,
        Self::SearchNext,
        Self::SearchPrevious,
        Self::DiffNextHunk,
        Self::DiffPreviousHunk,
        Self::ScrollUp,
        Self::ScrollDown,
        Self::PageUp,
        Self::PageDown,
        Self::CompactNextTab,
        Self::CompactPreviousTab,
        Self::CompactSetTab,
        Self::HunkAccept,
        Self::HunkReject,
        Self::HunkClearDecision,
        Self::SourceReload,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Toggle => "review.toggle",
            Self::Close => "review.close",
            Self::FocusTree => "review.focus-tree",
            Self::FocusDiff => "review.focus-diff",
            Self::TreeNext => "review.tree-next",
            Self::TreePrevious => "review.tree-previous",
            Self::TreeToggle => "review.tree-toggle",
            Self::TreeOpen => "review.tree-open",
            Self::Search => "review.search",
            Self::SearchNext => "review.search-next",
            Self::SearchPrevious => "review.search-previous",
            Self::DiffNextHunk => "review.diff-next-hunk",
            Self::DiffPreviousHunk => "review.diff-previous-hunk",
            Self::ScrollUp => "review.scroll-up",
            Self::ScrollDown => "review.scroll-down",
            Self::PageUp => "review.page-up",
            Self::PageDown => "review.page-down",
            Self::CompactNextTab => "review.compact-next-tab",
            Self::CompactPreviousTab => "review.compact-previous-tab",
            Self::CompactSetTab => "review.compact-set-tab",
            Self::HunkAccept => "review.hunk-accept",
            Self::HunkReject => "review.hunk-reject",
            Self::HunkClearDecision => "review.hunk-clear-decision",
            Self::SourceReload => "review.source-reload",
        }
    }

    pub const fn schema(self) -> ArgumentSchema {
        match self {
            Self::TreeNext | Self::TreePrevious => ArgumentSchema::ExtendSelection,
            Self::TreeToggle | Self::TreeOpen => ArgumentSchema::OptionalPath,
            Self::Search => ArgumentSchema::Search,
            Self::ScrollUp | Self::ScrollDown => ArgumentSchema::Rows,
            Self::CompactSetTab => ArgumentSchema::CompactTab,
            Self::HunkAccept | Self::HunkReject | Self::HunkClearDecision => {
                ArgumentSchema::HunkAnchor
            }
            Self::SourceReload => ArgumentSchema::ReloadScope,
            _ => ArgumentSchema::None,
        }
    }

    pub const fn availability(self) -> Availability {
        match self {
            Self::Toggle => Availability::Always,
            Self::Close => Availability::Visible,
            Self::FocusTree | Self::FocusDiff | Self::Search => Availability::Interactive,
            Self::TreeNext | Self::TreePrevious | Self::TreeToggle | Self::TreeOpen => {
                Availability::Tree
            }
            Self::SearchNext | Self::SearchPrevious => Availability::Search,
            Self::DiffNextHunk
            | Self::DiffPreviousHunk
            | Self::HunkAccept
            | Self::HunkReject
            | Self::HunkClearDecision => Availability::Diff,
            Self::ScrollUp | Self::ScrollDown | Self::PageUp | Self::PageDown => {
                Availability::Interactive
            }
            Self::CompactNextTab | Self::CompactPreviousTab | Self::CompactSetTab => {
                Availability::Compact
            }
            Self::SourceReload => Availability::Visible,
        }
    }

    pub const fn bindings(self) -> &'static [&'static str] {
        match self {
            Self::Toggle => &["F6"],
            Self::Close => &["Escape"],
            Self::FocusTree => &["Alt+1"],
            Self::FocusDiff => &["Alt+2"],
            Self::TreeNext => &["Down"],
            Self::TreePrevious => &["Up"],
            Self::TreeToggle => &["Space"],
            Self::TreeOpen => &["Enter"],
            Self::Search => &["/"],
            Self::SearchNext => &["n"],
            Self::SearchPrevious => &["N"],
            Self::DiffNextHunk => &["]"],
            Self::DiffPreviousHunk => &["["],
            Self::ScrollUp => &["k"],
            Self::ScrollDown => &["j"],
            Self::PageUp => &["PageUp"],
            Self::PageDown => &["PageDown"],
            Self::CompactNextTab => &["Tab"],
            Self::CompactPreviousTab => &["BackTab"],
            Self::CompactSetTab => &["Ctrl+1", "Ctrl+2", "Ctrl+3"],
            Self::HunkAccept => &["a"],
            Self::HunkReject => &["r"],
            Self::HunkClearDecision => &["x"],
            Self::SourceReload => &["Ctrl+L"],
        }
    }

    pub const fn binding_scope(self) -> ApplicationBindingScope {
        match self {
            Self::Toggle => ApplicationBindingScope::Showcase,
            _ => ApplicationBindingScope::ReviewActive,
        }
    }

    pub const fn descriptor(self) -> ActionDescriptor {
        ActionDescriptor {
            id: self.id(),
            kind: self,
            schema: self.schema(),
            availability: self.availability(),
            binding_scope: self.binding_scope(),
            bindings: self.bindings(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArgumentSchema {
    None,
    ExtendSelection,
    OptionalPath,
    Search,
    Rows,
    CompactTab,
    HunkAnchor,
    ReloadScope,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Availability {
    Always,
    Visible,
    Interactive,
    Tree,
    Diff,
    Compact,
    Search,
}

/// Both variants are application-local; no system-wide binding type exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApplicationBindingScope {
    Showcase,
    ReviewActive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActionDescriptor {
    pub id: &'static str,
    pub kind: ActionKind,
    pub schema: ArgumentSchema,
    pub availability: Availability,
    pub binding_scope: ApplicationBindingScope,
    pub bindings: &'static [&'static str],
}

#[derive(Debug, PartialEq, Eq)]
pub enum RegistryError {
    InvalidId(&'static str),
    DuplicateId(&'static str),
    SetMismatch {
        missing: Vec<&'static str>,
        extra: Vec<&'static str>,
    },
    DescriptorMismatch(&'static str),
    MissingBinding(&'static str),
}

impl fmt::Display for RegistryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl Error for RegistryError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionRegistry {
    descriptors: BTreeMap<&'static str, ActionDescriptor>,
}

impl ActionRegistry {
    pub fn new() -> Result<Self, RegistryError> {
        let descriptors = ActionKind::ALL
            .iter()
            .copied()
            .map(ActionKind::descriptor)
            .collect::<Vec<_>>();
        Self::from_descriptors(&descriptors)
    }

    pub fn from_descriptors(descriptors: &[ActionDescriptor]) -> Result<Self, RegistryError> {
        let mut unique = BTreeMap::new();
        for descriptor in descriptors {
            if !valid_action_id(descriptor.id) {
                return Err(RegistryError::InvalidId(descriptor.id));
            }
            if unique.insert(descriptor.id, *descriptor).is_some() {
                return Err(RegistryError::DuplicateId(descriptor.id));
            }
        }

        let expected = EXPECTED_IDS.into_iter().collect::<BTreeSet<_>>();
        let actual = unique.keys().copied().collect::<BTreeSet<_>>();
        if actual != expected {
            return Err(RegistryError::SetMismatch {
                missing: expected.difference(&actual).copied().collect(),
                extra: actual.difference(&expected).copied().collect(),
            });
        }

        for descriptor in unique.values() {
            if *descriptor != descriptor.kind.descriptor() {
                return Err(RegistryError::DescriptorMismatch(descriptor.id));
            }
            if descriptor.bindings.is_empty()
                || descriptor.bindings.iter().any(|binding| binding.is_empty())
            {
                return Err(RegistryError::MissingBinding(descriptor.id));
            }
        }
        Ok(Self {
            descriptors: unique,
        })
    }

    pub fn known() -> Self {
        Self {
            descriptors: ActionKind::ALL
                .iter()
                .copied()
                .map(ActionKind::descriptor)
                .map(|descriptor| (descriptor.id, descriptor))
                .collect(),
        }
    }

    pub fn get(&self, id: &str) -> Option<ActionDescriptor> {
        self.descriptors.get(id).copied()
    }

    pub fn descriptors(&self) -> impl ExactSizeIterator<Item = ActionDescriptor> + '_ {
        self.descriptors.values().copied()
    }
}

fn valid_action_id(id: &str) -> bool {
    let Some(verb) = id.strip_prefix("review.") else {
        return false;
    };
    !verb.is_empty()
        && !verb.starts_with('-')
        && !verb.ends_with('-')
        && !verb.contains("--")
        && verb
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}
