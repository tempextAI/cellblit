//! Plugin, slot, and error types for the plugin-slot system.
//!
//! Ported from upstream OpenTUI `packages/core/src/plugins/types.ts` and the
//! plugin-facing half of `core-slot.ts`. The TypeScript version is generic
//! over a slot-name union and per-slot props; here slot names are plain
//! strings and every slot shares one content type `T` and one context `C`.
//! Per-slot data that upstream passes as props rides in `C`.

use std::fmt;

/// Default cap on the captured error log, mirroring upstream.
const DEFAULT_MAX_ERRORS: usize = 100;

/// How a host combines slot contributions with its own fallback content.
///
/// The registry always resolves contributions in deterministic order; the
/// mode says how many contributions apply and when the host should show its
/// fallback content instead of (or next to) plugin content.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SlotMode {
    /// Host fallback content plus every plugin contribution.
    #[default]
    Append,
    /// Every plugin contribution; fallback only when the slot is empty.
    Replace,
    /// Only the first contribution in deterministic order.
    SingleWinner,
}

/// The lifecycle phase in which a plugin failure was captured.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ErrorPhase {
    /// The setup hook failed during registration.
    Setup,
    /// A slot render function failed while building content.
    Render,
    /// The dispose hook failed during unregistration.
    Dispose,
}

impl fmt::Display for ErrorPhase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::Setup => "setup",
            Self::Render => "render",
            Self::Dispose => "dispose",
        };
        f.write_str(name)
    }
}

/// A captured plugin failure.
///
/// Failures never panic the host: they are recorded on the registry with
/// enough detail (plugin id, slot, phase) to drive an error panel, and are
/// removed with `SlotRegistry::clear_errors`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginError {
    /// Id of the failing plugin.
    pub plugin_id: String,
    /// Slot being built when the failure happened, if any.
    pub slot: Option<String>,
    /// Lifecycle phase in which the failure happened.
    pub phase: ErrorPhase,
    /// Plain-text failure message reported by the plugin.
    pub message: String,
    /// Registry-local counter; later failures have larger values. A counter
    /// rather than a wall-clock timestamp keeps output deterministic.
    pub sequence: u64,
}

impl fmt::Display for PluginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let slot = self.slot.as_deref().unwrap_or("-");
        write!(
            f,
            "{} [{}] @ {}: {}",
            self.plugin_id, self.phase, slot, self.message
        )
    }
}

impl From<&PluginErrorEvent> for PluginError {
    /// The legacy record of an event. The source is dropped, and the
    /// `ErrorPlaceholder` phase becomes `Render`.
    fn from(event: &PluginErrorEvent) -> Self {
        Self {
            plugin_id: event.plugin_id.clone(),
            slot: event.slot.clone(),
            phase: event.phase.legacy(),
            message: event.message.clone(),
            sequence: event.sequence,
        }
    }
}

/// The lifecycle phase of a plugin failure, with every upstream phase.
///
/// Upstream parity: `PluginErrorPhase` (`plugins/types.ts:7`). The older
/// [`ErrorPhase`] has no `ErrorPlaceholder` phase and stays for the
/// [`PluginError`] log.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PluginErrorPhase {
    /// The setup hook failed during registration.
    Setup,
    /// A slot render function failed.
    Render,
    /// The dispose hook failed during unregistration or `clear`.
    Dispose,
    /// The host's failure placeholder failed after a render failure.
    ErrorPlaceholder,
}

impl PluginErrorPhase {
    /// The upstream name: `setup`, `render`, `dispose`, or
    /// `error_placeholder`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Setup => "setup",
            Self::Render => "render",
            Self::Dispose => "dispose",
            Self::ErrorPlaceholder => "error_placeholder",
        }
    }

    /// The nearest legacy phase. A placeholder is built while a slot
    /// renders, so `ErrorPlaceholder` maps to `Render`.
    const fn legacy(self) -> ErrorPhase {
        match self {
            Self::Setup => ErrorPhase::Setup,
            Self::Render | Self::ErrorPlaceholder => ErrorPhase::Render,
            Self::Dispose => ErrorPhase::Dispose,
        }
    }
}

impl fmt::Display for PluginErrorPhase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl From<ErrorPhase> for PluginErrorPhase {
    fn from(phase: ErrorPhase) -> Self {
        match phase {
            ErrorPhase::Setup => Self::Setup,
            ErrorPhase::Render => Self::Render,
            ErrorPhase::Dispose => Self::Dispose,
        }
    }
}

