//! Slot registry: deterministic ordering, cached content, error capture,
//! change subscriptions, and batching.
//!
//! Ported from upstream OpenTUI `packages/core/src/plugins/registry.ts` plus
//! the registry-facing half of `core-slot.ts`. The upstream registry is keyed
//! to a renderer instance through a global store; here the registry is a plain
//! value the host owns, which keeps the module free of global state.

use std::collections::HashMap;
use std::panic::{self, AssertUnwindSafe};

use super::slot::{
    ChangeListeners, ErrorLog, Plugin, PluginError, PluginErrorEvent, PluginErrorPhase,
    PluginErrorReport, PluginErrorSource, RegisterError, ResolvedSlotRenderer, SlotEntry,
    SlotListenerId, SlotMode, SlotRegistryOptions,
};

/// Cached build result for one (plugin, slot) pair.
enum Cached<T> {
    /// Content built and ready to serve.
    Ready(T),
    /// The last build failed. The failure is already recorded on the
    /// registry; the slot is not rebuilt until this entry is invalidated,
    /// so one failure produces one error event, not one per frame.
    Failed,
}

/// A registered plugin plus its registration bookkeeping.
struct Entry<T, C> {
    plugin: Plugin<T, C>,
    /// Monotonic registration counter; ties on explicit order fall back to
    /// registration order, then to the plugin id, as upstream sorts.
    registration_order: u64,
    /// Built content per slot name. A missing key means "not built yet".
    cache: HashMap<String, Cached<T>>,
}

/// Registry of plugins contributing cached content to named slots.
///
/// `T` is the content a render function produces (text lines, a panel
/// struct, a retained renderable — the host decides). `C` is the shared
/// context handed to every render function; the registry owns it.
///
/// # Example
///
/// ```
/// use cellblit::plugins::{Plugin, SlotRegistry};
///
/// let mut registry: SlotRegistry<String, u32> = SlotRegistry::new(7);
/// registry
///     .register(Plugin::new("greeter").contribute("header", |value: &u32| {
///         Ok(format!("value={value}"))
///     }))
///     .expect("first registration cannot collide");
///
/// let entries = registry.resolve("header");
/// assert_eq!(entries[0].content.as_str(), "value=7");
/// ```
pub struct SlotRegistry<T, C = ()> {
    entries: Vec<Entry<T, C>>,
    context: C,
    error_log: ErrorLog,
    next_registration: u64,
    listeners: ChangeListeners,
}

impl<T, C> SlotRegistry<T, C> {
    /// Create an empty registry owning the shared render context.
    #[must_use]
    pub fn new(context: C) -> Self {
        Self {
            entries: Vec::new(),
            context,
            error_log: ErrorLog::new(),
            next_registration: 0,
            listeners: ChangeListeners::default(),
        }
    }

    /// Create an empty registry with options. Upstream:
    /// `new SlotRegistry(renderer, context, options)`. The registry is not
    /// bound to a renderer, so setup hooks receive the context only.
    #[must_use]
    pub fn with_options(context: C, options: SlotRegistryOptions) -> Self {
        let mut registry = Self::new(context);
        registry.configure(options);
        registry
    }

    /// Apply the options that are set and keep the others. Upstream:
    /// `configure`. A smaller error cap applies at the next captured failure.
    pub fn configure(&mut self, options: SlotRegistryOptions) {
        self.error_log.configure(options);
    }

    /// Cap the captured error log at `max` entries (default 100). When the
    /// log overflows, the oldest entries are dropped first.
    #[must_use]
    pub fn with_max_errors(mut self, max: usize) -> Self {
        self.error_log.set_max_and_trim(max);
        self
    }

    /// The shared render context.
    #[must_use]
    pub fn context(&self) -> &C {
        &self.context
    }

    /// Mutable access to the shared render context.
    ///
    /// Changing the context does not rebuild anything by itself: cached
    /// content stays as-is until the host calls one of the invalidate
    /// methods. That separation is what makes caching observable.
    pub fn context_mut(&mut self) -> &mut C {
        &mut self.context
    }

