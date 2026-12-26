//! Key binding lookup: which keys invoke which commands.
//!
//! [`BindingConfig`] names the keys that invoke each command; [`BindingLookup`]
//! normalises that configuration once and answers the lookups a keymap reader
//! needs — the flat [`BindingLookup::bindings`] list, [`BindingLookup::get`],
//! [`BindingLookup::has`], and [`BindingLookup::gather`], whose
//! [`BindingGroup::pick`] and [`BindingGroup::omit`] take subsets of a gathered
//! selection.
//!
//! Lookup is keyed by command, so the key type `K` needs no comparison or
//! hashing behaviour; the caller compares [`Binding::key`] against its own key
//! events. The generics live in this crate: `T` is the renderable target a
//! binding may be scoped to, and `K` is the key type, defaulting to
//! [`KeyEvent`].

use crate::input::KeyEvent;

/// Whether a binding fires when its key is pressed or released.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingEvent {
    /// The key going down.
    Press,
    /// The key coming up.
    Release,
}

/// What an object-form binding carries besides its key and command.
///
/// Every field is optional, so defaults can fill only what a binding leaves
/// unset.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BindingMetadata {
    /// Human-readable description of the command.
    pub description: Option<String>,
    /// Press or release; `None` means the caller's default.
    pub event: Option<BindingEvent>,
    /// Whether the binding consumes the key.
    pub prevent_default: Option<bool>,
    /// Whether the key continues to lower layers when unhandled.
    pub fallthrough: Option<bool>,
}

impl BindingMetadata {
    /// Fill every field this metadata leaves unset from `supplied`.
    fn fill_from(&mut self, supplied: &Self) {
        if self.description.is_none() {
            self.description.clone_from(&supplied.description);
        }
        if self.event.is_none() {
            self.event = supplied.event;
        }
        if self.prevent_default.is_none() {
            self.prevent_default = supplied.prevent_default;
        }
        if self.fallthrough.is_none() {
            self.fallthrough = supplied.fallthrough;
        }
    }
}

/// One resolved binding: the key, the command it invokes, and the metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding<T = (), K = KeyEvent> {
    key: K,
    command: String,
    target: Option<T>,
    metadata: BindingMetadata,
}

impl<T, K> Binding<T, K> {
    /// Create a binding of `key` to `command`.
    #[must_use]
    pub fn new(key: K, command: impl Into<String>) -> Self {
        Self {
            key,
            command: command.into(),
            target: None,
            metadata: BindingMetadata::default(),
        }
    }

    /// Attach the renderable target this binding is scoped to.
    #[must_use]
    pub fn with_target(mut self, target: T) -> Self {
        self.target = Some(target);
        self
    }

    /// Attach metadata.
    #[must_use]
    pub fn with_metadata(mut self, metadata: BindingMetadata) -> Self {
        self.metadata = metadata;
        self
    }

    /// Attach a description.
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.metadata.description = Some(description.into());
        self
    }

    /// The key that triggers this binding.
    #[must_use]
    pub const fn key(&self) -> &K {
        &self.key
    }

    /// The command this binding invokes.
    #[must_use]
    pub fn command(&self) -> &str {
        &self.command
    }

    /// The renderable target this binding is scoped to, if any.
    #[must_use]
    pub const fn target(&self) -> Option<&T> {
        self.target.as_ref()
    }

    /// All metadata, declared or supplied by defaults.
    #[must_use]
    pub const fn metadata(&self) -> &BindingMetadata {
        &self.metadata
    }

    /// The description, if one was declared or supplied.
    #[must_use]
    pub fn description(&self) -> Option<&str> {
        self.metadata.description.as_deref()
    }
}

/// One item of a configuration entry: a bare key, or a binding object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BindingItem<T = (), K = KeyEvent> {
    /// A bare key. The command comes from the configuration entry.
    Key(K),
    /// A binding object. Its command is the configuration entry's command;
    /// the rest of its metadata is kept.
    Binding(Binding<T, K>),
}

impl<T, K> BindingItem<T, K> {
    /// A bare key.
    #[must_use]
    pub const fn key(key: K) -> Self {
        Self::Key(key)
    }

    /// A binding object.
    #[must_use]
    pub const fn binding(binding: Binding<T, K>) -> Self {
        Self::Binding(binding)
    }
}

/// The value of one configuration entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BindingValue<T = (), K = KeyEvent> {
    /// Remove the command's bindings. An empty item list has the same effect.
    Disabled,
    /// The keys that invoke the command, in order.
    Items(Vec<BindingItem<T, K>>),
}

impl<T, K> BindingValue<T, K> {
    /// Remove the command's bindings.
    #[must_use]
    pub const fn disabled() -> Self {
        Self::Disabled
    }

    /// A single bare key.
    #[must_use]
    pub fn key(key: K) -> Self {
        Self::Items(vec![BindingItem::Key(key)])
    }

