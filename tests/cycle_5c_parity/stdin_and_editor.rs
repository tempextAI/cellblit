use std::time::Duration;

use cellblit::clock::{Clock, ManualClock};
use cellblit::input::{
    MouseEncoding, MouseEventType, StdinEvent, StdinParser, StdinParserOptions,
    StdinParserProtocolContext, StdinResponseProtocol,
};
use cellblit::text::{EditBuffer, EditorView, WrapMode};

use crate::{drain_events, key_names};

// ============================================================================

#[test]
fn stdin_parser_joins_split_paste_start_across_timeout_and_rejects_non_paste() {
    let cases: [(&[u8], &[u8], &str); 4] = [
        (b"\x1b[", b"200~\x1b[201~", ""),
        (b"\x1b[2", b"00~a\rb\x1b[201~", "a\rb"),
        (b"\x1b[20", b"0~hello\x1b[201~", "hello"),
        (b"\x1b[200", b"~\x1b[201~", ""),
    ];

    for (head, tail, want_paste) in cases {
        let clock = ManualClock::new();
        let t0 = clock.now();
        let mut parser =
            StdinParser::new(StdinParserOptions::default().with_clock(Box::new(clock)));
        parser.push(head);
        assert!(
            drain_events(&mut parser).is_empty(),
            "head {head:?} emitted early"
        );
        parser.flush_timeout_at(t0 + Duration::from_millis(25));
        assert!(
            drain_events(&mut parser).is_empty(),
            "head {head:?} must stay deferred past timeout"
        );
        parser.push(tail);
        let events = drain_events(&mut parser);
        assert_eq!(
            events.len(),
            1,
            "head {head:?} + tail {tail:?} expected 1 paste event, got {events:?}"
        );
        match &events[0] {
            StdinEvent::Paste { bytes, .. } => assert_eq!(bytes, want_paste.as_bytes()),
            other => panic!("expected Paste({want_paste:?}), got {other:?}"),
        }
    }

    // Negative controls: rest alone (no body bytes) or mismatching bytes flush the held prefix
    // as an Unknown response and type the new bytes as keys.
    let neg_cases: [(&[u8], &[u8], Vec<&str>); 3] = [
        (b"\x1b[20", b"0~", vec!["resp:unknown:\x1b[20", "0", "~"]),
        (
            b"\x1b[20",
            b"1~ab",
            vec!["resp:unknown:\x1b[20", "1", "~", "a", "b"],
        ),
        (
            b"\x1b[",
            b"24~ex",
            vec!["resp:unknown:\x1b[", "2", "4", "~", "e", "x"],
        ),
    ];
    for (head, tail, expected) in neg_cases {
        let clock = ManualClock::new();
        let t0 = clock.now();
        let mut parser =
            StdinParser::new(StdinParserOptions::default().with_clock(Box::new(clock)));
        parser.push(head);
        parser.flush_timeout_at(t0 + Duration::from_millis(25));
        assert_eq!(drain_events(&mut parser), Vec::new());
        parser.push(tail);
        let got = key_names(&drain_events(&mut parser));
        assert_eq!(got, expected, "negative control {head:?} + {tail:?}");
    }
}

