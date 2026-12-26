//! Framework integration adapters for Rust UI frameworks.
//!
//! This module provides adapter traits and bridge types that allow Genesis
//! to be used as the rendering backend for major Rust UI frameworks:
//!
//! - **Leptos-style command adapter**, behind `framework-leptos`. It accepts
//!   Genesis render commands rather than Leptos types, so consumers can use
//!   their own Leptos source and version without creating duplicate runtimes.
//! - **Dioxus** (React-equivalent component model), behind `framework-dioxus`
//!
//! Each adapter is behind a feature flag and provides framework-specific
//! integration points while sharing a common rendering trait.
//!
//! Those two are the adapters that exist. `framework-yew` and
//! `framework-sycamore` were declared here until 2026-08-11 with no code
//! behind them: enabling either built cleanly and delivered nothing. They are
//! gone rather than left as an advertisement, and they come back when there is
//! an adapter to name.
//!
//! # Architecture
//!
//! ```text
//! Framework Component
//!     → FrameworkAdapter (trait)
//!         → RenderRequest (standardized draw commands)
//!             → Genesis Renderer (buffer → diff → ANSI → terminal)
//! ```

use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::grapheme_pool::GraphemePool;

/// Framework-neutral retained document host.
pub mod host;

/// Strict terminal utility-class resolver.
pub mod utility;

pub use crate::unicode::{WidthProfile, WidthProfileError};
pub use host::{
    HostEvent, HostEventKind, HostEventModifiers, HostMouseButton, HostPatch, HostScrollDirection,
    IncrementalCommit, IncrementalHost, IncrementalHostError, IncrementalHostLimits,
    IncrementalNodeSpec, NodeId, TerminalDocument, TerminalHost, TerminalHostCommit,
    TerminalHostError, TerminalHostLimits, TerminalNode,
};
pub use utility::{
    MAX_CLASS_BYTES, MAX_CLASS_TOKENS, TerminalClassError, TerminalClassStyle,
    resolve_terminal_classes,
};

/// Standardized render request that all framework adapters produce.
///
/// Frameworks emit a tree of render nodes. Each node maps to one or more
/// `RenderCommand`s that describe what to draw where.
#[derive(Clone, Debug)]
pub enum RenderCommand {
    /// Draw text at position with style
    Text {
        /// Column of the first character, in cells from the left edge of the buffer.
        x: u32,
        /// Row of the text, in cells from the top edge of the buffer.
        y: u32,
        /// Text to draw; a `\n` moves the rest to the next row, starting again at `x`.
        text: String,
        /// Foreground color of the drawn characters.
        fg: Rgba,
        /// Background color of the cells the text covers.
        bg: Rgba,
    },
    /// Draw a filled rectangle
    Rect {
        /// Left column of the rectangle, in cells.
        x: u32,
        /// Top row of the rectangle, in cells.
        y: u32,
        /// Width of the rectangle, in cells; `0` draws nothing.
        width: u32,
        /// Height of the rectangle, in cells; `0` draws nothing.
        height: u32,
        /// Background color written to every cell of the rectangle that lies
        /// inside the buffer and the current scissor rectangle.
        bg: Rgba,
    },
    /// Draw a box border
    Box {
        /// Left column of the box, in cells.
        x: u32,
        /// Top row of the box, in cells.
        y: u32,
        /// Width of the box in cells, both border columns included.
        width: u32,
        /// Height of the box in cells, both border rows included.
        height: u32,
        /// Color of the single-line border characters.
        fg: Rgba,
    },
    /// Push scissor clipping region
    PushScissor {
        /// Left column of the clipping rectangle, in cells.
        x: u32,
        /// Top row of the clipping rectangle, in cells.
        y: u32,
        /// Width of the clipping rectangle, in cells.
        width: u32,
        /// Height of the clipping rectangle, in cells.
        height: u32,
    },
    /// Pop scissor clipping region
    PopScissor,
}

/// Trait that framework adapters implement to produce render commands.
pub trait FrameworkAdapter {
    /// Produce the list of render commands for the current frame.
    fn render_commands(&self) -> Vec<RenderCommand>;

    /// Execute render commands into a buffer.
    fn render_to_buffer(&self, buffer: &mut OptimizedBuffer) {
        let commands = self.render_commands();
        render_legacy_commands(buffer, Rgba::BLACK, &commands);
    }
}

