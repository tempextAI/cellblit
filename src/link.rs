//! Hyperlink pool for OSC 8 link storage.

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// URL schemes a link may use unless the application says otherwise.
///
/// Anything outside this set is stripped before the URL can reach the
/// terminal, so a document that carries a `javascript:` or `data:` URL cannot
/// turn a rendered label into a click target (upstream PR #1180).
pub const DEFAULT_LINK_SCHEMES: [&str; 4] = ["http", "https", "file", "mailto"];

/// Which hyperlinks are allowed to reach the terminal.
///
/// Two independent conditions must hold before a URL is emitted:
///
/// - the terminal must support OSC 8 at all ([`set_enabled`](Self::set_enabled),
///   driven by `Capabilities::hyperlinks`); and
/// - the URL's scheme must be in the allowlist.
///
/// A rejected URL is not an error: the label still renders, just without the
/// link, which is what a terminal that ignores OSC 8 shows anyway.
///
/// The policy also holds a file link base
/// ([`set_file_link_base`](Self::set_file_link_base)), an absolute directory.
/// When it is set, [`detect_links_with_policy`](crate::detect_links_with_policy)
/// also links `PATH[:LINE[:COL]]` file references as `file://` URLs, and a
/// relative path resolves against the base. It is `None` by default, which
/// turns path detection off. No other function reads it.
#[derive(Clone, PartialEq, Eq)]
pub struct LinkPolicy {
    enabled: bool,
    /// The allowlist and the file base. The renderer clones the policy for
    /// every frame, so the parts that own heap memory sit behind one shared
    /// pointer: a clone is one reference-count step, and a setter copies the
    /// block only when another clone still holds it.
    rules: Arc<LinkRules>,
}

/// The parts of a [`LinkPolicy`] that own heap memory.
#[derive(Clone, Debug, PartialEq, Eq)]
struct LinkRules {
    /// Lowercase scheme names.
    allowed_schemes: Vec<Box<str>>,
    /// Absolute directory for file references.
    file_link_base: Option<PathBuf>,
}

impl LinkRules {
    fn with_default_schemes() -> Arc<Self> {
        static DEFAULT_RULES: std::sync::OnceLock<Arc<LinkRules>> = std::sync::OnceLock::new();
        Arc::clone(DEFAULT_RULES.get_or_init(|| {
            Arc::new(Self {
                allowed_schemes: LinkPolicy::schemes_from(DEFAULT_LINK_SCHEMES),
                file_link_base: None,
            })
        }))
    }
}

impl fmt::Debug for LinkPolicy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LinkPolicy")
            .field("enabled", &self.enabled)
            .field("allowed_schemes", &self.rules.allowed_schemes)
            .field("file_link_base", &self.rules.file_link_base)
            .finish()
    }
}

impl Default for LinkPolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            rules: LinkRules::with_default_schemes(),
        }
    }
}

/// Maximum length in bytes of a hyperlink target emitted in OSC 8, matching
/// upstream OpenTUI's 512-byte link-pool slot limit.
pub const MAX_LINK_URL_BYTES: usize = 512;

/// Return whether `url` can be emitted verbatim in an OSC 8 hyperlink.
///
/// A writable target is non-empty, fits within [`MAX_LINK_URL_BYTES`], and
/// contains no C0 (`U+0000..=U+001F`), DEL (`U+007F`), or C1
/// (`U+0080..=U+009F`) control characters. Non-ASCII printable UTF-8 targets
/// such as `https://example.com/€` are allowed.
#[must_use]
pub fn is_writable_link_url(url: &str) -> bool {
    !url.is_empty() && url.len() <= MAX_LINK_URL_BYTES && !url.chars().any(char::is_control)
}

