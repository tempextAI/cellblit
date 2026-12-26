//! Answer `termctrl` semantic snapshot requests.
//!
//! [`terminal-control`](https://github.com/anomalyco/terminal-control) drives a
//! terminal program through a pseudo-terminal and reads back the screen. Screen
//! scraping tells a driver what is painted but not what any of it *is*, so the
//! tool offers a side channel: it passes the program a Unix socket and asks, in
//! JSON, what interactive elements exist. This module answers.
//!
//! Without it, `termctrl show --format semantic` against a program built on this
//! crate returns an empty tree — which is a legitimate answer, and why this is
//! opt-in behind the non-default `termctrl` feature. See
//! the `termctrl` protocol notes for driving demos generally.
//!
//! # The crate does not know what is focusable
//!
//! Version 0.4.0 removed the focus API from `BoxRenderable` on the grounds that
//! focus is a widget concept and this is a renderer. That decision stands, and
//! it has a consequence here: the renderable tree records position, size, and
//! visibility, but nothing about what can be focused or clicked. So this module
//! does not walk the tree and guess. The program builds the node list, because
//! the program is what knows.
//!
//! The reference adapter for the TypeScript OpenTUI reads `focusable`,
//! `focused`, and mouse-listener registration straight off each renderable.
//! Those fields do not exist here. Supply the same information from wherever
//! your application keeps it — a [`FocusStack`](crate::input::FocusStack), the
//! ids you registered with a [`HitGrid`](crate::renderer::HitGrid), or plain
//! application state.
//!
//! # Shape of the payload
//!
//! Two things commonly surprise people reading the format for the first time:
//! the node list is **flat**, with no nesting or parent links, and it carries
//! **no bounds**. A driver identifies an element by id and asks the screen
//! about geometry separately.
//!
//! # Example
//!

mod json;
mod provider;
mod snapshot;

pub use provider::{Application, PROTOCOL_VERSION, SOCKET_ENV, SemanticProvider};
pub use snapshot::{Role, SemanticNode, SemanticSnapshot};
