use std::borrow::Borrow;
use std::collections::HashMap;

/// Placement relative to a target slot path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A sibling before the target, outside its boundary.
    Before,
    /// First inside the target's boundary.
    Prepend,
    /// Last inside the target's boundary.
    Append,
    /// A sibling after the target, outside its boundary.
    After,
    /// Takes the target over; its content and every claim inside it are suppressed.
    Replace,
}

/// Where a claim goes: one [`Kind`] and one absolute dot-separated target path.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Placement {
    /// Relative placement kind.
    pub kind: Kind,
    /// Target dot-separated slot path.
    pub target: String,
}

impl Placement {
    /// Construct a placement with an explicit [`Kind`] and target path.
    #[must_use]
    pub fn new(kind: Kind, target: impl Into<String>) -> Self {
        Self {
            kind,
            target: target.into(),
        }
    }

    /// Place a sibling before `target`, outside its boundary.
    #[must_use]
    pub fn before(target: impl Into<String>) -> Self {
        Self::new(Kind::Before, target)
    }

    /// Place first inside `target`'s boundary.
    #[must_use]
    pub fn prepend(target: impl Into<String>) -> Self {
        Self::new(Kind::Prepend, target)
    }

    /// Place last inside `target`'s boundary.
    #[must_use]
    pub fn append(target: impl Into<String>) -> Self {
        Self::new(Kind::Append, target)
    }

    /// Place a sibling after `target`, outside its boundary.
    #[must_use]
    pub fn after(target: impl Into<String>) -> Self {
        Self::new(Kind::After, target)
    }

    /// Replace `target`, suppressing its content and interior claims.
    #[must_use]
    pub fn replace(target: impl Into<String>) -> Self {
        Self::new(Kind::Replace, target)
    }
}

/// Claims shown on one mounted path besides its own content.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Placed<T = usize> {
    /// Claims placed before the slot boundary.
    pub before: Vec<T>,
    /// Claims prepended inside the slot boundary.
    pub prepend: Vec<T>,
    /// Claims appended inside the slot boundary.
    pub append: Vec<T>,
    /// Claims placed after the slot boundary.
    pub after: Vec<T>,
    /// Winning replacement claim, if any.
    pub replace: Option<T>,
}

impl<T> Default for Placed<T> {
    fn default() -> Self {
        Self {
            before: Vec::new(),
            prepend: Vec::new(),
            append: Vec::new(),
            after: Vec::new(),
            replace: None,
        }
    }
}

/// Resolved placement outcome for all mounted paths: placed, suppressed, and degraded.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Resolution<T = usize> {
    /// Each targeted path's claims; untargeted paths are omitted.
    pub placed: HashMap<String, Placed<T>>,
    /// Each suppressed claim and the winning claim that suppressed it, if any.
    pub suppressed: Vec<(T, Option<T>)>,
    /// Each additive claim degraded onto its nearest mounted ancestor path.
    pub degraded: Vec<(T, String)>,
}

impl<T> Default for Resolution<T> {
    fn default() -> Self {
        Self {
            placed: HashMap::new(),
            suppressed: Vec::new(),
            degraded: Vec::new(),
        }
    }
}

impl Resolution {
    pub(crate) fn map<T>(&self, id: impl Fn(usize) -> T) -> Resolution<T> {
        let map_list = |list: &[usize]| -> Vec<T> { list.iter().map(|&index| id(index)).collect() };
        let placed = self.placed.iter().map(|(path, placed)| {
            (
                path.clone(),
                Placed {
                    before: map_list(&placed.before),
                    prepend: map_list(&placed.prepend),
                    append: map_list(&placed.append),
                    after: map_list(&placed.after),
                    replace: placed.replace.map(&id),
                },
            )
        });
        Resolution {
            placed: placed.collect(),
            suppressed: self
                .suppressed
                .iter()
                .map(|&(index, by)| (id(index), by.map(&id)))
                .collect(),
            degraded: self
                .degraded
                .iter()
                .map(|(index, path)| (id(*index), path.clone()))
                .collect(),
        }
    }
}

/// Unique identifier for one claim inside a [`Tree`](crate::slot::Tree).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ClaimId(pub(crate) u64);

impl ClaimId {
    /// Numeric identifier assigned monotonically within the owning tree.
    #[must_use]
    pub const fn raw(self) -> u64 {
        self.0
    }
}

/// Failure returned when a claim target or slot path is invalid or uncontained.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MountError {
    /// `path` is not dot-separated non-empty segments (`""`, `.a`, `a..b`).
    InvalidPath {
        /// Rejected path string.
        path: String,
    },
    /// `path` does not extend `within` at a `.` boundary.
    NotContained {
        /// Child path that failed containment.
        path: String,
        /// Parent slot path.
        within: String,
    },
    /// The slot referenced by a [`WeakSlot`](crate::slot::WeakSlot) is no longer mounted.
    Unmounted {
        /// Child path requested on the dropped slot.
        path: String,
        /// Former parent slot path.
        within: String,
    },
}