/// The component that reported a plugin failure.
///
/// Upstream parity: `PluginErrorSource` (`plugins/types.ts:9`), the union
/// `"registry" | "core" | (string & {})`. Conversion from a string maps
/// `"registry"` and `"core"` to their variants.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum PluginErrorSource {
    /// The registry: setup and dispose hooks. The default, as upstream.
    #[default]
    Registry,
    /// The slot host that builds content. `SlotRegistry::resolve` reports
    /// render failures with this source, as the upstream core slot host does.
    Core,
    /// Any other reporter, named by the host.
    Custom(String),
}

impl PluginErrorSource {
    /// The upstream name: `registry`, `core`, or the custom name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Registry => "registry",
            Self::Core => "core",
            Self::Custom(name) => name,
        }
    }
}

impl fmt::Display for PluginErrorSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl From<&str> for PluginErrorSource {
    fn from(name: &str) -> Self {
        match name {
            "registry" => Self::Registry,
            "core" => Self::Core,
            other => Self::Custom(other.to_string()),
        }
    }
}

impl From<String> for PluginErrorSource {
    fn from(name: String) -> Self {
        match name.as_str() {
            "registry" => Self::Registry,
            "core" => Self::Core,
            _ => Self::Custom(name),
        }
    }
}

/// A captured plugin failure with its source.
///
/// Upstream parity: `PluginErrorEvent` (`plugins/types.ts:11-18`). The
/// failure is a plain-text message instead of an `Error` object. A
/// registry-local `sequence` replaces the wall-clock `timestamp` and keeps
/// output deterministic.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginErrorEvent {
    /// Id of the failing plugin.
    pub plugin_id: String,
    /// Slot being built when the failure happened, if any.
    pub slot: Option<String>,
    /// Lifecycle phase in which the failure happened.
    pub phase: PluginErrorPhase,
    /// Component that reported the failure.
    pub source: PluginErrorSource,
    /// Plain-text failure message.
    pub message: String,
    /// Registry-local counter shared with [`PluginError::sequence`]; later
    /// failures have larger values.
    pub sequence: u64,
}

impl fmt::Display for PluginErrorEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let slot = self.slot.as_deref().unwrap_or("-");
        write!(
            f,
            "{} [{}, {}] @ {}: {}",
            self.plugin_id, self.phase, self.source, slot, self.message
        )
    }
}

/// A failure that a host reports through `SlotRegistry::report_plugin_error`.
///
/// Upstream parity: `PluginErrorReport` (`plugins/types.ts:20-26`). A missing
/// source means [`PluginErrorSource::Registry`], as upstream.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginErrorReport {
    /// Id of the failing plugin.
    pub plugin_id: String,
    /// Slot being built when the failure happened, if any.
    pub slot: Option<String>,
    /// Lifecycle phase in which the failure happened.
    pub phase: PluginErrorPhase,
    /// Component that reports the failure.
    pub source: Option<PluginErrorSource>,
    /// Plain-text failure message.
    pub message: String,
}

impl PluginErrorReport {
    /// A report with no slot and no source.
    #[must_use]
    pub fn new(
        plugin_id: impl Into<String>,
        phase: PluginErrorPhase,
        message: impl Into<String>,
    ) -> Self {
        Self {
            plugin_id: plugin_id.into(),
            slot: None,
            phase,
            source: None,
            message: message.into(),
        }
    }

    /// Set the slot.
    #[must_use]
    pub fn with_slot(mut self, slot: impl Into<String>) -> Self {
        self.slot = Some(slot.into());
        self
    }

    /// Set the source.
    #[must_use]
    pub fn with_source(mut self, source: impl Into<PluginErrorSource>) -> Self {
        self.source = Some(source.into());
        self
    }
}

/// Why `SlotRegistry::register` rejected a plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegisterError {
    /// A plugin with the same id is already registered.
    DuplicateId(String),
    /// The plugin's setup hook failed. The failure is also recorded on the
    /// registry as a `PluginError` with phase `Setup`.
    SetupFailed(String),
}

impl fmt::Display for RegisterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateId(id) => {
                write!(f, "plugin with id \"{id}\" is already registered")
            }
            Self::SetupFailed(id) => write!(f, "setup hook of plugin \"{id}\" failed"),
        }
    }
}

impl std::error::Error for RegisterError {}

/// A slot render function: builds one slot's content from the shared
/// context, or returns a failure message.
///
/// Upstream parity: `SlotRenderer` (`plugins/types.ts:28-31`) and
/// `CoreSlotRenderer` (`plugins/core-slot.ts:19-22`). Upstream also passes
/// per-slot props; here that data rides in the context `C`. A failure is an
/// `Err` instead of a thrown error.
pub type SlotRenderer<T, C> = dyn Fn(&C) -> Result<T, String>;