    /// Register a plugin. Its setup hook (if any) runs immediately with the
    /// shared context. A registration notifies the `subscribe` listeners.
    ///
    /// Upstream returns an unregister function and does not throw on a setup
    /// failure; here the host calls `unregister` and gets a typed error.
    ///
    /// # Errors
    ///
    /// - `RegisterError::DuplicateId` when a plugin with the same id is
    ///   already registered; the existing plugin is untouched.
    /// - `RegisterError::SetupFailed` when the setup hook fails; the plugin
    ///   is not registered, no listener is notified, and the failure is
    ///   recorded with phase `Setup` and source `Registry`.
    pub fn register(&mut self, plugin: Plugin<T, C>) -> Result<(), RegisterError> {
        if self.is_registered(plugin.id()) {
            return Err(RegisterError::DuplicateId(plugin.id().to_string()));
        }

        if let Err(message) = plugin.run_setup(&self.context) {
            let id = plugin.id().to_string();
            self.error_log.report(PluginErrorReport::new(
                id.clone(),
                PluginErrorPhase::Setup,
                message,
            ));
            return Err(RegisterError::SetupFailed(id));
        }

        let registration_order = self.next_registration;
        self.next_registration += 1;
        self.entries.push(Entry {
            plugin,
            registration_order,
            cache: HashMap::new(),
        });
        self.listeners.notify();
        Ok(())
    }

    /// Unregister a plugin by id, dropping its contributions and cached
    /// content. Its dispose hook (if any) runs; a dispose failure is
    /// recorded with source `Registry`, but the plugin is removed regardless.
    /// A removal notifies the `subscribe` listeners.
    ///
    /// Returns false when no plugin with that id is registered.
    pub fn unregister(&mut self, id: &str) -> bool {
        let Some(position) = self.entries.iter().position(|e| e.plugin.id() == id) else {
            return false;
        };
        let entry = self.entries.remove(position);
        if let Err(message) = entry.plugin.run_dispose() {
            self.error_log.report(PluginErrorReport::new(
                id,
                PluginErrorPhase::Dispose,
                message,
            ));
        }
        self.listeners.notify();
        true
    }

    /// Unregister every plugin. Upstream: `clear`.
    ///
    /// Dispose hooks run in registration order after all plugins are
    /// removed. Each dispose failure is recorded with source `Registry`. The
    /// `subscribe` listeners are notified once; an empty registry notifies
    /// nobody.
    pub fn clear(&mut self) {
        if self.entries.is_empty() {
            return;
        }
        let entries = std::mem::take(&mut self.entries);
        for entry in entries {
            if let Err(message) = entry.plugin.run_dispose() {
                self.error_log.report(PluginErrorReport::new(
                    entry.plugin.id(),
                    PluginErrorPhase::Dispose,
                    message,
                ));
            }
        }
        self.listeners.notify();
    }

    /// True when a plugin with this id is registered.
    #[must_use]
    pub fn is_registered(&self, id: &str) -> bool {
        self.entries.iter().any(|e| e.plugin.id() == id)
    }

    /// Number of registered plugins.
    #[must_use]
    pub fn plugin_count(&self) -> usize {
        self.entries.len()
    }

    /// Ids of all registered plugins in deterministic resolve order.
    #[must_use]
    pub fn plugin_ids(&self) -> Vec<&str> {
        self.sorted_indices(None)
            .into_iter()
            .map(|index| self.entries[index].plugin.id())
            .collect()
    }