impl LinkPolicy {
    /// Policy allowing [`DEFAULT_LINK_SCHEMES`] on a terminal that supports OSC 8.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Policy that emits no hyperlinks at all.
    #[must_use]
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            rules: LinkRules::with_default_schemes(),
        }
    }

    /// Whether the terminal is believed to support OSC 8.
    #[must_use]
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Record whether the terminal supports OSC 8.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    /// Replace the scheme allowlist. Names are compared case-insensitively.
    pub fn set_allowed_schemes<I, S>(&mut self, schemes: I)
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        Arc::make_mut(&mut self.rules).allowed_schemes = Self::schemes_from(schemes);
    }

    /// The scheme allowlist, lowercased.
    #[must_use]
    pub fn allowed_schemes(&self) -> &[Box<str>] {
        &self.rules.allowed_schemes
    }

    /// Set the directory that relative file references resolve against.
    ///
    /// A base turns on path detection in
    /// [`detect_links_with_policy`](crate::detect_links_with_policy); `None`
    /// turns it off. A base that is not absolute is stored as `None`, because
    /// a `file://` URL needs an absolute path. The base is joined as text: no
    /// file is checked.
    pub fn set_file_link_base(&mut self, base: Option<&Path>) {
        Arc::make_mut(&mut self.rules).file_link_base = base
            .filter(|base| base.is_absolute())
            .map(Path::to_path_buf);
    }

    /// The directory that relative file references resolve against, if path
    /// detection is on.
    #[must_use]
    pub fn file_link_base(&self) -> Option<&Path> {
        self.rules.file_link_base.as_deref()
    }

    /// Whether `url` may be emitted under this policy.
    #[must_use]
    pub fn allows(&self, url: &str) -> bool {
        if !self.enabled || !is_writable_link_url(url) {
            return false;
        }
        let Some(scheme) = scheme_of(url) else {
            // A URL with no scheme has no defined click target, so there is
            // nothing that can be allowed.
            return false;
        };
        self.rules
            .allowed_schemes
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(scheme))
    }

    fn schemes_from<I, S>(schemes: I) -> Vec<Box<str>>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        schemes
            .into_iter()
            .map(|scheme| scheme.as_ref().to_ascii_lowercase().into_boxed_str())
            .collect()
    }
}

/// The scheme of `url`, if it starts with a syntactically valid one.
///
/// RFC 3986: `scheme = ALPHA *( ALPHA / DIGIT / "+" / "-" / "." )` up to the
/// first `:`. Returning `None` for anything else keeps host-relative strings
/// such as `example.com:8080/x` from being read as a scheme named `example.com`
/// — that string is still rejected, just by the allowlist rather than here.
fn scheme_of(url: &str) -> Option<&str> {
    let end = url.find(':')?;
    let scheme = &url[..end];
    let mut chars = scheme.chars();
    let first = chars.next()?;
    if !first.is_ascii_alphabetic() {
        return None;
    }
    if chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) {
        Some(scheme)
    } else {
        None
    }
}

/// Pool of hyperlinks with reference counting.
///
/// Lookups go through the pool's [`LinkPolicy`], so every renderer path that
/// resolves a link ID to a URL is filtered identically.
#[derive(Debug, Default)]
pub struct LinkPool {
    urls: Vec<Option<String>>,
    ref_counts: Vec<u32>,
    free_list: Vec<u32>,
    url_to_id: HashMap<String, u32>,
    policy: LinkPolicy,
    max_links: Option<usize>,
    cell_id_revision: u64,
}

impl Clone for LinkPool {
    fn clone(&self) -> Self {
        Self {
            urls: self.urls.clone(),
            ref_counts: self.ref_counts.clone(),
            free_list: self.free_list.clone(),
            url_to_id: self.url_to_id.clone(),
            policy: self.policy.clone(),
            max_links: self.max_links,
            cell_id_revision: 0,
        }
    }
}