impl std::fmt::Display for MountError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidPath { path } => {
                write!(
                    formatter,
                    "{path:?} is not a slot path: a name between dots is empty"
                )
            }
            Self::NotContained { path, within } => {
                write!(
                    formatter,
                    "slot {path:?} cannot mount inside slot {within:?}: its path does not extend it"
                )
            }
            Self::Unmounted { path, within } => {
                write!(
                    formatter,
                    "slot {path:?} cannot mount inside slot {within:?}: that slot is no longer mounted"
                )
            }
        }
    }
}

impl std::error::Error for MountError {}

/// Validate `path` as dot-separated non-empty segments.
///
/// Returns [`MountError::InvalidPath`] if `path` is empty, starts or ends with
/// `.`, or contains `..`.
pub fn validate_path(path: &str) -> Result<&str, MountError> {
    if path.split('.').all(|segment| !segment.is_empty()) {
        Ok(path)
    } else {
        Err(MountError::InvalidPath {
            path: path.to_owned(),
        })
    }
}

/// Whether `path` is strictly inside `ancestor` at a `.` boundary.
#[must_use]
pub fn contains(ancestor: &str, path: &str) -> bool {
    !ancestor.is_empty()
        && path.len() > ancestor.len()
        && path.starts_with(ancestor)
        && path.as_bytes().get(ancestor.len()) == Some(&b'.')
}

/// Resolve `claims`, in order, against the mounted `paths`.
///
/// Per target the last replacement wins; an accepted replacement suppresses
/// every claim inside its subtree regardless of order; an additive claim on an
/// unmounted path degrades by appending to its nearest mounted ancestor; a
/// replacement on an unmounted path is suppressed and never degrades.
#[must_use]
pub fn resolve<P: Borrow<Placement>>(paths: &[&str], claims: &[P]) -> Resolution {
    let mut resolution = Resolution::default();

    // Replacement boundaries: last claim per mounted target, then shallowest
    // boundaries first so nested replacements meet their outer container.
    let mut winners: Vec<(&str, usize)> = Vec::new();
    let mut displaced: Vec<(usize, &str)> = Vec::new();
    for (index, claim) in claims.iter().map(P::borrow).enumerate() {
        if claim.kind != Kind::Replace {
            continue;
        }
        if !paths.contains(&claim.target.as_str()) {
            resolution.suppressed.push((index, None));
            continue;
        }
        match winners
            .iter_mut()
            .find(|(target, _)| *target == claim.target)
        {
            Some(winner) => {
                displaced.push((resolution.suppressed.len(), winner.0));
                resolution.suppressed.push((winner.1, None));
                winner.1 = index;
            }
            None => winners.push((&claim.target, index)),
        }
    }
    winners.sort_by_key(|(path, _)| path.split('.').count());
    let mut boundaries: Vec<(&str, usize)> = Vec::new();
    for (path, winner) in winners {
        match containing(&boundaries, path) {
            Some(outer) => resolution.suppressed.push((winner, Some(outer))),
            None => boundaries.push((path, winner)),
        }
    }
    for (at, target) in displaced {
        let boundary = boundaries
            .iter()
            .find(|(path, _)| *path == target)
            .map(|(_, winner)| *winner);
        if let Some(entry) = resolution.suppressed.get_mut(at) {
            entry.1 = boundary.or_else(|| containing(&boundaries, target));
        }
    }

    for (index, claim) in claims.iter().map(P::borrow).enumerate() {
        let target = claim.target.as_str();
        // Interior placements on a replaced boundary are suppressed; outside
        // sibling anchors (`Before` / `After`) survive unless an outer ancestor
        // is also replaced.
        let inside = match claim.kind {
            Kind::Replace => continue,
            Kind::Prepend | Kind::Append => boundaries
                .iter()
                .find(|(path, _)| *path == target)
                .map(|(_, at)| *at),
            Kind::Before | Kind::After => None,
        };
        if let Some(outer) = inside.or_else(|| containing(&boundaries, target)) {
            resolution.suppressed.push((index, Some(outer)));
            continue;
        }
        if paths.contains(&target) {
            let placed = resolution.placed.entry(target.to_owned()).or_default();
            match claim.kind {
                Kind::Before => placed.before.push(index),
                Kind::Prepend => placed.prepend.push(index),
                Kind::Append => placed.append.push(index),
                Kind::After => placed.after.push(index),
                Kind::Replace => continue,
            }
            continue;
        }
        let ancestor = target.rmatch_indices('.').find_map(|(at, _)| {
            if at == 0 {
                return None;
            }
            let prefix = &target[..at];
            paths.iter().find(|path| **path == prefix).copied()
        });
        let Some(ancestor) = ancestor else {
            resolution.suppressed.push((index, None));
            continue;
        };
        resolution.degraded.push((index, ancestor.to_owned()));
        resolution
            .placed
            .entry(ancestor.to_owned())
            .or_default()
            .append
            .push(index);
    }

    for (path, winner) in boundaries {
        resolution
            .placed
            .entry(path.to_owned())
            .or_default()
            .replace = Some(winner);
    }
    resolution
}

fn containing(boundaries: &[(&str, usize)], path: &str) -> Option<usize> {
    boundaries
        .iter()
        .find(|(boundary, _)| contains(boundary, path))
        .map(|(_, winner)| *winner)
}
