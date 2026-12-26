use std::sync::{Arc, Mutex};

use cellblit::retained::{
    DEFAULT_CAPTURED_STDOUT_MAX_BYTES, RenderableOptions, ScrollbackRenderContext,
    ScrollbackSnapshot, TextRenderable, captured_stdout_commit_bytes,
};

use crate::{TestResult, commit_text, parse_dropped_marker, split_footer_capturing};

#[test]
fn captured_stdout_bounds_memory_and_reports_exact_dropped_lines_against_stalled_terminal()
-> TestResult {
    assert_eq!(DEFAULT_CAPTURED_STDOUT_MAX_BYTES, 64 * 1024 * 1024);

    let (mut renderer, _sink) = split_footer_capturing(80, 12, 3);
    assert_eq!(
        renderer.captured_stdout_max_bytes(),
        DEFAULT_CAPTURED_STDOUT_MAX_BYTES
    );

    // 80-col captured row = 3072 + 48 * row_width bytes.
    // A 12-char row ("row-00000000") is 3072 + 48 * 12 = 3648 bytes.
    // Cap at 36 KiB (~9 rows max).
    let cap = 36 * 1024;
    renderer.set_captured_stdout_max_bytes(cap);
    assert_eq!(renderer.captured_stdout_max_bytes(), cap);

    // Queue an explicit application scrollback snapshot first; writer snapshots
    // do not count toward the captured-stdout byte cap and must not be dropped.
    renderer.write_to_scrollback(|_: &ScrollbackRenderContext| {
        ScrollbackSnapshot::new(Box::new(TextRenderable::new(
            "app-note",
            "APP_COMMIT_KEEP",
            RenderableOptions {
                width: Some(15),
                height: Some(1),
                ..RenderableOptions::default()
            },
        )))
        .with_width(15)
        .with_height(1)
    })?;
    assert_eq!(
        renderer.captured_stdout_queued_bytes(),
        0,
        "writer snapshots must not count toward captured stdout bytes"
    );

    // Writer ignores backpressure against a stalled terminal (no render_frame).
    let total_lines: u64 = 200;
    for i in 0..total_lines {
        let _ = renderer.capture_stdout_to_scrollback_checked(&format!("row-{i:08}\n"))?;
        assert!(
            renderer.captured_stdout_queued_bytes() <= cap,
            "captured stdout bytes {} exceeded cap {cap} on row {i}",
            renderer.captured_stdout_queued_bytes()
        );
    }

    let commits = renderer.take_scrollback_commits();
    let texts: Vec<String> = commits.iter().map(commit_text).collect();

    assert!(
        texts.iter().any(|t| t == "APP_COMMIT_KEEP"),
        "writer snapshot must never be dropped by captured stdout overflow: {texts:?}"
    );

    let markers: Vec<u64> = texts
        .iter()
        .filter_map(|t| parse_dropped_marker(t))
        .collect();
    assert_eq!(
        markers.len(),
        1,
        "dropped captured rows must coalesce into a single [N lines dropped] row: {texts:?}"
    );
    let dropped_in_marker = markers[0];
    assert_eq!(
        dropped_in_marker,
        renderer.captured_stdout_dropped_lines(),
        "cumulative dropped-line counter must agree with the marker"
    );

    let surviving_rows: Vec<&String> = texts.iter().filter(|t| t.starts_with("row-")).collect();
    assert_eq!(
        surviving_rows.len() as u64 + dropped_in_marker,
        total_lines,
        "surviving rows ({}) + dropped ({}) must equal total written ({total_lines})",
        surviving_rows.len(),
        dropped_in_marker
    );
    assert_eq!(
        surviving_rows.last().map(|s| s.as_str()),
        Some("row-00000199"),
        "newest row must be retained at the tail"
    );

    // Single giant write cuts its own excess before painting and stays under cap.
    let mut big_write = String::new();
    for i in 0..150_u64 {
        big_write.push_str(&format!("big-{i:08}\n"));
    }
    let ok = renderer.capture_stdout_to_scrollback_checked(&big_write)?;
    assert!(
        !ok,
        "single write larger than bound must signal backpressure (false)"
    );
    assert!(
        renderer.captured_stdout_queued_bytes() <= cap,
        "giant single write must stay within cap {cap}, got {}",
        renderer.captured_stdout_queued_bytes()
    );
    let big_commits = renderer.take_scrollback_commits();
    let big_texts: Vec<String> = big_commits.iter().map(commit_text).collect();
    let big_markers: Vec<u64> = big_texts
        .iter()
        .filter_map(|t| parse_dropped_marker(t))
        .collect();
    assert_eq!(
        big_markers.len(),
        1,
        "expected one dropped marker: {big_texts:?}"
    );
    let big_surviving: Vec<&String> = big_texts.iter().filter(|t| t.starts_with("big-")).collect();
    assert_eq!(
        big_surviving.len() as u64 + big_markers[0],
        150,
        "giant single write must have exact dropped count"
    );
    assert_eq!(
        big_surviving.last().map(|s| s.as_str()),
        Some("big-00000149")
    );

    // Accounting formula check: 3072 + 48 * cells.
    assert!(captured_stdout_commit_bytes(&big_commits[big_commits.len() - 1]) >= 3072 + 48 * 12);
    Ok(())
}