    /// Several bare keys, tried in the order given.
    #[must_use]
    pub fn keys(keys: impl IntoIterator<Item = K>) -> Self {
        Self::Items(keys.into_iter().map(BindingItem::Key).collect())
    }

    /// A single binding object.
    #[must_use]
    pub fn binding(binding: Binding<T, K>) -> Self {
        Self::Items(vec![BindingItem::Binding(binding)])
    }
}

/// Ordered command-to-binding configuration.
///
/// The order of the entries is the order the bindings appear in a
/// [`BindingLookup`]. [`BindingConfig::set`] on a command that is already
/// present replaces its value where it stands, and
/// [`BindingValue::Disabled`] removes the entry, so a command set again after
/// removal moves to the end.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BindingConfig<T = (), K = KeyEvent> {
    entries: Vec<(String, BindingValue<T, K>)>,
}

impl<T, K> BindingConfig<T, K> {
    /// Create an empty configuration.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// Set one command's value, replacing any value it already had in place.
    ///
    /// Holds at most one entry per configured command.
    pub fn set(&mut self, command: impl Into<String>, value: BindingValue<T, K>) {
        let command = command.into();
        if matches!(value, BindingValue::Disabled) {
            self.entries.retain(|(name, _)| *name != command);
            return;
        }
        if let Some(entry) = self.entries.iter_mut().find(|(name, _)| *name == command) {
            entry.1 = value;
            return;
        }
        self.entries.push((command, value));
    }

    /// One command's value.
    #[must_use]
    pub fn get(&self, command: &str) -> Option<&BindingValue<T, K>> {
        self.entries
            .iter()
            .find(|(name, _)| name == command)
            .map(|(_, value)| value)
    }

    /// The entries, in configuration order.
    #[must_use]
    pub fn entries(&self) -> &[(String, BindingValue<T, K>)] {
        &self.entries
    }

    /// Number of configured commands.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no command is configured.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

impl<T, K> FromIterator<(String, BindingValue<T, K>)> for BindingConfig<T, K> {
    fn from_iter<I: IntoIterator<Item = (String, BindingValue<T, K>)>>(iter: I) -> Self {
        let mut config = Self::new();
        for (command, value) in iter {
            config.set(command, value);
        }
        config
    }
}

/// Source of the metadata a binding does not declare itself.
///
/// The binding's own values win: `defaults` fills only what the binding leaves
/// unset. Implemented for any matching closure.
pub trait BindingDefaults<T = (), K = KeyEvent> {
    /// Defaults for one binding of `command`.
    fn defaults(&self, command: &str, binding: &Binding<T, K>) -> BindingMetadata;
}

impl<T, K, F> BindingDefaults<T, K> for F
where
    F: Fn(&str, &Binding<T, K>) -> BindingMetadata,
{
    fn defaults(&self, command: &str, binding: &Binding<T, K>) -> BindingMetadata {
        self(command, binding)
    }
}

/// Default descriptions keyed by command: the common case.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommandDefaults {
    entries: Vec<(String, String)>,
}

impl CommandDefaults {
    /// Create an empty table.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// Set one command's default description, replacing one already set.
    ///
    /// Holds at most one entry per command.
    pub fn set(&mut self, command: impl Into<String>, description: impl Into<String>) {
        let command = command.into();
        let description = description.into();
        if let Some(entry) = self.entries.iter_mut().find(|(name, _)| *name == command) {
            entry.1 = description;
            return;
        }
        self.entries.push((command, description));
    }

    /// The default description for a command.
    #[must_use]
    pub fn description(&self, command: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|(name, _)| name == command)
            .map(|(_, description)| description.as_str())
    }

    /// Number of commands with a default description.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no command has a default description.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

impl<T, K> BindingDefaults<T, K> for CommandDefaults {
    fn defaults(&self, command: &str, _binding: &Binding<T, K>) -> BindingMetadata {
        BindingMetadata {
            description: self.description(command).map(str::to_owned),
            ..BindingMetadata::default()
        }
    }
}

/// Remove one command's group, keeping the other groups in order.
///
/// Bounded by the number of groups, which is the number of configured commands.
fn remove_group<T, K>(groups: &mut Vec<(String, Vec<Binding<T, K>>)>, command: &str) {
    if let Some(position) = groups.iter().position(|(name, _)| name == command) {
        groups.remove(position);
    }
}

/// A normalised configuration: the ordered binding list, plus an index of the
/// commands that are present.
///
/// Building allocates one binding per configured item, at most. Lookups borrow
/// from that list and allocate only for [`BindingLookup::gather`] and the
/// selections taken from a gathered group.
#[derive(Clone, Debug)]
pub struct BindingLookup<T = (), K = KeyEvent> {
    bindings: Vec<Binding<T, K>>,
    /// Command, start, length of that command's run inside `bindings`.
    index: Vec<(String, usize, usize)>,
}

impl<T, K> BindingLookup<T, K> {
    /// Build a lookup from a configuration.
    #[must_use]
    pub fn new(config: BindingConfig<T, K>) -> Self {
        Self::build(config, None)
    }