    /// Change a plugin's explicit ordering key. Cached content is kept:
    /// ordering only affects the sequence `resolve` returns, not the
    /// content itself. Returns false when the id is unknown.
    ///
    /// Upstream: `updateOrder`. A changed key notifies the `subscribe`
    /// listeners; the same key returns true and notifies nobody.
    pub fn set_order(&mut self, id: &str, order: i32) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|e| e.plugin.id() == id) else {
            return false;
        };
        if entry.plugin.order() != order {
            entry.plugin.set_order(order);
            self.listeners.notify();
        }
        true
    }

    /// Drop cached content for one slot across all plugins. The next
    /// `resolve` of that slot rebuilds it.
    pub fn invalidate_slot(&mut self, slot: &str) {
        for entry in &mut self.entries {
            entry.cache.remove(slot);
        }
    }

    /// Drop cached content for one plugin across all slots. Returns false
    /// when the id is unknown.
    pub fn invalidate_plugin(&mut self, id: &str) -> bool {
        self.entries
            .iter_mut()
            .find(|e| e.plugin.id() == id)
            .is_some_and(|entry| {
                entry.cache.clear();
                true
            })
    }

    /// Drop all cached content. The next `resolve` rebuilds every slot.
    pub fn invalidate_all(&mut self) {
        for entry in &mut self.entries {
            entry.cache.clear();
        }
    }

    /// The render functions contributing to `slot`, in deterministic order,
    /// without building or caching anything. Upstream: `resolveEntries`;
    /// upstream `resolve` is the same list without the ids.
    ///
    /// A host that calls these functions itself reports their failures with
    /// `report_plugin_error`.
    #[must_use]
    pub fn resolve_entries(&self, slot: &str) -> Vec<ResolvedSlotRenderer<'_, T, C>> {
        self.sorted_indices(Some(slot))
            .into_iter()
            .filter_map(|index| {
                let plugin = &self.entries[index].plugin;
                plugin
                    .render_for(slot)
                    .map(|renderer| ResolvedSlotRenderer {
                        id: plugin.id(),
                        renderer: renderer.as_ref(),
                    })
            })
            .collect()
    }

    /// Resolve a slot in `Append` mode: every contribution, deterministic
    /// order. See `resolve_with_mode`.
    #[must_use]
    pub fn resolve(&mut self, slot: &str) -> Vec<SlotEntry<'_, T>> {
        self.resolve_with_mode(slot, SlotMode::Append)
    }

    /// Resolve a slot: build any missing cached content, then serve the
    /// cached entries in deterministic order (explicit order, then
    /// registration order, then plugin id).
    ///
    /// `SlotMode::SingleWinner` considers only the first contribution;
    /// `Append` and `Replace` both return every contribution — the modes
    /// differ only in how the host mixes in fallback content.
    ///
    /// A render failure is recorded once with phase `Render` and source
    /// `Core`, as the upstream core slot host reports it. The failing entry
    /// is skipped, and the plugin is not asked again for that slot until the
    /// cache is invalidated.
    #[must_use]
    pub fn resolve_with_mode(&mut self, slot: &str, mode: SlotMode) -> Vec<SlotEntry<'_, T>> {
        let mut indices = self.sorted_indices(Some(slot));
        if mode == SlotMode::SingleWinner {
            indices.truncate(1);
        }

        // Build phase: fill missing cache entries, collecting failures so
        // the error log is updated exactly once per failed build.
        let mut failures: Vec<(String, String)> = Vec::new();
        for &index in &indices {
            let entry = &mut self.entries[index];
            if entry.cache.contains_key(slot) {
                continue;
            }
            let Some(render) = entry.plugin.render_for(slot) else {
                continue;
            };
            match render(&self.context) {
                Ok(content) => {
                    entry.cache.insert(slot.to_string(), Cached::Ready(content));
                }
                Err(message) => {
                    entry.cache.insert(slot.to_string(), Cached::Failed);
                    failures.push((entry.plugin.id().to_string(), message));
                }
            }
        }
        for (plugin_id, message) in failures {
            self.error_log.report(
                PluginErrorReport::new(plugin_id, PluginErrorPhase::Render, message)
                    .with_slot(slot)
                    .with_source(PluginErrorSource::Core),
            );
        }

        // Serve phase: cached content only, in deterministic order.
        let mut resolved = Vec::new();
        for index in indices {
            let entry = &self.entries[index];
            if let Some(Cached::Ready(content)) = entry.cache.get(slot) {
                resolved.push(SlotEntry {
                    plugin_id: entry.plugin.id(),
                    order: entry.plugin.order(),
                    content,
                });
            }
        }
        resolved
    }

    /// Captured plugin failures, oldest first, as legacy records without the
    /// source. An `ErrorPlaceholder` failure appears with phase `Render`.
    #[must_use]
    pub fn errors(&self) -> &[PluginError] {
        self.error_log.legacy()
    }

    /// Captured plugin failures, oldest first, with phase and source.
    /// Upstream: `getPluginErrors`. Holds the same failures as `errors`.
    #[must_use]
    pub fn plugin_errors(&self) -> &[PluginErrorEvent] {
        self.error_log.events()
    }

    /// Clear the captured error log. The sequence counter keeps growing so
    /// later failures still sort after earlier ones. Upstream:
    /// `clearPluginErrors`.
    pub fn clear_errors(&mut self) {
        self.error_log.clear();
    }

    /// Record a failure that the host caught, for example while it calls a
    /// function from `resolve_entries` or builds a failure placeholder.
    /// Upstream: `reportPluginError`.
    ///
    /// The event is appended and the log is trimmed to its cap. Then the
    /// `on_plugin_error` listeners run in registration order, and then the
    /// options callback runs. The returned event is the one they saw, even
    /// when the cap already dropped it from the log.
    pub fn report_plugin_error(&mut self, report: PluginErrorReport) -> PluginErrorEvent {
        self.error_log.report(report)
    }

    /// Call `listener` after every registration, unregistration, order
    /// change, and non-empty `clear`. Upstream: `subscribe`. Resolving and
    /// invalidating notify nobody.
    ///
    /// A listener cannot reach the registry, so it usually sets a flag that
    /// the host reads before its next frame. A panic in a listener is not
    /// caught (see [`SlotListenerId`]).
    pub fn subscribe(&mut self, listener: impl FnMut() + 'static) -> SlotListenerId {
        let id = self.listeners.next_id();
        self.listeners.add(id, Box::new(listener));
        id
    }

    /// Remove a listener added with `subscribe`. Returns whether it was
    /// present.
    pub fn unsubscribe(&mut self, id: SlotListenerId) -> bool {
        self.listeners.remove(id)
    }

    /// Call `listener` for every captured failure. Upstream: `onPluginError`.
    pub fn on_plugin_error(
        &mut self,
        listener: impl FnMut(&PluginErrorEvent) + 'static,
    ) -> SlotListenerId {
        let id = self.listeners.next_id();
        self.error_log.add_listener(id, Box::new(listener));
        id
    }

    /// Remove a listener added with `on_plugin_error`. Returns whether it
    /// was present.
    pub fn off_plugin_error(&mut self, id: SlotListenerId) -> bool {
        self.error_log.remove_listener(id)
    }

    /// Run `run` with change notifications held back. Upstream: `batch`.
    ///
    /// Batches nest. When the outermost batch ends, the `subscribe`
    /// listeners run once if any change happened inside it. If `run`
    /// panics, the batch still ends and the panic then continues, as
    /// upstream's `finally` does.
    pub fn batch<R>(&mut self, run: impl FnOnce(&mut Self) -> R) -> R {
        self.listeners.begin_batch();
        let outcome = panic::catch_unwind(AssertUnwindSafe(|| run(self)));
        self.listeners.end_batch();
        match outcome {
            Ok(value) => value,
            Err(payload) => panic::resume_unwind(payload),
        }
    }

    /// Indices of entries contributing to `slot` (all entries when `None`),
    /// sorted by (explicit order, registration order, plugin id). Recomputed
    /// per call: registries hold a handful of plugins and recomputing keeps
    /// registration and reorder paths free of cache bookkeeping.
    fn sorted_indices(&self, slot: Option<&str>) -> Vec<usize> {
        let mut indices: Vec<usize> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| slot.is_none_or(|name| entry.plugin.contributes_to(name)))
            .map(|(index, _)| index)
            .collect();
        indices.sort_by(|&a, &b| {
            let left = &self.entries[a];
            let right = &self.entries[b];
            left.plugin
                .order()
                .cmp(&right.plugin.order())
                .then(left.registration_order.cmp(&right.registration_order))
                .then_with(|| left.plugin.id().cmp(right.plugin.id()))
        });
        indices
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::ErrorPhase;
    use std::cell::Cell;
    use std::rc::Rc;

    /// A plugin whose single contribution echoes a fixed string.
    fn text_plugin(id: &str, order: i32, slot: &str, output: &str) -> Plugin<String, u32> {
        let output = output.to_string();
        Plugin::new(id)
            .with_order(order)
            .contribute(slot, move |_ctx| Ok(output.clone()))
    }

    /// A plugin that counts how many times its render function runs.
    fn counting_plugin(id: &str, slot: &str, builds: &Rc<Cell<u32>>) -> Plugin<String, u32> {
        let builds = Rc::clone(builds);
        Plugin::new(id).contribute(slot, move |ctx| {
            builds.set(builds.get() + 1);
            Ok(format!("ctx={ctx}"))
        })
    }

    fn resolved_ids(registry: &mut SlotRegistry<String, u32>, slot: &str) -> Vec<String> {
        registry
            .resolve(slot)
            .iter()
            .map(|entry| entry.plugin_id.to_string())
            .collect()
    }

    #[test]
    fn resolve_orders_by_explicit_order_key() {
        // Registration order deliberately disagrees with the explicit keys.
        let mut registry = SlotRegistry::new(0);
        registry
            .register(text_plugin("late", 20, "header", "c"))
            .unwrap();
        registry
            .register(text_plugin("early", 0, "header", "a"))
            .unwrap();
        registry
            .register(text_plugin("middle", 10, "header", "b"))
            .unwrap();

        assert_eq!(
            resolved_ids(&mut registry, "header"),
            ["early", "middle", "late"]
        );
    }

    #[test]
    fn resolve_order_is_stable_across_registration_permutations() {
        // The upstream sort key (order, registration order, id) makes the
        // resolved sequence independent of registration order whenever the
        // explicit keys differ. Check every permutation of three plugins.
        let ids = ["alpha", "beta", "gamma"];
        let orders = [30, 10, 20];
        let permutations: [[usize; 3]; 6] = [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ];

        for permutation in permutations {
            let mut registry = SlotRegistry::new(0);
            for index in permutation {
                registry
                    .register(text_plugin(ids[index], orders[index], "header", "x"))
                    .unwrap();
            }
            assert_eq!(
                resolved_ids(&mut registry, "header"),
                ["beta", "gamma", "alpha"],
                "permutation {permutation:?} broke deterministic ordering"
            );
        }
    }

    #[test]
    fn equal_orders_fall_back_to_registration_order() {
        let mut registry = SlotRegistry::new(0);
        registry
            .register(text_plugin("second-registered", 5, "header", "x"))
            .unwrap();
        registry
            .register(text_plugin("a-first-by-id", 5, "header", "y"))
            .unwrap();

        // Same explicit order: registration wins over the alphabetical id.
        assert_eq!(
            resolved_ids(&mut registry, "header"),
            ["second-registered", "a-first-by-id"]
        );
    }

    #[test]
    fn resolve_builds_once_until_invalidated() {
        let builds = Rc::new(Cell::new(0));
        let mut registry = SlotRegistry::new(1);
        registry
            .register(counting_plugin("cached", "header", &builds))
            .unwrap();

        let _ = registry.resolve("header");
        let _ = registry.resolve("header");
        assert_eq!(builds.get(), 1, "second resolve must serve the cache");

        registry.invalidate_slot("header");
        let _ = registry.resolve("header");
        assert_eq!(builds.get(), 2, "invalidation must force a rebuild");
    }

    #[test]
    fn context_change_without_invalidate_serves_stale_cache() {
        // The cache is keyed to invalidation, not to context changes: this
        // is what lets a host mutate per-frame data cheaply and rebuild only
        // when it decides content should change.
        let builds = Rc::new(Cell::new(0));
        let mut registry = SlotRegistry::new(1);
        registry
            .register(counting_plugin("cached", "header", &builds))
            .unwrap();

        assert_eq!(registry.resolve("header")[0].content.as_str(), "ctx=1");
        *registry.context_mut() = 2;
        assert_eq!(
            registry.resolve("header")[0].content.as_str(),
            "ctx=1",
            "context change alone must not rebuild"
        );

        registry.invalidate_all();
        assert_eq!(registry.resolve("header")[0].content.as_str(), "ctx=2");
    }

    #[test]
    fn unregister_removes_contributions_and_cached_content() {
        let mut registry = SlotRegistry::new(0);
        registry
            .register(text_plugin("keep", 0, "header", "kept"))
            .unwrap();
        registry
            .register(text_plugin("drop", 10, "header", "dropped"))
            .unwrap();
        let _ = registry.resolve("header");

        assert!(registry.unregister("drop"));
        assert_eq!(resolved_ids(&mut registry, "header"), ["keep"]);
        assert!(!registry.is_registered("drop"));
        assert!(
            !registry.unregister("drop"),
            "second unregister must report absence"
        );
    }

    #[test]
    fn duplicate_plugin_id_is_rejected_and_original_kept() {
        let mut registry = SlotRegistry::new(0);
        registry
            .register(text_plugin("dup", 0, "header", "original"))
            .unwrap();

        let rejected = registry.register(text_plugin("dup", 5, "header", "impostor"));
        assert_eq!(rejected, Err(RegisterError::DuplicateId("dup".to_string())));
        assert_eq!(registry.plugin_count(), 1);
        assert_eq!(registry.resolve("header")[0].content.as_str(), "original");
    }

    #[test]
    fn render_failure_is_captured_once_and_entry_excluded() {
        let mut registry = SlotRegistry::new(0);
        registry
            .register(text_plugin("healthy", 0, "header", "fine"))
            .unwrap();
        registry
            .register(
                Plugin::new("broken")
                    .with_order(10)
                    .contribute("header", |_ctx: &u32| Err("forced failure".to_string())),
            )
            .unwrap();

        assert_eq!(resolved_ids(&mut registry, "header"), ["healthy"]);
        assert_eq!(registry.errors().len(), 1);
        let error = &registry.errors()[0];
        assert_eq!(error.plugin_id, "broken");
        assert_eq!(error.slot.as_deref(), Some("header"));
        assert_eq!(error.phase, ErrorPhase::Render);
        assert_eq!(error.message, "forced failure");
        assert_eq!(registry.plugin_errors()[0].source, PluginErrorSource::Core);

        // The failure is cached: resolving again must not re-run or re-log.
        let _ = registry.resolve("header");
        assert_eq!(registry.errors().len(), 1);

        // Invalidation retries the plugin and captures a fresh failure.
        registry.invalidate_slot("header");
        let _ = registry.resolve("header");
        assert_eq!(registry.errors().len(), 2);
    }

    #[test]
    fn setup_failure_records_error_and_skips_registration() {
        let mut registry: SlotRegistry<String, u32> = SlotRegistry::new(0);
        let rejected = registry.register(
            Plugin::new("bad-setup")
                .on_setup(|_ctx| Err("setup exploded".to_string()))
                .contribute("header", |_ctx| Ok("never built".to_string())),
        );

        assert_eq!(
            rejected,
            Err(RegisterError::SetupFailed("bad-setup".to_string()))
        );
        assert_eq!(registry.plugin_count(), 0);
        assert_eq!(registry.errors().len(), 1);
        assert_eq!(registry.errors()[0].phase, ErrorPhase::Setup);
        assert_eq!(registry.errors()[0].slot, None);
        assert_eq!(
            registry.plugin_errors()[0].source,
            PluginErrorSource::Registry
        );
    }

    #[test]
    fn dispose_failure_is_recorded_but_plugin_still_removed() {
        let mut registry: SlotRegistry<String, u32> = SlotRegistry::new(0);
        registry
            .register(
                Plugin::new("bad-dispose")
                    .on_dispose(|| Err("dispose exploded".to_string()))
                    .contribute("header", |_ctx| Ok("content".to_string())),
            )
            .unwrap();

        assert!(registry.unregister("bad-dispose"));
        assert_eq!(registry.plugin_count(), 0);
        assert_eq!(registry.errors().len(), 1);
        assert_eq!(registry.errors()[0].phase, ErrorPhase::Dispose);
    }

    #[test]
    fn clear_errors_empties_log_and_sequence_keeps_growing() {
        let mut registry: SlotRegistry<String, u32> = SlotRegistry::new(0);
        registry
            .register(Plugin::new("fails").contribute("header", |_ctx| Err("boom".to_string())))
            .unwrap();
        let _ = registry.resolve("header");
        assert_eq!(registry.errors()[0].sequence, 0);

        registry.clear_errors();
        assert!(registry.errors().is_empty(), "{:?}", registry.errors());

        // A later failure must still sort after the cleared one.
        registry.invalidate_all();
        let _ = registry.resolve("header");
        assert_eq!(registry.errors().len(), 1);
        assert_eq!(registry.errors()[0].sequence, 1);
    }

    #[test]
    fn error_log_is_capped_at_the_configured_maximum() {
        let mut registry: SlotRegistry<String, u32> = SlotRegistry::new(0).with_max_errors(2);
        registry
            .register(Plugin::new("fails").contribute("header", |_ctx| Err("boom".to_string())))
            .unwrap();
        for _ in 0..3 {
            registry.invalidate_all();
            let _ = registry.resolve("header");
        }

        // Three failures logged, oldest dropped: sequences 1 and 2 remain.
        assert_eq!(registry.errors().len(), 2);
        assert_eq!(registry.errors()[0].sequence, 1);
        assert_eq!(registry.errors()[1].sequence, 2);
    }

    #[test]
    fn set_order_reorders_existing_plugins() {
        let mut registry = SlotRegistry::new(0);
        registry
            .register(text_plugin("first", 0, "header", "a"))
            .unwrap();
        registry
            .register(text_plugin("second", 10, "header", "b"))
            .unwrap();
        assert_eq!(resolved_ids(&mut registry, "header"), ["first", "second"]);

        assert!(registry.set_order("first", 20));
        assert_eq!(resolved_ids(&mut registry, "header"), ["second", "first"]);
        assert!(!registry.set_order("missing", 0));
    }

    #[test]
    fn single_winner_mode_serves_only_the_first_contribution() {
        let mut registry = SlotRegistry::new(0);
        registry
            .register(text_plugin("runner-up", 10, "header", "b"))
            .unwrap();
        registry
            .register(text_plugin("winner", 0, "header", "a"))
            .unwrap();

        let entries = registry.resolve_with_mode("header", SlotMode::SingleWinner);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].plugin_id, "winner");

        // Append mode still returns everything afterwards.
        assert_eq!(registry.resolve("header").len(), 2);
    }

    #[test]
    fn plugin_ids_lists_registered_plugins_in_resolve_order() {
        let mut registry = SlotRegistry::new(0);
        registry
            .register(text_plugin("z-late", 10, "header", "x"))
            .unwrap();
        registry
            .register(text_plugin("a-early", 0, "footer", "y"))
            .unwrap();

        assert_eq!(registry.plugin_ids(), ["a-early", "z-late"]);
    }
}