impl LinkPool {
    /// Create a new empty link pool.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Builder-style optional cap on active link slots (used by [`try_alloc`](Self::try_alloc)
    /// and [`try_intern`](Self::try_intern)).
    #[must_use]
    pub const fn with_max_links(mut self, max_links: Option<usize>) -> Self {
        self.max_links = max_links;
        self
    }

    /// Configure the optional cap on active link slots.
    pub const fn set_max_links(&mut self, max_links: Option<usize>) {
        self.max_links = max_links;
    }

    /// Configured optional cap on active link slots, if any.
    #[must_use]
    pub const fn max_links(&self) -> Option<usize> {
        self.max_links
    }

    /// Number of currently active (non-freed) link slots.
    #[must_use]
    pub fn active_count(&self) -> usize {
        self.urls.len().saturating_sub(self.free_list.len())
    }

    /// Try to allocate a link ID for `url`, returning `None` when
    /// [`max_links`](Self::max_links) is reached and no free slot is available.
    #[must_use]
    pub fn try_alloc(&mut self, url: &str) -> Option<u32> {
        if let Some(limit) = self.max_links
            && self.free_list.is_empty()
            && self.active_count() >= limit
        {
            return None;
        }
        Some(self.alloc(url))
    }

    /// Return the existing ID for `url`, or allocate one when it is new and
    /// permitted by [`max_links`](Self::max_links).
    #[must_use]
    pub fn try_intern(&mut self, url: &str) -> Option<u32> {
        if self.max_links.is_none() {
            return Some(self.intern(url));
        }
        if let Some(&id) = self.url_to_id.get(url) {
            return Some(id);
        }
        self.try_alloc(url)
    }

    /// Allocate a link ID for the given URL.
    ///
    /// Returns a non-zero link ID (0 means no link).
    pub fn alloc(&mut self, url: &str) -> u32 {
        let id = if let Some(id) = self.free_list.pop() {
            let idx = (id - 1) as usize;
            self.urls[idx] = Some(url.to_string());
            self.ref_counts[idx] = 1;
            id
        } else {
            self.urls.push(Some(url.to_string()));
            self.ref_counts.push(1);
            self.urls.len() as u32
        };

        self.url_to_id
            .entry(url.to_string())
            .and_modify(|existing| {
                if id < *existing {
                    *existing = id;
                }
            })
            .or_insert(id);
        id
    }

    /// Return a destination's existing ID or allocate it without a pool cap.
    pub(crate) fn intern(&mut self, url: &str) -> u32 {
        if let Some(&id) = self.url_to_id.get(url) {
            return id;
        }
        self.alloc(url)
    }

    /// Identifies the pool and changes whenever a cached cell ID can go stale.
    pub(crate) fn cell_id_revision(&mut self) -> u64 {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        if self.cell_id_revision == 0 {
            self.cell_id_revision = NEXT.fetch_add(1, Ordering::Relaxed);
        }
        self.cell_id_revision
    }

    /// Intern a URL for a cell without allocating an ID the cell cannot hold.
    pub(crate) fn try_intern_cell_link(&mut self, url: &str) -> Option<u32> {
        let max_id = crate::style::TextAttributes::MAX_LINK_ID;
        if !self.policy.allows(url) {
            return None;
        }
        if let Some(&id) = self.url_to_id.get(url) {
            return (id <= max_id).then_some(id);
        }
        let fits = self
            .free_list
            .last()
            .map_or_else(|| self.urls.len() < max_id as usize, |&id| id <= max_id);
        if !fits {
            return None;
        }
        self.try_alloc(url)
    }

    /// Create a pool with an explicit emission policy.
    #[must_use]
    pub fn with_policy(policy: LinkPolicy) -> Self {
        Self {
            policy,
            ..Self::default()
        }
    }

    /// The policy applied to every lookup.
    #[must_use]
    pub fn policy(&self) -> &LinkPolicy {
        &self.policy
    }

    /// Mutable access to the emission policy.
    pub fn policy_mut(&mut self) -> &mut LinkPolicy {
        &mut self.policy
    }

