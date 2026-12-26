use super::*;

#[test]
fn linux_xsel_clear_uses_clear_not_delete() {
    let clip = linux_clear_spec("xsel", ClipboardSelection::Clipboard);
    assert_eq!(
        clip,
        Some((
            ClipboardCommandSpec::new("xsel", ["--clipboard", "--clear"]),
            false,
        ))
    );

    let primary = linux_clear_spec("xsel", ClipboardSelection::Primary);
    assert_eq!(
        primary,
        Some((
            ClipboardCommandSpec::new("xsel", ["--primary", "--clear"]),
            false,
        ))
    );

    // Negative controls: wl-copy and xclip keep their clear conventions.
    assert_eq!(
        linux_clear_spec("wl-clipboard", ClipboardSelection::Clipboard),
        Some((ClipboardCommandSpec::new("wl-copy", ["--clear"]), false))
    );
    assert_eq!(
        linux_clear_spec("xclip", ClipboardSelection::Clipboard),
        Some((
            ClipboardCommandSpec::new("xclip", ["-i", "-selection", "clipboard"]),
            true,
        ))
    );
}

#[cfg(unix)]
#[test]
fn fallback_sequence_shares_caller_deadline_across_helpers() {
    let preferred = vec!["text/plain".to_owned()];
    let slow_fail = || ClipboardCommandSpec::new("/bin/sh", ["-c", "sleep 0.12; exit 1"]);
    let slow_read_ok = || ClipboardCommandSpec::new("/bin/sh", ["-c", "sleep 0.12; printf ok"]);
    let slow_write_ok = || ClipboardCommandSpec::new("/bin/sh", ["-c", "sleep 0.12; exit 0"]);

    // Two 120 ms helpers cannot both finish inside one 180 ms deadline.
    let read_timed_out = try_read_specs(
        [("first", slow_fail()), ("second", slow_read_ok())],
        &preferred,
        64,
        Duration::from_millis(180),
        None,
        |_, _| {},
    );
    assert_eq!(read_timed_out, ClipboardReadResult::TimedOut);

    let write_timed_out = try_write_specs(
        [("first", slow_fail()), ("second", slow_write_ok())],
        "payload",
        Duration::from_millis(180),
        None,
        |_, _| {},
    );
    assert_eq!(write_timed_out, HostClipboardWriteResult::TimedOut);

    let clear_timed_out = try_clear_specs(
        [
            ("first", slow_fail(), false),
            ("second", slow_write_ok(), false),
        ],
        Duration::from_millis(180),
        None,
        |_, _| {},
    );
    assert_eq!(clear_timed_out, HostClipboardClearResult::TimedOut);

    // Negative control: with enough shared budget, the fallback succeeds.
    let read_ok = try_read_specs(
        [("first", slow_fail()), ("second", slow_read_ok())],
        &preferred,
        64,
        Duration::from_millis(900),
        None,
        |_, _| {},
    );
    assert!(matches!(read_ok, ClipboardReadResult::Read(ref repr) if repr.bytes == b"ok"));
}