/// Builds one slot's content from the shared context.
type RenderFn<T, C> = Box<SlotRenderer<T, C>>;

/// Optional hook run once when the plugin is registered.
type SetupFn<C> = Box<dyn Fn(&C) -> Result<(), String>>;

/// Optional hook run once when the plugin is unregistered.
type DisposeFn = Box<dyn Fn() -> Result<(), String>>;

/// A plugin: an id, an explicit ordering key, optional lifecycle hooks, and
/// one render function per slot it contributes to.
///
/// Built with chained calls and handed to `SlotRegistry::register`:
///
/// ```
/// use cellblit::plugins::Plugin;
///
/// let plugin: Plugin<String, ()> = Plugin::new("status")
///     .with_order(10)
///     .contribute("header", |_ctx: &()| Ok("status ready".to_string()));
/// assert_eq!(plugin.id(), "status");
/// ```
pub struct Plugin<T, C> {
    id: String,
    order: i32,
    setup: Option<SetupFn<C>>,
    dispose: Option<DisposeFn>,
    contributions: Vec<(String, RenderFn<T, C>)>,
}

impl<T, C> Plugin<T, C> {
    /// Create a plugin with the given id and the default order (0).
    #[must_use]
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            order: 0,
            setup: None,
            dispose: None,
            contributions: Vec::new(),
        }
    }

    /// Set the explicit ordering key. Lower values sort first.
    #[must_use]
    pub fn with_order(mut self, order: i32) -> Self {
        self.order = order;
        self
    }

    /// Set the setup hook, run once when the plugin is registered. If it
    /// returns an error the registration is rejected and the failure is
    /// recorded on the registry.
    #[must_use]
    pub fn on_setup(mut self, setup: impl Fn(&C) -> Result<(), String> + 'static) -> Self {
        self.setup = Some(Box::new(setup));
        self
    }

    /// Set the dispose hook, run once when the plugin is unregistered. A
    /// failure is recorded on the registry but does not block removal.
    #[must_use]
    pub fn on_dispose(mut self, dispose: impl Fn() -> Result<(), String> + 'static) -> Self {
        self.dispose = Some(Box::new(dispose));
        self
    }

    /// Contribute content to the named slot. A later `contribute` call for
    /// the same slot replaces the earlier one; a plugin holds at most one
    /// render function per slot, as upstream does.
    #[must_use]
    pub fn contribute(
        mut self,
        slot: impl Into<String>,
        render: impl Fn(&C) -> Result<T, String> + 'static,
    ) -> Self {
        let slot = slot.into();
        self.contributions.retain(|(name, _)| *name != slot);
        self.contributions.push((slot, Box::new(render)));
        self
    }

    /// The plugin id.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The explicit ordering key.
    #[must_use]
    pub fn order(&self) -> i32 {
        self.order
    }

    /// True when this plugin has a render function for `slot`.
    #[must_use]
    pub fn contributes_to(&self, slot: &str) -> bool {
        self.contributions.iter().any(|(name, _)| name == slot)
    }

    /// Registry-side order update (`SlotRegistry::set_order`).
    pub(crate) fn set_order(&mut self, order: i32) {
        self.order = order;
    }

    /// The render function for `slot`, if this plugin contributes to it.
    pub(crate) fn render_for(&self, slot: &str) -> Option<&RenderFn<T, C>> {
        self.contributions
            .iter()
            .find(|(name, _)| name == slot)
            .map(|(_, render)| render)
    }

    /// Run the setup hook. Ok when no hook is set.
    pub(crate) fn run_setup(&self, context: &C) -> Result<(), String> {
        self.setup.as_ref().map_or(Ok(()), |setup| setup(context))
    }

    /// Run the dispose hook. Ok when no hook is set.
    pub(crate) fn run_dispose(&self) -> Result<(), String> {
        self.dispose.as_ref().map_or(Ok(()), |dispose| dispose())
    }
}

/// One resolved contribution: the plugin that produced it and a reference to
/// its cached content.
#[derive(Debug)]
pub struct SlotEntry<'a, T> {
    /// Id of the contributing plugin.
    pub plugin_id: &'a str,
    /// The plugin's explicit ordering key.
    pub order: i32,
    /// Content built by the plugin's render function, served from cache.
    pub content: &'a T,
}

