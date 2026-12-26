//! Reactive state — signal change → dirty region → re-render.
//!
//! [`ReactiveState<T>`] wraps an application value and tracks when it changes.
//! A mutation marks the state dirty (optionally bounded to the screen region
//! the value paints) and runs any registered `on_change` callbacks. The render
//! loop drains the dirty region via [`ReactiveState::take_dirty`], repaints
//! that region, and lets the renderer's existing buffer diff compute the
//! cell-level changes from there.
//!
//! This is the reactivity primitive the Leptos/Dioxus adapters build on, and
//! the foundation for downstream live-state rendering.

use crate::renderer::DirtyRegion;

/// A change callback invoked with the new value after every mutation.
type ChangeCallback<T> = Box<dyn FnMut(&T)>;

/// A value whose changes drive re-rendering.
///
/// `ReactiveState` is the application-level half of the dirty-tracking
/// pipeline: it records *that* something changed and *where* on screen, while
/// the renderer's [`BufferDiff`](crate::renderer::BufferDiff) determines the
/// exact cells. Mutate through [`set`](Self::set) or [`update`](Self::update)
/// so changes are observed; reading is free via [`get`](Self::get).
pub struct ReactiveState<T> {
    value: T,
    /// Screen region this state repaints, if it owns a fixed area.
    bounds: Option<DirtyRegion>,
    /// True when the value changed since the last [`take_dirty`](Self::take_dirty).
    dirty: bool,
    /// Callbacks invoked with the new value on every change.
    on_change: Vec<ChangeCallback<T>>,
}

impl<T> ReactiveState<T> {
    /// Wrap `value` with no bound screen region.
    pub fn new(value: T) -> Self {
        Self {
            value,
            bounds: None,
            dirty: false,
            on_change: Vec::new(),
        }
    }

    /// Wrap `value` and declare the screen region it repaints, so
    /// [`take_dirty`](Self::take_dirty) can hand the render loop a region.
    pub fn with_bounds(value: T, bounds: DirtyRegion) -> Self {
        Self {
            value,
            bounds: Some(bounds),
            dirty: false,
            on_change: Vec::new(),
        }
    }

    /// Borrow the current value without marking it dirty.
    pub const fn get(&self) -> &T {
        &self.value
    }

    /// Register a callback run on every change, after the value is updated.
    pub fn on_change(&mut self, callback: impl FnMut(&T) + 'static) {
        self.on_change.push(Box::new(callback));
    }

    /// Replace the value, mark the state dirty, and notify observers.
    pub fn set(&mut self, value: T) {
        self.value = value;
        self.notify();
    }

    /// Mutate the value in place, mark the state dirty, and notify observers.
    pub fn update(&mut self, f: impl FnOnce(&mut T)) {
        f(&mut self.value);
        self.notify();
    }

    /// Whether the value changed since the last [`take_dirty`](Self::take_dirty).
    pub const fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Clear the dirty flag and return the region to repaint.
    ///
    /// Returns the bound region when the state is dirty and bounded, or `None`
    /// when it is clean or has no bound region (the caller should consult
    /// [`is_dirty`](Self::is_dirty) for a full-repaint signal in that case).
    pub fn take_dirty(&mut self) -> Option<DirtyRegion> {
        if self.dirty {
            self.dirty = false;
            self.bounds
        } else {
            None
        }
    }

    /// Mark dirty and run change callbacks against the new value.
    fn notify(&mut self) {
        self.dirty = true;
        // Split the borrow so callbacks can read `value` while we iterate the
        // callback list mutably.
        let value = &self.value;
        for callback in &mut self.on_change {
            callback(value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    #[test]
    fn set_marks_dirty_and_updates_value() {
        let mut state = ReactiveState::new(0_u32);
        assert!(!state.is_dirty());
        state.set(5);
        assert_eq!(*state.get(), 5);
        assert!(state.is_dirty());
    }

    #[test]
    fn update_mutates_in_place() {
        let seen_len = Rc::new(Cell::new(0usize));
        let mut state = ReactiveState::new(vec![1, 2, 3]);
        let captured = seen_len.clone();
        state.on_change(move |v| captured.set(v.len()));

        assert!(!state.is_dirty());
        assert_eq!(state.get(), &[1, 2, 3]);

        state.update(|v| v.push(4));
        assert_eq!(state.get(), &[1, 2, 3, 4]);
        assert_eq!(seen_len.get(), 4);
        assert!(state.is_dirty());

        state.update(|v| v.retain(|&n| n % 2 == 0));
        assert_eq!(state.get(), &[2, 4]);
        assert_eq!(seen_len.get(), 2);
        assert!(state.is_dirty());
    }

    #[test]
    fn on_change_fires_with_new_value() {
        // The callback is what wires a signal to a re-render side effect, so it
        // must observe the post-update value, not the stale one.
        let seen = Rc::new(Cell::new(0));
        let mut state = ReactiveState::new(0_u32);
        let captured = seen.clone();
        state.on_change(move |v| captured.set(*v));
        state.set(42);
        assert_eq!(seen.get(), 42);
    }

    #[test]
    fn take_dirty_returns_bounds_then_clears() -> Result<(), &'static str> {
        let region = DirtyRegion::new(2, 3, 10, 1);
        let mut state = ReactiveState::with_bounds("a", region);
        assert_eq!(*state.get(), "a");
        assert!(!state.is_dirty());
        assert!(state.take_dirty().is_none(), "clean state yields no region");

        state.set("b");
        assert_eq!(*state.get(), "b");
        assert!(state.is_dirty());
        let dirty = state.take_dirty().ok_or("dirty state yields its bounds")?;
        assert_eq!((dirty.x, dirty.y, dirty.width, dirty.height), (2, 3, 10, 1));
        assert!(!state.is_dirty(), "take_dirty clears the flag");
        assert!(state.take_dirty().is_none(), "second drain is empty");

        state.update(|v| *v = "c");
        assert_eq!(*state.get(), "c");
        let dirty_again = state
            .take_dirty()
            .ok_or("subsequent update yields bounds again")?;
        assert_eq!(
            (
                dirty_again.x,
                dirty_again.y,
                dirty_again.width,
                dirty_again.height
            ),
            (2, 3, 10, 1)
        );
        assert!(!state.is_dirty());
        Ok(())
    }

    #[test]
    fn unbounded_state_is_dirty_without_region() {
        let mut state = ReactiveState::new(0_u32);
        assert_eq!(*state.get(), 0);
        assert!(!state.is_dirty());

        state.set(1);
        assert_eq!(*state.get(), 1);
        assert!(state.is_dirty());
        assert!(
            state.take_dirty().is_none(),
            "no bounds → full-repaint signal via is_dirty"
        );
        assert!(
            !state.is_dirty(),
            "take_dirty clears the flag for unbounded state"
        );
        assert_eq!(*state.get(), 1);
    }
}
