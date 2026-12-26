use super::super::AnsiWriter;
use crate::ansi;
use crate::cell::Cell;
use crate::color::Rgba;
use crate::link::LinkPolicy;
use crate::style::Style;

/// Count OSC 8 introducers (`ESC ] 8 ;`) in an emitted byte stream.
fn osc8_byte_count(buffer: &[u8]) -> usize {
    buffer
        .windows(4)
        .filter(|window| window.starts_with(b"\x1b]8;"))
        .count()
}

fn linked_cell(link_id: u32) -> Cell {
    Cell::new('X', Style::default().with_link(link_id))
}

#[test]
fn no_osc8_bytes_when_hyperlinks_unsupported() {
    // The conformance guarantee with the
    // hyperlinks capability off, nothing in the emitted byte stream may
    // open OR close an OSC 8 region. A close is as harmful as an open on a
    // terminal that prints unknown OSC sequences as text.
    let mut writer = AnsiWriter::new(Vec::new());
    writer.set_link_policy(LinkPolicy::disabled());

    writer.set_link(Some(1), Some("https://example.com"));
    writer.set_link(None, None);
    writer.begin_hyperlink("https://example.com");
    writer.end_hyperlink();
    writer.write_hyperlink("https://example.com", "Click");
    writer.mark_link_state_unknown();
    writer.write_cell_with_link(&linked_cell(1), Some("https://example.com"));
    writer.reset();

    assert_eq!(
        osc8_byte_count(writer.buffer()),
        0,
        "hyperlinks=false must emit zero OSC 8 bytes, got {:?}",
        String::from_utf8_lossy(writer.buffer())
    );
    assert!(
        String::from_utf8_lossy(writer.buffer()).contains("Click"),
        "the label still renders, only the link is dropped"
    );
}

#[test]
fn disallowed_scheme_is_stripped_before_emission() {
    let mut writer = AnsiWriter::new(Vec::new());
    writer.set_link(Some(1), Some("javascript:alert(1)"));

    assert_eq!(
        osc8_byte_count(writer.buffer()),
        0,
        "a barred scheme must never reach the terminal"
    );
    assert!(
        !String::from_utf8_lossy(writer.buffer()).contains("javascript"),
        "the URL must not appear in the byte stream at all"
    );
}

#[test]
fn disallowed_scheme_closes_an_open_link() {
    // Text after a rejected URL must not inherit the previous link.
    let mut writer = AnsiWriter::new(Vec::new());
    writer.set_link(Some(1), Some("https://example.com"));
    writer.clear_buffer();

    writer.set_link(Some(2), Some("data:text/html,<script>x</script>"));

    assert_eq!(
        String::from_utf8_lossy(writer.buffer()),
        ansi::HYPERLINK_END,
        "rejecting a URL closes the region rather than leaving it open"
    );
}

#[test]
fn custom_scheme_allowlist_is_honored() {
    let mut policy = LinkPolicy::new();
    policy.set_allowed_schemes(["ssh"]);
    let mut writer = AnsiWriter::new(Vec::new());
    writer.set_link_policy(policy);

    writer.set_link(Some(1), Some("ssh://host"));
    assert!(
        String::from_utf8_lossy(writer.buffer()).contains("\x1b]8;id=1;ssh://host\x1b\\"),
        "an explicitly allowed scheme is emitted"
    );

    writer.clear_buffer();
    writer.set_link(Some(2), Some("https://example.com"));
    assert_eq!(
        String::from_utf8_lossy(writer.buffer()),
        ansi::HYPERLINK_END,
        "a scheme removed from the allowlist is stripped"
    );
}

#[test]
fn reset_closes_an_open_link() {
    // SGR reset does not close OSC 8, so a frame ending inside a link
    // would leave every later character clickable.
    let mut writer = AnsiWriter::new(Vec::new());
    writer.set_link(Some(1), Some("https://example.com"));
    writer.clear_buffer();

    writer.reset();

    let output = String::from_utf8_lossy(writer.buffer()).to_string();
    assert!(output.starts_with(ansi::HYPERLINK_END), "link closed first");
    assert!(output.contains(ansi::RESET), "attributes still reset");
}

#[test]
fn reset_emits_no_link_close_when_no_link_is_open() {
    let mut writer = AnsiWriter::new(Vec::new());
    writer.set_fg(Rgba::RED);
    writer.clear_buffer();

    writer.reset();

    assert_eq!(
        String::from_utf8_lossy(writer.buffer()),
        ansi::RESET,
        "a link-free frame must not pay for OSC 8 bytes"
    );
}

#[test]
fn unknown_link_state_resyncs_before_the_first_unlinked_cell() {
    // A repaint after a torn frame: the terminal may still hold a link,
    // and a diff renderer emits only changed cells, so the close has to
    // come from the writer rather than from a cell that never repaints.
    let mut writer = AnsiWriter::new(Vec::new());
    writer.mark_link_state_unknown();

    writer.write_cell_with_link(&Cell::new('a', Style::default()), None);

    assert!(
        String::from_utf8_lossy(writer.buffer()).contains(ansi::HYPERLINK_END),
        "an unknown link state closes before painting unlinked text"
    );
}

#[test]
fn unknown_link_state_needs_no_close_before_a_linked_cell() {
    // An open sequence replaces whatever the terminal held, so spending a
    // close first would be wasted bytes.
    let mut writer = AnsiWriter::new(Vec::new());
    writer.mark_link_state_unknown();

    writer.write_cell_with_link(&linked_cell(7), Some("https://example.com"));

    let output = String::from_utf8_lossy(writer.buffer()).to_string();
    assert!(output.contains("\x1b]8;id=7;https://example.com\x1b\\"));
    assert!(!output.contains(ansi::HYPERLINK_END), "no redundant close");
}

#[test]
fn link_state_resync_survives_a_skipped_unchanged_cell() {
    // Frame 1 ends inside a link; frame 2 is a diff that repaints a single
    // unlinked cell somewhere else. Without the frame-end close and the
    // repaint resync, that cell would come out clickable.
    let mut frame1 = AnsiWriter::new(Vec::new());
    frame1.write_cell_with_link(&linked_cell(3), Some("https://example.com"));
    frame1.reset();
    assert!(
        String::from_utf8_lossy(frame1.buffer()).ends_with(&format!(
            "{}{}",
            ansi::HYPERLINK_END,
            ansi::RESET
        )),
        "frame 1 must close the link before resetting attributes"
    );

    let mut frame2 = AnsiWriter::new(Vec::new());
    frame2.mark_link_state_unknown();
    frame2.write_cell_with_link(&Cell::new('b', Style::default()), None);
    assert!(
        String::from_utf8_lossy(frame2.buffer()).contains(ansi::HYPERLINK_END),
        "frame 2 closes any link the terminal may still hold"
    );
}

#[test]
fn mark_link_state_unknown_is_inert_when_hyperlinks_are_off() {
    let mut writer = AnsiWriter::new(Vec::new());
    writer.set_link_policy(LinkPolicy::disabled());
    writer.mark_link_state_unknown();

    writer.write_cell_with_link(&Cell::new('c', Style::default()), None);

    assert_eq!(osc8_byte_count(writer.buffer()), 0);
}

// ============================================
// Color Mode Tests
// ============================================