pub(super) fn render_legacy_commands(
    buffer: &mut OptimizedBuffer,
    background: Rgba,
    commands: &[RenderCommand],
) {
    buffer.clear(background);
    execute_legacy_commands(buffer, commands);
}

pub(super) fn render_legacy_commands_with_pool(
    buffer: &mut OptimizedBuffer,
    pool: &mut GraphemePool,
    background: Rgba,
    commands: &[RenderCommand],
) {
    buffer.clear_with_pool(pool, background);
    execute_legacy_commands(buffer, commands);
}

fn execute_legacy_commands(buffer: &mut OptimizedBuffer, commands: &[RenderCommand]) {
    for command in commands {
        match command {
            RenderCommand::Text { x, y, text, fg, bg } => {
                let style = crate::style::Style::fg(*fg).with_bg(*bg);
                buffer.draw_text(*x, *y, text, style);
            }
            RenderCommand::Rect {
                x,
                y,
                width,
                height,
                bg,
            } => {
                buffer.fill_rect(*x, *y, *width, *height, *bg);
            }
            RenderCommand::Box {
                x,
                y,
                width,
                height,
                fg,
            } => {
                let style = crate::buffer::BoxStyle::single(crate::style::Style::fg(*fg));
                buffer.draw_box(*x, *y, *width, *height, style);
            }
            RenderCommand::PushScissor {
                x,
                y,
                width,
                height,
            } => {
                buffer.push_scissor(crate::buffer::ClipRect::new(
                    *x as i32, *y as i32, *width, *height,
                ));
            }
            RenderCommand::PopScissor => {
                buffer.pop_scissor();
            }
        }
    }
}

#[cfg(all(test, any(feature = "framework-leptos", feature = "framework-dioxus")))]
mod adapter_test_support {
    use super::RenderCommand;
    use crate::buffer::OptimizedBuffer;
    use crate::cell::CellContent;
    use crate::color::Rgba;
    use crate::framework::host::{TerminalDocument, TerminalNode};
    use crate::retained::RenderableOptions;

    pub(super) fn legacy_commands() -> Vec<RenderCommand> {
        vec![RenderCommand::Text {
            x: 1,
            y: 1,
            text: "LEGACY".to_owned(),
            fg: Rgba::GREEN,
            bg: Rgba::BLUE,
        }]
    }

    pub(super) fn text_document(content: &str, background: Rgba) -> TerminalDocument {
        TerminalDocument {
            roots: vec![TerminalNode::Text {
                id: "message".to_owned(),
                content: content.to_owned(),
                options: RenderableOptions {
                    left: 2,
                    top: 1,
                    fg: Some(Rgba::WHITE),
                    ..Default::default()
                },
            }],
            background,
        }
    }

    pub(super) fn invalid_document(background: Rgba) -> TerminalDocument {
        let options = RenderableOptions::default();
        TerminalDocument {
            roots: vec![
                TerminalNode::Text {
                    id: "duplicate".to_owned(),
                    content: "first".to_owned(),
                    options: options.clone(),
                },
                TerminalNode::Text {
                    id: "duplicate".to_owned(),
                    content: "second".to_owned(),
                    options,
                },
            ],
            background,
        }
    }

    pub(super) fn assert_legacy_commands(commands: &[RenderCommand]) {
        assert!(matches!(
            commands,
            [RenderCommand::Text {
                x,
                y,
                text,
                fg,
                bg,
            }] if *x == 1
                && *y == 1
                && text == "LEGACY"
                && *fg == Rgba::GREEN
                && *bg == Rgba::BLUE
        ));
    }

    pub(super) fn assert_legacy_frame(buffer: &OptimizedBuffer, background: Rgba) {
        assert_eq!(
            buffer.get(0, 0).map(|cell| (cell.content, cell.bg)),
            Some((CellContent::Empty, background))
        );
        assert_eq!(
            buffer
                .get(1, 1)
                .map(|cell| (cell.content, cell.fg, cell.bg)),
            Some((CellContent::Char('L'), Rgba::GREEN, Rgba::BLUE))
        );
    }

