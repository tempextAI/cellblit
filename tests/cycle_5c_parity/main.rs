//! Behavioral end-to-end tests for Cycle 5C upstream `anomalyco/opentui` parity
//! (PR #2046, PR #2076, PR #2081, PR #2023 / GH #75).

#[cfg(feature = "markdown")]
use cellblit::buffer::OptimizedBuffer;
use cellblit::input::{StdinEvent, StdinParser};

#[cfg(feature = "markdown")]
mod markdown_hook;
mod selection;
mod stdin_and_editor;

#[cfg(feature = "markdown")]
pub(crate) fn buffer_text(buffer: &OptimizedBuffer) -> String {
    let mut lines = Vec::new();
    for y in 0..buffer.height() {
        let mut line = String::new();
        for x in 0..buffer.width() {
            if let Some(cell) = buffer.get(x, y) {
                match cell.content {
                    cellblit::cell::CellContent::Char(ch) => line.push(ch),
                    cellblit::cell::CellContent::Empty => line.push(' '),
                    cellblit::cell::CellContent::Grapheme(_) => line.push('?'),
                    cellblit::cell::CellContent::Continuation => {}
                }
            }
        }
        lines.push(line.trim_end().to_string());
    }
    lines.join("\n")
}

pub(crate) fn drain_events(parser: &mut StdinParser) -> Vec<StdinEvent> {
    let mut out = Vec::new();
    parser.drain(|ev| out.push(ev));
    out
}

pub(crate) fn key_names(events: &[StdinEvent]) -> Vec<String> {
    events
        .iter()
        .map(|ev| match ev {
            StdinEvent::Key { parsed, .. } => parsed.name.clone(),
            StdinEvent::Paste { bytes, .. } => {
                format!("paste:{}", String::from_utf8_lossy(bytes))
            }
            StdinEvent::Mouse { event, .. } => {
                format!("mouse:{:?}:{},{}", event.event_type, event.x, event.y)
            }
            StdinEvent::Response {
                protocol, sequence, ..
            } => {
                format!(
                    "resp:{}:{}",
                    protocol.as_str(),
                    String::from_utf8_lossy(sequence)
                )
            }
            other => format!("other:{other:?}"),
        })
        .collect()
}

// ============================================================================
// Gap #5 — Upstream PR #2046 (31a0cab2): StdinParser split paste start across
// timeout & keep typed text after lone Escape when Kitty keyboard is confirmed
