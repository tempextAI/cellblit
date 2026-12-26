//! Focus stack and low-level key routing helpers.
//!
//! `FocusStack` is intentionally small: it tracks focus ownership and restores
//! the previous focus when transient overlays/popups are removed. It does not
//! define widgets or an application event loop.

use crate::input::KeyEvent;

/// Stack of focus targets with last-in, first-out restore semantics.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FocusStack<T> {
    stack: Vec<T>,
}

impl<T> FocusStack<T> {
    /// Create an empty focus stack.
    #[must_use]
    pub const fn new() -> Self {
        Self { stack: Vec::new() }
    }

    /// Push a new focused target onto the stack.
    pub fn push(&mut self, target: T) {
        self.stack.push(target);
    }

    /// Pop the current focus target and restore the previous target, if any.
    pub fn pop(&mut self) -> Option<T> {
        self.stack.pop()
    }

    /// Return the currently focused target.
    #[must_use]
    pub fn current(&self) -> Option<&T> {
        self.stack.last()
    }

    /// Return the previous focus target without modifying the stack.
    #[must_use]
    pub fn previous(&self) -> Option<&T> {
        self.stack.iter().rev().nth(1)
    }

    /// Clear all focus state.
    pub fn clear(&mut self) {
        self.stack.clear();
    }

    /// Number of focus targets in the stack.
    #[must_use]
    pub fn len(&self) -> usize {
        self.stack.len()
    }

    /// Whether the focus stack is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.stack.is_empty()
    }
}

impl<T: PartialEq> FocusStack<T> {
    /// Return true if the target is present anywhere in the stack.
    #[must_use]
    pub fn contains(&self, target: &T) -> bool {
        self.stack.contains(target)
    }

    /// Route a key event to the binding for the current focus target.
    ///
    /// Bindings for non-current targets are ignored even if the key matches.
    #[must_use]
    pub fn route_key<'a, A>(
        &self,
        key: KeyEvent,
        bindings: &'a [FocusKeyBinding<T, A>],
    ) -> Option<&'a A> {
        let current = self.current()?;
        bindings
            .iter()
            .find(|binding| &binding.target == current && binding.key == key)
            .map(|binding| &binding.action)
    }
}

/// Low-level key binding scoped to one focus target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FocusKeyBinding<T, A> {
    /// Focus target that owns this binding.
    pub target: T,
    /// Key event that triggers this binding.
    pub key: KeyEvent,
    /// Caller-defined action payload.
    pub action: A,
}

impl<T, A> FocusKeyBinding<T, A> {
    /// Create a focus-scoped key binding.
    #[must_use]
    pub const fn new(target: T, key: KeyEvent, action: A) -> Self {
        Self {
            target,
            key,
            action,
        }
    }
}
