//! Answer `termctrl` semantic snapshot requests.
//!
//! Run it under the tool to see the payload:
//!
//! ```text
//! termctrl start demo -- ./target/debug/examples/80_semantic_snapshot
//! termctrl show demo --format semantic
//! termctrl stop demo
//! ```
//!
//! Without `TERMCTRL_SEMANTIC_SOCKET` in the environment the provider is
//! `None` and the example just draws, which is the point: a program keeps
//! working when nothing is driving it.
//!
//! Requires the non-default `termctrl` feature.

use std::io;
use std::time::{Duration, Instant};

use cellblit::Style;
use cellblit::buffer::OptimizedBuffer;
use cellblit::color::Rgba;
use cellblit::renderer::Renderer;
use cellblit::termctrl::{
    Application, Role, SemanticNode, SemanticProvider, SemanticSnapshot,
};

/// The three buttons this example draws, in the order they are focused.
const BUTTONS: [(&str, &str); 3] = [("save", "Save"), ("revert", "Revert"), ("quit", "Quit")];

fn main() -> io::Result<()> {
    let headless = std::env::args().any(|arg| arg == "--headless");
    let dump = std::env::args().any(|arg| arg == "--headless-dump-json");

    // Whatever the application already knows about focus. This crate does not
    // track it: focus left the renderer in 0.4.0 because it is a widget
    // concern, so the snapshot has to be told.
    let mut focused = 0_usize;

    if dump {
        // The payload the provider would send, without needing a driver.
        println!("{}", build_snapshot(focused).to_json());
        return Ok(());
    }

    let mut provider = SemanticProvider::from_env(
        Application::new("cellblit-semantic-example")?
            .with_version(env!("CARGO_PKG_VERSION")),
    )?;

    let mut renderer = Renderer::new(80, 24)?;
    let deadline = Instant::now() + Duration::from_secs(if headless { 1 } else { 30 });

    while Instant::now() < deadline {
        {
            let buffer = renderer.buffer();
            draw(buffer, focused);
        }
        renderer.present()?;

        // Answer anything the driver asked for since the last frame. The
        // closure runs once per request, not once per frame.
        if let Some(provider) = provider.as_mut() {
            provider.poll(|| build_snapshot(focused))?;
        }

        focused = (focused + 1) % BUTTONS.len();
        std::thread::sleep(Duration::from_millis(if headless { 20 } else { 400 }));
    }
    Ok(())
}

fn build_snapshot(focused: usize) -> SemanticSnapshot {
    SemanticSnapshot::new(BUTTONS.iter().enumerate().map(|(index, (id, label))| {
        SemanticNode::new(*id, Role::Button, index as u64 + 1)
            .with_label(*label)
            .focused(index == focused)
    }))
}

fn draw(buffer: &mut OptimizedBuffer, focused: usize) {
    let bg = Rgba::from_rgb_hex(0x12141C);
    buffer.clear(bg);
    let text = Rgba::from_rgb_hex(0xD6DEEB);
    let highlight = Rgba::from_rgb_hex(0x74B9FF);

    buffer.draw_text(
        2,
        1,
        "Semantic snapshot example",
        Style::fg(text).with_bold(),
    );
    buffer.draw_text(
        2,
        2,
        "termctrl show <session> --format semantic",
        Style::fg(text),
    );

    for (index, (_, label)) in BUTTONS.iter().enumerate() {
        let y = 4 + u32::try_from(index).unwrap_or(0);
        let marker = if index == focused { ">" } else { " " };
        let colour = if index == focused { highlight } else { text };
        buffer.draw_text(2, y, &format!("{marker} [ {label} ]"), Style::fg(colour));
    }
}