#[test]
fn captured_stdout_backpressure_and_drain_event_lifecycle() -> TestResult {
    let (mut renderer, _sink) = split_footer_capturing(80, 12, 3);
    // 80-col line of 10 chars = 3072 + 480 = 3552 bytes.
    // Cap = 32 KiB (32768), half = 16 KiB (16384). 5 rows = 17760 >= 16384.
    let cap = 32 * 1024;
    renderer.set_captured_stdout_max_bytes(cap);

    let drains = Arc::new(Mutex::new(0_usize));
    let drains_cb = Arc::clone(&drains);
    let listener_id = renderer.on_stdout_drain(move || {
        *drains_cb
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) += 1;
    });

    // Negative control: under half-bound returns true and emits no drain.
    assert!(renderer.capture_stdout_to_scrollback_checked("line-00001\n")?);
    assert!(renderer.capture_stdout_to_scrollback_checked("line-00002\n")?);
    assert_eq!(
        *drains
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
        0
    );

    // Push past half-bound without crossing full cap -> returns false.
    let mut pressured = false;
    for i in 3..=10 {
        let accepted = renderer.capture_stdout_to_scrollback_checked(&format!("line-{i:05}\n"))?;
        if !accepted {
            pressured = true;
            break;
        }
    }
    assert!(pressured, "crossing half the bound must return false");
    assert_eq!(
        *drains
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
        0,
        "drain must not fire before a frame drains the queue below half"
    );

    // Frame drains the queue below half -> drain fires exactly once.
    renderer.render_frame()?;
    assert_eq!(
        *drains
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
        1,
        "drain callback must fire once after frame lowers queued bytes below half"
    );

    // Negative control: another render with empty queue does not re-fire drain.
    renderer.render_frame()?;
    assert_eq!(
        *drains
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
        1
    );

    // Unsubscribing prevents further notifications.
    assert!(renderer.off_stdout_drain(listener_id));
    for i in 0..8 {
        let _ = renderer.capture_stdout_to_scrollback_checked(&format!("more-{i:05}\n"))?;
    }
    renderer.render_frame()?;
    assert_eq!(
        *drains
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
        1
    );
    Ok(())
}

#[test]
fn captured_stdout_bytes_decodes_split_utf8_and_strips_sgr_and_osc_escapes() -> TestResult {
    let (mut renderer, _sink) = split_footer_capturing(80, 12, 3);

    // Split a 3-byte CJK character ('中' = E4 B8 AD) and a 4-byte emoji ('🎉' = F0 9F 8E 89)
    // across adjacent byte writes — must decode cleanly with zero U+FFFD.
    let utf8_bytes = "中🎉\n".as_bytes();
    assert!(renderer.capture_stdout_bytes_to_scrollback(&utf8_bytes[..2])?);
    assert!(renderer.capture_stdout_bytes_to_scrollback(&utf8_bytes[2..5])?);
    assert!(renderer.capture_stdout_bytes_to_scrollback(&utf8_bytes[5..])?);

    // SGR and OSC escape sequences (including one split across two writes) must be stripped
    // rather than rendered as literal escape parameters (upstream PR #1902).
    assert!(renderer.capture_stdout_bytes_to_scrollback(b"\x1b[31mred\x1b[0m ")?);
    assert!(
        renderer.capture_stdout_bytes_to_scrollback(
            b"\x1b]8;;https://example.com\x07link\x1b]8;;\x07 "
        )?
    );
    assert!(renderer.capture_stdout_bytes_to_scrollback(b"\x1b]0;win-ti")?);
    assert!(renderer.capture_stdout_bytes_to_scrollback(b"tle\x1b\\plain\n")?);

    // Negative control: genuinely invalid UTF-8 byte produces U+FFFD without breaking later text.
    assert!(renderer.capture_stdout_bytes_to_scrollback(b"bad:\xff:ok\n")?);

    let commits = renderer.take_scrollback_commits();
    let texts: Vec<String> = commits.iter().map(commit_text).collect();

    assert_eq!(
        texts[0], "中🎉",
        "split multi-byte UTF-8 must decode intact without U+FFFD: {texts:?}"
    );
    assert_eq!(
        texts[1], "red link plain",
        "SGR and OSC escape sequences must be stripped from captured stdout: {texts:?}"
    );
    assert_eq!(
        texts[2], "bad:\u{fffd}:ok",
        "invalid UTF-8 byte must map to U+FFFD while preserving surrounding text: {texts:?}"
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// GH #51: 8 MiB frame limit, deferred Kitty uploads, placement retry, frame:dropped
// ---------------------------------------------------------------------------