#[test]
fn stdin_parser_keeps_typed_text_after_kitty_escape_and_recovers_real_sequences() {
    let mut ctx = StdinParserProtocolContext::default();
    ctx.kitty_keyboard_enabled = true;
    ctx.kitty_keyboard_confirmed = true;
    ctx.expect_escape_prefix = false;

    // Typed text after a lone ESC read stays typed (never eaten as SS3/DCS/OSC/APC/CSI).
    let typed_cases: [(&[u8], Vec<&str>); 8] = [
        (b"OA", vec!["escape", "o", "a"]),
        (
            b"Please\r",
            vec!["escape", "p", "l", "e", "a", "s", "e", "return"],
        ),
        (b"]1z", vec!["escape", "]", "1", "z"]),
        (
            b"_GitHub\r",
            vec!["escape", "_", "g", "i", "t", "h", "u", "b", "return"],
        ),
        (b"[a", vec!["escape", "[", "a"]),
        (b"[Wa", vec!["escape", "[", "w", "a"]),
        (b"[Maaa", vec!["escape", "[", "m", "a", "a", "a"]),
        (b"[[A", vec!["escape", "[", "[", "a"]),
    ];

    for (next_read, expected) in typed_cases {
        let mut parser = StdinParser::new(StdinParserOptions::default().with_protocol_context(ctx));
        parser.push(b"\x1b");
        let mut all = drain_events(&mut parser);
        parser.push(next_read);
        all.extend(drain_events(&mut parser));
        assert_eq!(
            key_names(&all),
            expected,
            "typed text after kitty Escape: {next_read:?}"
        );
    }

    // Real terminal sequences after a lone ESC read are recovered whole (and CSI is never a second key).
    {
        let mut parser = StdinParser::new(StdinParserOptions::default().with_protocol_context(ctx));
        parser.push(b"\x1b");
        let mut all = drain_events(&mut parser);
        parser.push(b"[<0;1;1M");
        all.extend(drain_events(&mut parser));
        assert_eq!(all.len(), 2);
        assert!(matches!(
            &all[1],
            StdinEvent::Mouse {
                encoding: MouseEncoding::Sgr,
                event,
                ..
            } if event.event_type == MouseEventType::Down && event.x == 0 && event.y == 0
        ));
    }

    for (next_read, expected_proto, expected_seq) in [
        (&b"[27u"[..], StdinResponseProtocol::Csi, &b"\x1b[27u"[..]),
        (&b"[A"[..], StdinResponseProtocol::Csi, &b"\x1b[A"[..]),
        (
            &b"[?62;22c"[..],
            StdinResponseProtocol::Csi,
            &b"\x1b[?62;22c"[..],
        ),
        (
            &b"[>1;4000;49c"[..],
            StdinResponseProtocol::Csi,
            &b"\x1b[>1;4000;49c"[..],
        ),
        (&b"[I"[..], StdinResponseProtocol::Csi, &b"\x1b[I"[..]),
        (
            &b"_Gi=31;OK\x1b\\"[..],
            StdinResponseProtocol::Apc,
            &b"\x1b_Gi=31;OK\x1b\\"[..],
        ),
    ] {
        let mut parser = StdinParser::new(StdinParserOptions::default().with_protocol_context(ctx));
        parser.push(b"\x1b");
        let mut all = drain_events(&mut parser);
        parser.push(next_read);
        all.extend(drain_events(&mut parser));
        assert_eq!(all.len(), 2, "recovered sequence {next_read:?}: {all:?}");
        match &all[1] {
            StdinEvent::Response {
                protocol, sequence, ..
            } => {
                assert_eq!(*protocol, expected_proto);
                assert_eq!(sequence.as_slice(), expected_seq);
            }
            other => panic!("expected Response for {next_read:?}, got {other:?}"),
        }
    }

    // Split recovered paste after lone ESC.
    {
        let mut parser = StdinParser::new(StdinParserOptions::default().with_protocol_context(ctx));
        let mut all = Vec::new();
        for chunk in [&b"\x1b"[..], &b"[200"[..], &b"~"[..], &b"a\rb\x1b[201~"[..]] {
            parser.push(chunk);
            all.extend(drain_events(&mut parser));
        }
        assert_eq!(key_names(&all), vec!["escape", "paste:a\rb"]);
    }

    // Interrupted recovered CSI: `"\x1b"`, `"[1\x1b[A"` -> escape, '[', opaque("1"), up.
    {
        let mut parser = StdinParser::new(StdinParserOptions::default().with_protocol_context(ctx));
        parser.push(b"\x1b");
        let mut all = drain_events(&mut parser);
        parser.push(b"[1\x1b[A");
        all.extend(drain_events(&mut parser));
        assert_eq!(key_names(&all), vec!["escape", "[", "resp:unknown:1", "up"]);
    }

    // Confirmed-Kitty recovered SGR mouse stays pending across a read boundary
    // past the input timeout (upstream input-parser_test.zig:309).
    {
        let clock = ManualClock::new();
        let t0 = clock.now();
        let mut parser = StdinParser::new(
            StdinParserOptions::default()
                .with_clock(Box::new(clock))
                .with_protocol_context(ctx),
        );
        parser.push(b"\x1b");
        let mut all = drain_events(&mut parser);
        parser.push(b"[<0;");
        all.extend(drain_events(&mut parser));
        parser.flush_timeout_at(t0 + Duration::from_millis(50));
        all.extend(drain_events(&mut parser));
        assert_eq!(
            all.len(),
            1,
            "incomplete recovered SGR mouse must not time out in confirmed Kitty mode: {all:?}"
        );
        parser.push(b"4;5M");
        all.extend(drain_events(&mut parser));
        assert_eq!(all.len(), 2, "recovered SGR mouse should complete: {all:?}");
        assert!(matches!(
            &all[1],
            StdinEvent::Mouse {
                encoding: MouseEncoding::Sgr,
                event,
                ..
            } if event.event_type == MouseEventType::Down && event.x == 3 && event.y == 4
        ));
    }
}