/// One contribution resolved without building it: the plugin id and its
/// render function.
///
/// Upstream parity: `ResolvedSlotRenderer` (`plugins/types.ts:43-46`) and
/// `CoreResolvedSlotRenderer` (`plugins/core-slot.ts:51-57`), returned by
/// `SlotRegistry::resolve_entries`.
#[non_exhaustive]
pub struct ResolvedSlotRenderer<'a, T, C> {
    /// Id of the contributing plugin.
    pub id: &'a str,
    /// The plugin's render function for the slot.
    pub renderer: &'a SlotRenderer<T, C>,
}

impl<T, C> fmt::Debug for ResolvedSlotRenderer<'_, T, C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResolvedSlotRenderer")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// Identity of a listener registered on one `SlotRegistry`.
///
/// Ids are not unique across registries: each registry counts its ids from
/// 0, so another registry can hold the same id for its own listener. Pass an
/// id only to the registry that returned it. Upstream returns an unsubscribe
/// function bound to its registry, so it cannot make this mistake.
///
/// A listener or the options callback that panics is not caught. The panic
/// leaves the registry method that ran it, after the registry state has
/// already changed. Upstream catches an exception from a listener or the
/// callback, logs it with `console.error`, and goes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SlotListenerId(u64);

/// A plugin-error listener or callback.
pub(super) type ErrorListener = Box<dyn FnMut(&PluginErrorEvent)>;

/// The registry's change listeners, the batch state that holds their
/// notifications back, and the counter for every listener id.
#[derive(Default)]
pub(super) struct ChangeListeners {
    listeners: Vec<(SlotListenerId, Box<dyn FnMut()>)>,
    next_id: u64,
    batch_depth: u32,
    pending: bool,
}

impl ChangeListeners {
    /// A fresh id for a change or error listener of this registry.
    pub(super) fn next_id(&mut self) -> SlotListenerId {
        let id = SlotListenerId(self.next_id);
        self.next_id += 1;
        id
    }

    pub(super) fn add(&mut self, id: SlotListenerId, listener: Box<dyn FnMut()>) {
        self.listeners.push((id, listener));
    }

    pub(super) fn remove(&mut self, id: SlotListenerId) -> bool {
        let before = self.listeners.len();
        self.listeners.retain(|(listener_id, _)| *listener_id != id);
        self.listeners.len() != before
    }

    /// Run every listener now, or once when the outermost batch ends.
    pub(super) fn notify(&mut self) {
        if self.batch_depth > 0 {
            self.pending = true;
        } else {
            self.flush();
        }
    }

    pub(super) fn begin_batch(&mut self) {
        self.batch_depth += 1;
    }

    pub(super) fn end_batch(&mut self) {
        self.batch_depth = self.batch_depth.saturating_sub(1);
        if self.batch_depth == 0 && self.pending {
            self.pending = false;
            self.flush();
        }
    }

    fn flush(&mut self) {
        for (_, listener) in &mut self.listeners {
            listener();
        }
    }
}

/// How `SlotRegistryOptions` changes the plugin-error callback.
#[derive(Default)]
enum CallbackChange {
    /// Leave the callback as it is.
    #[default]
    Keep,
    /// Install this callback.
    Set(ErrorListener),
    /// Remove the callback.
    Remove,
}

/// Options for `SlotRegistry::with_options` and `SlotRegistry::configure`.
///
/// Upstream parity: `SlotRegistryOptions` (`plugins/registry.ts:27-31`). An
/// option that is not set leaves the registry value unchanged, as an absent
/// upstream key does. Upstream resets an option to its default when the key
/// is present with `undefined`; here the caller sets the default value
/// (`false`, 100) or calls `without_on_plugin_error`.
#[non_exhaustive]
#[derive(Default)]
pub struct SlotRegistryOptions {
    on_plugin_error: CallbackChange,
    debug_plugin_errors: Option<bool>,
    max_plugin_errors: Option<usize>,
}

impl SlotRegistryOptions {
    /// Options that change nothing.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Call `callback` for every captured failure, after the listeners added
    /// with `SlotRegistry::on_plugin_error`. Upstream: `onPluginError`.
    #[must_use]
    pub fn with_on_plugin_error(
        mut self,
        callback: impl FnMut(&PluginErrorEvent) + 'static,
    ) -> Self {
        self.on_plugin_error = CallbackChange::Set(Box::new(callback));
        self
    }

    /// Remove the plugin-error callback. Upstream: `onPluginError: undefined`.
    #[must_use]
    pub fn without_on_plugin_error(mut self) -> Self {
        self.on_plugin_error = CallbackChange::Remove;
        self
    }

