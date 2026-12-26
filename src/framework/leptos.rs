//! Leptos-version-neutral framework adapter for Genesis.
//!
//! Provides a `FrameworkAdapter` implementation for legacy `RenderCommand`
//! lists and an explicit retained-document path through `TerminalHost`.
//!
//! The adapter accepts explicit `RenderCommand` lists. It deliberately exposes
//! no Leptos types and pulls no Leptos crate into the dependency graph; a host
//! can use its own crates.io, patched, or vendored Leptos runtime and translate
//! component state into commands at the boundary.

use crate::framework::host::{
    TerminalDocument, TerminalHost, TerminalHostCommit, TerminalHostError,
};
use crate::framework::{
    FrameworkAdapter, RenderCommand, render_legacy_commands, render_legacy_commands_with_pool,
};
use crate::{Event, GraphemePool, OptimizedBuffer, Rgba};

/// Leptos-version-neutral binding boundary for commands and documents.
pub struct LeptosAdapter {
    commands: Vec<RenderCommand>,
    // Clippy: factoring this into a type alias would obscure intent; the
    // `Box<dyn Fn(&Event)>` is deliberately a callback list for event handling.
    #[allow(clippy::type_complexity)]
    event_handlers: Vec<Box<dyn Fn(&Event)>>,
    background: Rgba,
    document_host: Option<TerminalHost>,
}

impl LeptosAdapter {
    /// Create a new adapter with the given background color.
    #[must_use]
    pub fn new() -> Self {
        Self {
            commands: Vec::new(),
            event_handlers: Vec::new(),
            background: Rgba::from_rgb_u8(0x0D, 0x11, 0x17),
            document_host: None,
        }
    }

    /// Set the render commands for this adapter.
    pub fn set_commands(&mut self, commands: Vec<RenderCommand>) {
        self.commands = commands;
        self.document_host = None;
    }

    /// Set the background color.
    pub fn set_background(&mut self, bg: Rgba) {
        self.background = bg;
    }

    /// Validate and atomically activate a complete retained document.
    pub fn set_document(
        &mut self,
        document: TerminalDocument,
    ) -> Result<TerminalHostCommit, TerminalHostError> {
        if let Some(host) = &mut self.document_host {
            return host.replace_document(document);
        }

        let mut host = TerminalHost::new();
        let commit = host.replace_document(document)?;
        self.document_host = Some(host);
        Ok(commit)
    }

    /// Leave document mode and resume the parked legacy commands.
    pub fn clear_document(&mut self) {
        self.document_host = None;
    }

    /// Return the active committed document revision, if any.
    #[must_use]
    pub fn document_revision(&self) -> Option<u64> {
        self.document_host.as_ref().map(TerminalHost::revision)
    }

    /// Render the active document, or the exact legacy fallback, into `buffer`.
    pub fn render_active_to_buffer_with_pool(
        &self,
        buffer: &mut OptimizedBuffer,
        pool: &mut GraphemePool,
    ) {
        if let Some(host) = &self.document_host {
            host.render_to_buffer(buffer, pool, 0.0);
        } else {
            render_legacy_commands_with_pool(buffer, pool, self.background, &self.commands);
        }
    }

    /// Register a callback to handle Genesis events.
    ///
    /// Multiple handlers can be registered. Each is called with every event
    /// and can mutate internal state (via captured closures).
    pub fn on_event<F>(&mut self, handler: F)
    where
        F: Fn(&Event) + 'static,
    {
        self.event_handlers.push(Box::new(handler));
    }

    /// Dispatch a Genesis event to all registered handlers.
    pub fn handle_event(&mut self, event: &Event) {
        for handler in &self.event_handlers {
            handler(event);
        }
    }
}

impl Default for LeptosAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameworkAdapter for LeptosAdapter {
    fn render_commands(&self) -> Vec<RenderCommand> {
        self.commands.clone()
    }

    fn render_to_buffer(&self, buffer: &mut OptimizedBuffer) {
        render_legacy_commands(buffer, self.background, &self.commands);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Event, KeyCode, KeyEvent, KeyModifiers};

    adapter_document_state_tests!(LeptosAdapter);

    #[test]
    fn set_document_rejects_invalid_document_directly() {
        let mut adapter = LeptosAdapter::new();
        let document = TerminalDocument {
            roots: vec![crate::framework::host::TerminalNode::Text {
                id: String::new(),
                content: "text".to_owned(),
                options: crate::retained::RenderableOptions::default(),
            }],
            background: Rgba::BLACK,
        };
        assert!(matches!(
            adapter.set_document(document),
            Err(TerminalHostError::EmptyId)
        ));
    }

    #[test]
    fn test_adapter_creates_empty() {
        let adapter = LeptosAdapter::new();
        assert!(adapter.render_commands().is_empty());
    }

    #[test]
    fn test_adapter_renders_text() {
        let mut adapter = LeptosAdapter::new();
        adapter.set_commands(vec![RenderCommand::Text {
            x: 5,
            y: 2,
            text: "Hello".into(),
            fg: Rgba::GREEN,
            bg: Rgba::BLACK,
        }]);

        let mut buffer = OptimizedBuffer::new(40, 10);
        adapter.render_to_buffer(&mut buffer);

        assert_eq!(
            buffer
                .get(5, 2)
                .map(|cell| (cell.content.as_char(), cell.fg)),
            Some((Some('H'), Rgba::GREEN))
        );
    }

    #[test]
    fn test_adapter_renders_rect() {
        let mut adapter = LeptosAdapter::new();
        adapter.set_commands(vec![RenderCommand::Rect {
            x: 2,
            y: 3,
            width: 5,
            height: 2,
            bg: Rgba::RED,
        }]);

        let mut buffer = OptimizedBuffer::new(20, 10);
        adapter.render_to_buffer(&mut buffer);

        assert_eq!(buffer.get(3, 3).map(|cell| cell.bg), Some(Rgba::RED));
    }

    #[test]
    fn test_adapter_handles_events() {
        let mut adapter = LeptosAdapter::new();
        let seen = std::rc::Rc::new(std::cell::Cell::new(0));
        let counter = std::rc::Rc::clone(&seen);
        adapter.on_event(move |event| {
            if let Event::Key(key) = event
                && key.code == KeyCode::Char('a')
            {
                counter.set(counter.get() + 1);
            }
        });

        let key = KeyEvent::new(KeyCode::Char('a'), KeyModifiers::empty());
        adapter.handle_event(&Event::Key(key));
        let other = KeyEvent::new(KeyCode::Char('b'), KeyModifiers::empty());
        adapter.handle_event(&Event::Key(other));
        // The handler ran once, for the event it matches.
        assert_eq!(seen.get(), 1);
    }
}