// ============================================================================
// Gap #14 — Upstream PR #2076 (65f77e97): EditorView::make_cursor_visible keeps
// cursor on the wrapped continuation row and preserves goal column rules
// ============================================================================

#[test]
fn editor_view_make_cursor_visible_stays_on_wrapped_continuation_row() {
    let wheel = "ab @abcdefghijklmno\nq\nr\ns";

    // Char wrap at width 6, height 1: rows are 0..4 (`"ab @ab"`, `"cdefgh"`, `"ijklmn"`, `"o"`, `"q"`, ...).
    {
        let mut view = EditorView::new(EditBuffer::with_text(wheel));
        view.set_wrap_mode(WrapMode::Char);
        view.set_scroll_margin(0.0);
        // "ab @abcdefghijklmno\nq\nr\ns": row 1 col 1 is char offset 21 ("ab @abcdefghijklmno\nq").
        view.edit_buffer_mut().set_cursor_by_offset(21);
        let rows_and_expected: [(u32, (usize, usize)); 9] = [
            (4, (1, 1)),
            (3, (0, 19)),
            (2, (0, 13)),
            (1, (0, 7)),
            (0, (0, 1)),
            (1, (0, 7)),
            (2, (0, 13)),
            (3, (0, 19)),
            (4, (1, 1)),
        ];
        for (scroll_y, want_pos) in rows_and_expected {
            view.set_scroll(0, scroll_y);
            view.make_cursor_visible(6, 1);
            let cur = view.edit_buffer().cursor();
            assert_eq!(
                (cur.row, cur.col),
                want_pos,
                "char wrap scroll_y={scroll_y}"
            );
            assert_eq!(
                view.visual_cursor(6, 1).visual_row,
                scroll_y,
                "cursor must sit on viewport row {scroll_y}"
            );
            // Next frame settle must NOT snap the viewport back up to row 0.
            view.scroll_to_cursor(6, 1);
            assert_eq!(view.scroll().1, scroll_y);
        }
    }

    // Word wrap at width 6, height 1.
    {
        let mut view = EditorView::new(EditBuffer::with_text(wheel));
        view.set_wrap_mode(WrapMode::Word);
        view.set_scroll_margin(0.0);
        // "ab @abcdefghijklmno\nq\nr\ns": row 1 col 1 is char offset 21 ("ab @abcdefghijklmno\nq").
        view.edit_buffer_mut().set_cursor_by_offset(21);
        let rows_and_expected: [(u32, (usize, usize)); 9] = [
            (4, (1, 1)),
            (3, (0, 16)),
            (2, (0, 10)),
            (1, (0, 4)),
            (0, (0, 1)),
            (1, (0, 4)),
            (2, (0, 10)),
            (3, (0, 16)),
            (4, (1, 1)),
        ];
        for (scroll_y, want_pos) in rows_and_expected {
            view.set_scroll(0, scroll_y);
            view.make_cursor_visible(6, 1);
            let cur = view.edit_buffer().cursor();
            assert_eq!(
                (cur.row, cur.col),
                want_pos,
                "word wrap scroll_y={scroll_y}"
            );
            view.scroll_to_cursor(6, 1);
            assert_eq!(view.scroll().1, scroll_y);
        }
    }

    // Goal-column contract: plain scrolls remember no goal column of their own,
    // while an Up/Down move's remembered goal column is reused by scrolls.
    {
        let mut view = EditorView::new(EditBuffer::with_text("abcdefghijk\nx\nabcdefghijk"));
        view.set_wrap_mode(WrapMode::None);
        view.set_scroll_margin(0.0);
        // "abcdefghijk\nx\nabcdefghijk": row 2 col 8 is char offset 11 + 1 + 1 + 1 + 8 = 22.
        view.edit_buffer_mut().set_cursor_by_offset(22);

        view.set_scroll(0, 1);
        view.make_cursor_visible(20, 1);
        assert_eq!(
            (
                view.edit_buffer().cursor().row,
                view.edit_buffer().cursor().col
            ),
            (1, 1)
        );
        view.set_scroll(0, 0);
        view.make_cursor_visible(20, 1);
        assert_eq!(
            (
                view.edit_buffer().cursor().row,
                view.edit_buffer().cursor().col
            ),
            (0, 1)
        );

        // Now set Up's remembered goal column = 8 and scroll across row 1 -> 0 -> 1 -> 2.
        // "abcdefghijk\nx\nabcdefghijk": row 2 col 8 is char offset 11 + 1 + 1 + 1 + 8 = 22.
        view.edit_buffer_mut().set_cursor_by_offset(22);
        view.move_up_visual(20, 1);
        assert_eq!(
            (
                view.edit_buffer().cursor().row,
                view.edit_buffer().cursor().col
            ),
            (1, 1)
        );
        for (scroll_y, want) in [(0, (0, 8)), (1, (1, 1)), (2, (2, 8))] {
            view.set_scroll(0, scroll_y);
            view.make_cursor_visible(20, 1);
            assert_eq!(
                (
                    view.edit_buffer().cursor().row,
                    view.edit_buffer().cursor().col
                ),
                want
            );
        }
    }

    // Soft-wrap-width clamp: when visual_col >= target row's width and the next
    // row is a soft-wrap continuation of the same logical line, make_cursor_visible
    // must keep the cursor on target_visual_row instead of landing on byte_end
    // (which resolves to target_visual_row + 1; upstream editor-view_test.zig:490).
    {
        let mut view = EditorView::new(EditBuffer::with_text("ab @abcdefghijklmno\nq"));
        view.set_wrap_mode(WrapMode::Word);
        view.set_scroll_margin(0.0);
        // Row 0 = "ab " (width 3), row 1 = "@abcde" (width 6). Cursor at offset 8 ('e', visual_col=5).
        view.edit_buffer_mut().set_cursor_by_offset(8);
        assert_eq!(view.visual_cursor(6, 1).visual_row, 1);
        view.set_scroll(0, 0);
        view.make_cursor_visible(6, 1);
        assert_eq!(view.edit_buffer().cursor().offset, 2);
        assert_eq!(view.visual_cursor(6, 1).visual_row, 0);
        view.scroll_to_cursor(6, 1);
        assert_eq!(view.scroll().1, 0);
    }

    // Negative control: empty buffer (placeholder active) does not move cursor.
    {
        let mut view = EditorView::new(EditBuffer::with_text(""));
        view.set_scroll_margin(0.0);
        view.set_scroll(0, 1);
        view.make_cursor_visible(10, 1);
        assert_eq!(view.edit_buffer().cursor().offset, 0);
    }
}