    /// Emit a `tracing` debug event for every captured failure (default
    /// false). Upstream: `debugPluginErrors`, which writes to the console.
    #[must_use]
    pub fn with_debug_plugin_errors(mut self, enabled: bool) -> Self {
        self.debug_plugin_errors = Some(enabled);
        self
    }

    /// Cap the captured error log (default 100). The cap applies at the next
    /// captured failure, as upstream. Upstream: `maxPluginErrors`.
    #[must_use]
    pub fn with_max_plugin_errors(mut self, max: usize) -> Self {
        self.max_plugin_errors = Some(max);
        self
    }
}

impl fmt::Debug for SlotRegistryOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let callback = match self.on_plugin_error {
            CallbackChange::Keep => "keep",
            CallbackChange::Set(_) => "set",
            CallbackChange::Remove => "remove",
        };
        f.debug_struct("SlotRegistryOptions")
            .field("on_plugin_error", &callback)
            .field("debug_plugin_errors", &self.debug_plugin_errors)
            .field("max_plugin_errors", &self.max_plugin_errors)
            .finish()
    }
}

/// The registry's captured failures and the code that observes them.
///
/// Two logs stay in step: full events and their legacy `PluginError`
/// records. Both are trimmed to the same cap.
pub(super) struct ErrorLog {
    events: Vec<PluginErrorEvent>,
    legacy: Vec<PluginError>,
    next_sequence: u64,
    max: usize,
    debug: bool,
    listeners: Vec<(SlotListenerId, ErrorListener)>,
    callback: Option<ErrorListener>,
}

impl ErrorLog {
    pub(super) fn new() -> Self {
        Self {
            events: Vec::new(),
            legacy: Vec::new(),
            next_sequence: 0,
            max: DEFAULT_MAX_ERRORS,
            debug: false,
            listeners: Vec::new(),
            callback: None,
        }
    }

    pub(super) fn events(&self) -> &[PluginErrorEvent] {
        &self.events
    }

    pub(super) fn legacy(&self) -> &[PluginError] {
        &self.legacy
    }

    /// Empty both logs. The sequence counter keeps growing.
    pub(super) fn clear(&mut self) {
        self.events.clear();
        self.legacy.clear();
    }

    /// Set the cap and trim now (`SlotRegistry::with_max_errors`).
    pub(super) fn set_max_and_trim(&mut self, max: usize) {
        self.max = max;
        self.trim();
    }

    /// Apply the options that are set. The cap applies at the next report.
    pub(super) fn configure(&mut self, options: SlotRegistryOptions) {
        if let Some(debug) = options.debug_plugin_errors {
            self.debug = debug;
        }
        if let Some(max) = options.max_plugin_errors {
            self.max = max;
        }
        match options.on_plugin_error {
            CallbackChange::Keep => {}
            CallbackChange::Set(callback) => self.callback = Some(callback),
            CallbackChange::Remove => self.callback = None,
        }
    }

    pub(super) fn add_listener(&mut self, id: SlotListenerId, listener: ErrorListener) {
        self.listeners.push((id, listener));
    }

    pub(super) fn remove_listener(&mut self, id: SlotListenerId) -> bool {
        let before = self.listeners.len();
        self.listeners.retain(|(listener_id, _)| *listener_id != id);
        self.listeners.len() != before
    }

    /// Record a failure in upstream order: append, trim, debug event,
    /// listeners in registration order, then the options callback.
    pub(super) fn report(&mut self, report: PluginErrorReport) -> PluginErrorEvent {
        let event = PluginErrorEvent {
            plugin_id: report.plugin_id,
            slot: report.slot,
            phase: report.phase,
            source: report.source.unwrap_or_default(),
            message: report.message,
            sequence: self.next_sequence,
        };
        self.next_sequence += 1;
        self.legacy.push(PluginError::from(&event));
        self.events.push(event.clone());
        self.trim();

        if self.debug {
            tracing::debug!(
                plugin = %event.plugin_id,
                phase = %event.phase,
                source = %event.source,
                slot = ?event.slot,
                error = %event.message,
                "slot registry captured a plugin error"
            );
        }
        for (_, listener) in &mut self.listeners {
            listener(&event);
        }
        if let Some(callback) = self.callback.as_mut() {
            callback(&event);
        }
        event
    }

    fn trim(&mut self) {
        if self.events.len() > self.max {
            let excess = self.events.len() - self.max;
            self.events.drain(..excess);
            self.legacy.drain(..excess);
        }
    }
}