    /// Replace the emission policy.
    pub fn set_policy(&mut self, policy: LinkPolicy) {
        self.policy = policy;
    }

    /// Get the URL for a link ID, if the policy permits emitting it.
    ///
    /// A stored URL the policy rejects reads back as `None`, which every
    /// renderer path already treats as "this cell carries no link". Use
    /// [`stored_url`](Self::stored_url) to read what was registered.
    #[must_use]
    pub fn get(&self, id: u32) -> Option<&str> {
        self.stored_url(id).filter(|url| self.policy.allows(url))
    }

    /// Get the URL registered for a link ID, ignoring the policy.
    #[must_use]
    pub fn stored_url(&self, id: u32) -> Option<&str> {
        if id == 0 {
            return None;
        }
        let idx = id.saturating_sub(1) as usize;
        self.urls.get(idx).and_then(|u| u.as_deref())
    }

    /// Increment the reference count for a link ID.
    ///
    /// Ignores ID `0` and freed slots so a stale ID cannot corrupt
    /// `ref_counts` or `free_list`.
    pub fn incref(&mut self, id: u32) {
        if id == 0 {
            return;
        }
        let idx = id.saturating_sub(1) as usize;
        if self.urls.get(idx).is_some_and(Option::is_some)
            && let Some(count) = self.ref_counts.get_mut(idx)
            && *count > 0
        {
            *count = count.saturating_add(1);
        }
    }

    /// Decrement the reference count and free if it reaches zero.
    pub fn decref(&mut self, id: u32) {
        if id == 0 {
            return;
        }
        let idx = id.saturating_sub(1) as usize;
        if let Some(count) = self.ref_counts.get_mut(idx) {
            if *count > 0 {
                *count -= 1;
                if *count == 0 {
                    self.cell_id_revision = 0;
                    let freed = self.urls[idx].take();
                    self.free_list.push(id);
                    if let Some(url) = freed
                        && self.url_to_id.get(&url).copied() == Some(id)
                    {
                        if let Some(next_idx) = self
                            .urls
                            .iter()
                            .position(|stored| stored.as_deref() == Some(url.as_str()))
                        {
                            let next_id = u32::try_from(next_idx)
                                .unwrap_or(u32::MAX)
                                .saturating_add(1);
                            self.url_to_id.insert(url, next_id);
                        } else {
                            self.url_to_id.remove(&url);
                        }
                    }
                }
            }
        }
    }

    /// Clear all links.
    pub fn clear(&mut self) {
        self.cell_id_revision = 0;
        self.urls.clear();
        self.ref_counts.clear();
        self.free_list.clear();
        self.url_to_id.clear();
    }

    /// Trim trailing freed slots and shrink backing allocations without
    /// invalidating any active link IDs. Returns the number of trailing slots
    /// reclaimed.
    pub fn shrink_to_fit(&mut self) -> usize {
        let before = self.urls.len();
        while self.urls.last().is_some_and(Option::is_none) {
            self.urls.pop();
            self.ref_counts.pop();
        }
        let new_len = self.urls.len();
        let reclaimed = before.saturating_sub(new_len);
        if reclaimed > 0 {
            self.free_list.retain(|&id| (id as usize) <= new_len);
        }
        self.urls.shrink_to_fit();
        self.ref_counts.shrink_to_fit();
        self.free_list.shrink_to_fit();
        self.url_to_id.shrink_to_fit();
        reclaimed
    }

    /// Clear all links and release backing heap capacity.
    pub fn clear_and_shrink(&mut self) {
        self.clear();
        self.shrink_to_fit();
    }

    /// Number of allocated slots (including freed slots).
    #[must_use]
    pub fn len(&self) -> usize {
        self.urls.len()
    }

    /// Check if pool is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.urls.is_empty()
    }
}

#[cfg(test)]
#[path = "link_tests.rs"]
mod tests;