    pub(super) fn assert_document_frame(
        buffer: &OptimizedBuffer,
        first_character: char,
        background: Rgba,
    ) {
        assert_eq!(
            buffer.get(0, 0).map(|cell| (cell.content, cell.bg)),
            Some((CellContent::Empty, background))
        );
        assert_eq!(
            buffer
                .get(2, 1)
                .map(|cell| (cell.content, cell.fg, cell.bg)),
            Some((CellContent::Char(first_character), Rgba::WHITE, background))
        );
    }
}

#[cfg(all(test, any(feature = "framework-leptos", feature = "framework-dioxus")))]
macro_rules! adapter_document_state_tests {
    ($adapter:ty) => {
        #[test]
        fn invalid_first_document_preserves_legacy_state() {
            use crate::framework::adapter_test_support as support;

            let mut adapter = <$adapter>::new();
            adapter.set_background(Rgba::RED);
            adapter.set_commands(support::legacy_commands());

            let rejected = adapter.set_document(support::invalid_document(Rgba::BLUE));
            assert!(rejected.is_err());
            assert_eq!(adapter.document_revision(), None);
            support::assert_legacy_commands(&adapter.render_commands());

            let mut buffer = OptimizedBuffer::new(12, 3);
            let mut pool = crate::GraphemePool::new();
            adapter.render_active_to_buffer_with_pool(&mut buffer, &mut pool);
            support::assert_legacy_frame(&buffer, Rgba::RED);
        }

        #[test]
        fn valid_replacement_and_invalid_rollback_preserve_state() {
            use crate::framework::adapter_test_support as support;

            let mut adapter = <$adapter>::new();
            adapter.set_background(Rgba::GREEN);
            adapter.set_commands(support::legacy_commands());
            let first = adapter.set_document(support::text_document("LONG", Rgba::RED));
            assert!(matches!(first, Ok(commit) if commit.revision() == 1));

            let mut pool = crate::GraphemePool::new();
            let mut before = OptimizedBuffer::new(12, 3);
            adapter.render_active_to_buffer_with_pool(&mut before, &mut pool);

            let rejected = adapter.set_document(support::invalid_document(Rgba::BLUE));
            assert!(rejected.is_err());
            assert_eq!(adapter.document_revision(), Some(1));
            support::assert_legacy_commands(&adapter.render_commands());

            let mut legacy = OptimizedBuffer::new(12, 3);
            <$adapter as FrameworkAdapter>::render_to_buffer(&adapter, &mut legacy);
            support::assert_legacy_frame(&legacy, Rgba::GREEN);

            let mut after = OptimizedBuffer::new(12, 3);
            after.fill_rect(0, 0, 12, 3, Rgba::GREEN);
            adapter.render_active_to_buffer_with_pool(&mut after, &mut pool);
            assert_eq!(before.cells(), after.cells());

            let second = adapter.set_document(support::text_document("SHORT", Rgba::BLUE));
            assert!(matches!(second, Ok(commit) if commit.revision() == 2));
            assert_eq!(adapter.document_revision(), Some(2));
            support::assert_legacy_commands(&adapter.render_commands());
        }

        #[test]
        fn clear_document_resumes_parked_commands() {
            use crate::framework::adapter_test_support as support;

            let mut adapter = <$adapter>::new();
            adapter.set_background(Rgba::RED);
            adapter.set_commands(support::legacy_commands());
            assert!(
                adapter
                    .set_document(support::text_document("DOCUMENT", Rgba::BLUE))
                    .is_ok()
            );

            adapter.clear_document();
            assert_eq!(adapter.document_revision(), None);
            support::assert_legacy_commands(&adapter.render_commands());

            let mut buffer = OptimizedBuffer::new(12, 3);
            let mut pool = crate::GraphemePool::new();
            adapter.render_active_to_buffer_with_pool(&mut buffer, &mut pool);
            support::assert_legacy_frame(&buffer, Rgba::RED);

            adapter.clear_document();
            assert_eq!(adapter.document_revision(), None);
            support::assert_legacy_commands(&adapter.render_commands());
        }

        #[test]
        fn set_commands_exits_document_mode() {
            use crate::framework::adapter_test_support as support;

            let mut adapter = <$adapter>::new();
            adapter.set_background(Rgba::RED);
            adapter.set_commands(support::legacy_commands());
            assert!(
                adapter
                    .set_document(support::text_document("DOCUMENT", Rgba::BLUE))
                    .is_ok()
            );

            adapter.set_commands(vec![RenderCommand::Rect {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
                bg: Rgba::GREEN,
            }]);
            assert_eq!(adapter.document_revision(), None);
            assert!(matches!(
                adapter.render_commands().as_slice(),
                [RenderCommand::Rect {
                    x,
                    y,
                    width,
                    height,
                    bg,
                }] if *x == 0 && *y == 0 && *width == 1 && *height == 1 && *bg == Rgba::GREEN
            ));

            let mut buffer = OptimizedBuffer::new(12, 3);
            let mut pool = crate::GraphemePool::new();
            adapter.render_active_to_buffer_with_pool(&mut buffer, &mut pool);
            assert_eq!(buffer.get(0, 0).map(|cell| cell.bg), Some(Rgba::GREEN));
            assert_eq!(buffer.get(2, 1).map(|cell| cell.bg), Some(Rgba::RED));
        }

        #[test]
        fn active_document_background_precedes_legacy_background() {
            use crate::framework::adapter_test_support as support;

            let mut adapter = <$adapter>::new();
            adapter.set_commands(support::legacy_commands());
            adapter.set_background(Rgba::RED);
            assert!(
                adapter
                    .set_document(support::text_document("DOCUMENT", Rgba::BLUE))
                    .is_ok()
            );
            adapter.set_background(Rgba::GREEN);

            let mut pool = crate::GraphemePool::new();
            let mut document_buffer = OptimizedBuffer::new(12, 3);
            adapter.render_active_to_buffer_with_pool(&mut document_buffer, &mut pool);
            support::assert_document_frame(&document_buffer, 'D', Rgba::BLUE);

            adapter.clear_document();
            let mut legacy_buffer = OptimizedBuffer::new(12, 3);
            adapter.render_active_to_buffer_with_pool(&mut legacy_buffer, &mut pool);
            support::assert_legacy_frame(&legacy_buffer, Rgba::GREEN);
        }

        #[test]
        fn document_revision_tracks_only_committed_document_mode() {
            use crate::framework::adapter_test_support as support;

            let mut adapter = <$adapter>::new();
            assert_eq!(adapter.document_revision(), None);

            let first = adapter.set_document(support::text_document("ONE", Rgba::RED));
            assert!(matches!(first, Ok(commit) if commit.revision() == 1));
            assert_eq!(adapter.document_revision(), Some(1));

            let second = adapter.set_document(support::text_document("TWO", Rgba::BLUE));
            assert!(matches!(second, Ok(commit) if commit.revision() == 2));
            assert_eq!(adapter.document_revision(), Some(2));

            assert!(adapter
                .set_document(support::invalid_document(Rgba::GREEN))
                .is_err());
            assert_eq!(adapter.document_revision(), Some(2));

            adapter.clear_document();
            assert_eq!(adapter.document_revision(), None);
        }

        #[test]
        fn pool_aware_render_clears_managed_cells_and_draws_exact_document() {
            use crate::framework::adapter_test_support as support;

            let mut adapter = <$adapter>::new();
            assert!(
                adapter
                    .set_document(support::text_document("EXACT", Rgba::BLUE))
                    .is_ok()
            );

            let mut buffer = OptimizedBuffer::new(12, 3);
            let mut pool = crate::GraphemePool::new();
            buffer.draw_text_with_pool(
                &mut pool,
                0,
                0,
                "👨‍👩‍👧‍👦",
                crate::Style::fg(Rgba::RED),
            );
            assert_eq!(pool.active_count(), 1);

            adapter.render_active_to_buffer_with_pool(&mut buffer, &mut pool);
            assert_eq!(pool.active_count(), 0);
            support::assert_document_frame(&buffer, 'E', Rgba::BLUE);
        }

        #[test]
        fn pool_aware_legacy_render_clears_managed_cells_and_draws_exact_commands() {
            use crate::framework::adapter_test_support as support;

            let mut adapter = <$adapter>::new();
            adapter.set_background(Rgba::RED);
            adapter.set_commands(support::legacy_commands());

            let mut buffer = OptimizedBuffer::new(12, 3);
            let mut pool = crate::GraphemePool::new();
            buffer.draw_text_with_pool(
                &mut pool,
                0,
                0,
                "👨‍👩‍👧‍👦",
                crate::Style::fg(Rgba::WHITE),
            );
            assert_eq!(pool.active_count(), 1);

            adapter.render_active_to_buffer_with_pool(&mut buffer, &mut pool);
            assert_eq!(pool.active_count(), 0);
            support::assert_legacy_frame(&buffer, Rgba::RED);
        }

        #[test]
        fn long_to_short_document_replacement_clears_stale_cells() {
            use crate::cell::CellContent;
            use crate::framework::adapter_test_support as support;

            let mut adapter = <$adapter>::new();
            assert!(
                adapter
                    .set_document(support::text_document("LONG", Rgba::RED))
                    .is_ok()
            );

            let mut buffer = OptimizedBuffer::new(12, 3);
            let mut pool = crate::GraphemePool::new();
            adapter.render_active_to_buffer_with_pool(&mut buffer, &mut pool);
            assert_eq!(
                buffer.get(5, 1).map(|cell| cell.content),
                Some(CellContent::Char('G'))
            );

            assert!(
                adapter
                    .set_document(support::text_document("S", Rgba::BLUE))
                    .is_ok()
            );
            adapter.render_active_to_buffer_with_pool(&mut buffer, &mut pool);
            support::assert_document_frame(&buffer, 'S', Rgba::BLUE);
            for x in 3..=5 {
                assert_eq!(
                    buffer.get(x, 1).map(|cell| (cell.content, cell.bg)),
                    Some((CellContent::Empty, Rgba::BLUE))
                );
            }
        }

        #[test]
        fn framework_adapter_methods_stay_exactly_legacy_in_document_mode() {
            use crate::framework::adapter_test_support as support;

            let mut adapter = <$adapter>::new();
            adapter.set_background(Rgba::RED);
            adapter.set_commands(support::legacy_commands());
            assert!(
                adapter
                    .set_document(support::text_document("DOCUMENT", Rgba::BLUE))
                    .is_ok()
            );

            let commands = <$adapter as FrameworkAdapter>::render_commands(&adapter);
            support::assert_legacy_commands(&commands);

            let mut legacy_buffer = OptimizedBuffer::new(12, 3);
            <$adapter as FrameworkAdapter>::render_to_buffer(&adapter, &mut legacy_buffer);
            support::assert_legacy_frame(&legacy_buffer, Rgba::RED);

            let mut document_buffer = OptimizedBuffer::new(12, 3);
            let mut pool = crate::GraphemePool::new();
            adapter.render_active_to_buffer_with_pool(&mut document_buffer, &mut pool);
            support::assert_document_frame(&document_buffer, 'D', Rgba::BLUE);
        }

        #[test]
        fn shared_legacy_executor_preserves_every_command_and_scissor_transition() {
            use crate::cell::CellContent;

            let background = Rgba::from_rgb_u8(3, 5, 7);
            let mut adapter = <$adapter>::new();
            adapter.set_background(background);
            adapter.set_commands(vec![
                RenderCommand::Text {
                    x: 0,
                    y: 0,
                    text: "T".to_owned(),
                    fg: Rgba::RED,
                    bg: Rgba::BLUE,
                },
                RenderCommand::Rect {
                    x: 1,
                    y: 0,
                    width: 2,
                    height: 1,
                    bg: Rgba::GREEN,
                },
                RenderCommand::Box {
                    x: 0,
                    y: 1,
                    width: 4,
                    height: 3,
                    fg: Rgba::WHITE,
                },
                RenderCommand::PushScissor {
                    x: 5,
                    y: 0,
                    width: 4,
                    height: 4,
                },
                RenderCommand::Rect {
                    x: 4,
                    y: 0,
                    width: 6,
                    height: 4,
                    bg: Rgba::RED,
                },
                RenderCommand::PushScissor {
                    x: 6,
                    y: 1,
                    width: 2,
                    height: 2,
                },
                RenderCommand::Text {
                    x: 5,
                    y: 1,
                    text: "ABC".to_owned(),
                    fg: Rgba::GREEN,
                    bg: Rgba::BLUE,
                },
                RenderCommand::PopScissor,
                RenderCommand::Text {
                    x: 5,
                    y: 3,
                    text: "OUT".to_owned(),
                    fg: Rgba::WHITE,
                    bg: Rgba::BLACK,
                },
                RenderCommand::PopScissor,
                RenderCommand::Text {
                    x: 9,
                    y: 0,
                    text: "P".to_owned(),
                    fg: Rgba::WHITE,
                    bg: Rgba::BLACK,
                },
            ]);

            let mut buffer = OptimizedBuffer::new(12, 5);
            buffer.draw_text(10, 4, "XX", crate::Style::fg(Rgba::RED));
            adapter.render_to_buffer(&mut buffer);

            let expected = [
                (0, 0, CellContent::Char('T'), Rgba::RED, Rgba::BLUE),
                // A blank filled cell carries a foreground that contrasts
                // with its background (upstream PR #1482):
                // black on light green, white on the dark red and on the
                // dark background below.
                (1, 0, CellContent::Empty, Rgba::BLACK, Rgba::GREEN),
                (2, 0, CellContent::Empty, Rgba::BLACK, Rgba::GREEN),
                (0, 1, CellContent::Char('┌'), Rgba::WHITE, background),
                (3, 1, CellContent::Char('┐'), Rgba::WHITE, background),
                (0, 3, CellContent::Char('└'), Rgba::WHITE, background),
                (3, 3, CellContent::Char('┘'), Rgba::WHITE, background),
                (4, 2, CellContent::Empty, Rgba::WHITE, background),
                (5, 2, CellContent::Empty, Rgba::WHITE, Rgba::RED),
                (8, 2, CellContent::Empty, Rgba::WHITE, Rgba::RED),
                (9, 2, CellContent::Empty, Rgba::WHITE, background),
                (5, 1, CellContent::Empty, Rgba::WHITE, Rgba::RED),
                (6, 1, CellContent::Char('B'), Rgba::GREEN, Rgba::BLUE),
                (7, 1, CellContent::Char('C'), Rgba::GREEN, Rgba::BLUE),
                (5, 3, CellContent::Char('O'), Rgba::WHITE, Rgba::BLACK),
                (7, 3, CellContent::Char('T'), Rgba::WHITE, Rgba::BLACK),
                (9, 0, CellContent::Char('P'), Rgba::WHITE, Rgba::BLACK),
                (11, 4, CellContent::Empty, Rgba::WHITE, background),
            ];
            for (x, y, content, fg, bg) in expected {
                assert_eq!(
                    buffer
                        .get(x, y)
                        .map(|cell| (cell.content, cell.fg, cell.bg)),
                    Some((content, fg, bg)),
                    "unexpected cell at ({x}, {y})"
                );
            }
        }

        #[test]
        fn invalid_replacement_preserves_committed_width_profile() -> Result<(), String> {
            use crate::cell::CellContent;
            use crate::framework::adapter_test_support as support;
            use crate::unicode::{WidthMethod, WidthProfile};

            let wide_profile = WidthProfile::new(WidthMethod::WcWidth)
                .try_with_override('①', 2)
                .map_err(|error| error.to_string())?;
            let narrow_profile = WidthProfile::new(WidthMethod::WcWidth)
                .try_with_override('①', 1)
                .map_err(|error| error.to_string())?;

            let mut adapter = <$adapter>::new();
            let first = crate::unicode::with_width_profile(&wide_profile, || {
                adapter.set_document(support::text_document("①X", Rgba::BLUE))
            });
            assert!(matches!(first, Ok(commit) if commit.revision() == 1));

            let rejected = crate::unicode::with_width_profile(&narrow_profile, || {
                adapter.set_document(support::invalid_document(Rgba::RED))
            });
            assert!(rejected.is_err());
            assert_eq!(adapter.document_revision(), Some(1));

            let mut buffer = OptimizedBuffer::new(12, 3);
            let mut pool = crate::GraphemePool::new();
            adapter.render_active_to_buffer_with_pool(&mut buffer, &mut pool);
            assert_eq!(
                buffer.get(3, 1).map(|cell| cell.content),
                Some(CellContent::Continuation)
            );
            assert_eq!(
                buffer.get(4, 1).map(|cell| cell.content),
                Some(CellContent::Char('X'))
            );
            buffer.clear_with_pool(&mut pool, Rgba::BLACK);
            Ok(())
        }
    };
}

/// Reactive state primitive shared by all adapters.
pub mod live;

pub use live::ReactiveState;

#[cfg(feature = "framework-leptos")]
pub mod leptos;

#[cfg(feature = "framework-dioxus")]
pub mod dioxus;