    /// Build a lookup from a configuration, filling unset binding metadata from
    /// `defaults`.
    #[must_use]
    pub fn with_defaults(
        config: BindingConfig<T, K>,
        defaults: &dyn BindingDefaults<T, K>,
    ) -> Self {
        Self::build(config, Some(defaults))
    }

    fn build(config: BindingConfig<T, K>, defaults: Option<&dyn BindingDefaults<T, K>>) -> Self {
        // One group per command, holding one binding per configured item.
        let mut groups: Vec<(String, Vec<Binding<T, K>>)> = Vec::new();
        for (command, value) in config.entries {
            let items = match value {
                BindingValue::Disabled => {
                    remove_group(&mut groups, &command);
                    continue;
                }
                BindingValue::Items(items) => items,
            };
            if items.is_empty() {
                remove_group(&mut groups, &command);
                continue;
            }
            let mut resolved = Vec::with_capacity(items.len());
            for item in items {
                let mut binding = match item {
                    // A bare key carries no command of its own.
                    BindingItem::Key(key) => Binding::new(key, String::new()),
                    BindingItem::Binding(binding) => binding,
                };
                // The entry names the command; the item supplies the metadata.
                binding.command.clone_from(&command);
                if let Some(defaults) = defaults {
                    let supplied = defaults.defaults(&command, &binding);
                    binding.metadata.fill_from(&supplied);
                }
                resolved.push(binding);
            }
            match groups.iter_mut().find(|(name, _)| *name == command) {
                Some(group) => group.1 = resolved,
                None => groups.push((command, resolved)),
            }
        }

        // Each command's bindings stay contiguous, which is what lets `get`
        // return a borrow instead of a collected copy.
        let total = groups.iter().map(|(_, group)| group.len()).sum();
        let mut bindings = Vec::with_capacity(total);
        let mut index = Vec::with_capacity(groups.len());
        for (command, group) in groups {
            let start = bindings.len();
            let len = group.len();
            bindings.extend(group);
            index.push((command, start, len));
        }
        Self { bindings, index }
    }

    /// Every binding, in configuration order.
    #[must_use]
    pub fn bindings(&self) -> &[Binding<T, K>] {
        &self.bindings
    }

    /// One command's bindings, in the order they were configured. Empty when
    /// the command is not configured.
    #[must_use]
    pub fn get(&self, command: &str) -> &[Binding<T, K>] {
        // The index ranges come from the build that flattened `bindings`.
        for (name, start, len) in &self.index {
            if name == command {
                if let Some(found) = self.bindings.get(*start..*start + *len) {
                    return found;
                }
            }
        }
        &[]
    }

    /// Whether the command is configured.
    #[must_use]
    pub fn has(&self, command: &str) -> bool {
        self.index.iter().any(|(name, _, _)| name == command)
    }

    /// Collect the bindings of `commands`, in the order the commands are given.
    ///
    /// A command that is not configured contributes nothing, and a command
    /// named twice contributes its bindings twice. The group holds at most one
    /// reference for each binding in [`BindingLookup::bindings`].
    #[must_use]
    pub fn gather<'a>(&'a self, commands: &[&str]) -> BindingGroup<'a, T, K> {
        let mut group = Vec::new();
        for command in commands {
            let found = self.get(command);
            group.reserve(found.len());
            group.extend(found.iter());
        }
        BindingGroup { bindings: group }
    }
}

/// The bindings gathered for one selection, and the selections taken from them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BindingGroup<'a, T = (), K = KeyEvent> {
    bindings: Vec<&'a Binding<T, K>>,
}

impl<'a, T, K> BindingGroup<'a, T, K> {
    /// Every gathered binding, in gather order.
    #[must_use]
    pub fn bindings(&self) -> &[&'a Binding<T, K>] {
        &self.bindings
    }

    /// Number of gathered bindings.
    #[must_use]
    pub fn len(&self) -> usize {
        self.bindings.len()
    }

    /// Whether nothing was gathered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.bindings.is_empty()
    }

    /// The gathered bindings whose command is in `commands`, in `commands`
    /// order and, within one command, in gather order.
    ///
    /// Inspects at most `commands.len()` by `len()` bindings.
    #[must_use]
    pub fn pick(&self, commands: &[&str]) -> Vec<&'a Binding<T, K>> {
        let mut picked = Vec::new();
        for command in commands {
            for binding in &self.bindings {
                if binding.command() == *command {
                    picked.push(*binding);
                }
            }
        }
        picked
    }

    /// The gathered bindings whose command is not in `commands`, in gather
    /// order. An empty `commands` keeps everything.
    ///
    /// Inspects at most `commands.len()` by `len()` bindings.
    #[must_use]
    pub fn omit(&self, commands: &[&str]) -> Vec<&'a Binding<T, K>> {
        if commands.is_empty() {
            return self.bindings.clone();
        }
        self.bindings
            .iter()
            .filter(|binding| !commands.contains(&binding.command()))
            .copied()
            .collect()
    }
}
