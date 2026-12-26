use super::*;
use crate::ansi::parse_sgr_spans;
use crate::cell::CellContent;
use crate::style::TextAttributes;

fn console(height: u32, max_entries: usize) -> LogConsole {
    LogConsole::new(Rect::new(0, 0, 40, height), max_entries)
}

fn fill(console: &mut LogConsole, count: usize) {
    for i in 0..count {
        console.push(LogLevel::Info, format!("line {i}"));
    }
}

fn row_text(buffer: &OptimizedBuffer, y: u32, width: u32) -> String {
    (0..width)
        .map(|x| match buffer.get(x, y).map(|cell| cell.content) {
            Some(CellContent::Char(c)) => c,
            _ => ' ',
        })
        .collect::<String>()
        .trim_end()
        .to_owned()
}

#[test]
fn eviction_drops_the_oldest_entries_at_the_limit() -> Result<(), &'static str> {
    // The whole point of a bounded scrollback: a process that logs forever
    // must not grow forever, and it is the oldest lines that stop mattering.
    let mut c = console(5, 4);
    fill(&mut c, 10);
    assert_eq!(c.len(), 4);
    assert_eq!(c.get(0).ok_or("missing oldest entry")?.plain(), "line 6");
    assert_eq!(c.get(3).ok_or("missing newest entry")?.plain(), "line 9");
    Ok(())
}

#[test]
fn byte_cap_eviction_keeps_the_same_lines_in_view() {
    // The byte cap can evict several entries on one append and shrink the
    // content — count eviction never does. set_content_height then
    // re-clamps the offset, and a second relative scroll used to subtract
    // the eviction again, sliding the reader's page forward twice
    //. Ten 10-byte lines fill a 100-byte cap; a
    // 40-byte append evicts four and shrinks the content from 10 to 7.
    let mut c = console(3, 100).with_max_bytes(100);
    for i in 0..10 {
        c.push(LogLevel::Info, format!("{i:010}")); // exactly 10 bytes, no escapes
    }
    assert!(c.is_following());
    c.scroll_by(-1); // unpin, one line up from the bottom
    assert!(!c.is_following());
    let before: Vec<String> = c
        .visible_entries()
        .map(|(_, e)| e.plain().to_owned())
        .collect();

    c.push(LogLevel::Info, format!("{:040}", 0)); // 40 bytes -> evicts four
    assert_eq!(c.len(), 7, "a 40-byte line over a 100-byte cap evicts four");

    let after: Vec<String> = c
        .visible_entries()
        .map(|(_, e)| e.plain().to_owned())
        .collect();
    assert_eq!(
        before, after,
        "byte-cap eviction slid the reader's view (double offset correction)"
    );
    assert!(!c.is_following(), "an unpinned console stays unpinned");
}

#[test]
fn clear_restores_following() {
    // The reader scrolled back, then pressed clear. A cleared console is
    // empty at top == bottom, so it must follow again; leaving `follow`
    // false streams the live tail past invisibly.
    let mut c = console(3, 100);
    fill(&mut c, 10);
    c.scroll_by(-4);
    assert!(!c.is_following());

    c.clear();
    assert!(c.is_following(), "a cleared console must re-pin the follow");

    c.push(LogLevel::Info, "fresh");
    let rows: Vec<&str> = c.visible_entries().map(|(_, e)| e.plain()).collect();
    assert_eq!(rows, ["fresh"], "the tail follows after clear");
}

#[test]
fn drain_restores_following() {
    // drain() empties the console like clear(); it must re-pin too, or a
    // console drained while scrolled back never follows again
    //.
    let mut c = console(3, 100);
    fill(&mut c, 10);
    c.scroll_by(-4);
    assert!(!c.is_following());

    let drained = c.drain();
    assert_eq!(drained.len(), 10);
    assert!(c.is_following(), "a drained console must re-pin the follow");
}

#[test]
fn zero_capacity_is_raised_to_one() {
    // A console that stored nothing would silently swallow every entry,
    // which reads as a broken console rather than a configured one.
    let mut c = console(5, 0);
    c.push(LogLevel::Info, "kept");
    assert_eq!(c.max_entries(), 1);
    assert_eq!(c.len(), 1);
}

#[test]
fn a_new_console_bounds_bytes_as_well_as_entries() -> Result<(), &'static str> {
    // Almost every caller uses the plain constructor, so whatever it does
    // is the behaviour that ships. With no byte cap the entry count was the
    // only bound, and captured output — which is where the long lines come
    // from — could hold gigabytes inside a scrollback of a few hundred
    // lines. The default has to be a bound, not an invitation.
    let mut c = console(5, 1000);
    assert_eq!(c.max_bytes(), Some(DEFAULT_MAX_BYTES));
    for i in 0..12 {
        c.push(LogLevel::Info, format!("{i}").repeat(1024 * 1024));
    }
    assert!(
        c.total_bytes() <= DEFAULT_MAX_BYTES,
        "bytes: {}",
        c.total_bytes()
    );
    assert!(c.len() < 12, "the count bound was the only one applied");
    // The newest line is still there: eviction takes the oldest.
    assert!(
        c.get(c.len() - 1)
            .ok_or("missing newest entry")?
            .plain()
            .starts_with("11")
    );
    Ok(())
}

#[test]
fn the_byte_cap_can_be_removed_for_count_only_bounding() {
    // A caller feeding the console lines it controls may want the count to
    // be the whole contract, so the cap has to be removable rather than
    // merely adjustable — otherwise the only escape is an absurd number.
    let mut c = console(5, 1000).with_max_bytes(None);
    assert_eq!(c.max_bytes(), None);
    for _ in 0..3 {
        c.push(LogLevel::Info, "a".repeat(4 * 1024 * 1024));
    }
    assert_eq!(c.len(), 3);
    assert!(c.total_bytes() > DEFAULT_MAX_BYTES);
}

#[test]
fn byte_bound_evicts_before_memory_grows() -> Result<(), &'static str> {
    // The entry count alone does not bound memory: 1000 lines of 1 MB each
    // is a gigabyte. The byte cap is what makes the bound a memory bound.
    let mut c = console(5, 1000).with_max_bytes(20);
    for i in 0..10 {
        c.push(LogLevel::Info, format!("{i}23456789"));
    }
    assert!(c.total_bytes() <= 20, "bytes: {}", c.total_bytes());
    assert_eq!(c.len(), 2);
    assert_eq!(c.get(1).ok_or("missing newest entry")?.plain(), "923456789");
    Ok(())
}

#[test]
fn byte_bound_keeps_the_last_entry_even_when_oversized() {
    // Dropping a line purely for being long would hide exactly the entry a
    // reader most needs to see, such as a long panic message.
    let mut c = console(5, 100).with_max_bytes(8);
    c.push(LogLevel::Error, "a".repeat(200));
    assert_eq!(c.len(), 1);
    assert_eq!(c.total_bytes(), 200);
}

#[test]
fn pinned_console_follows_the_newest_entry() {
    // The default reading mode for a live log: the tail is what the user
    // came for, so the viewport has to stay on it without any input.
    let mut c = console(3, 100);
    fill(&mut c, 10);
    assert!(c.is_following());
    assert_eq!(c.scroll_offset(), 7);
    let rows: Vec<&str> = c.visible_entries().map(|(_, e)| e.plain()).collect();
    assert_eq!(rows, ["line 7", "line 8", "line 9"]);
}

#[test]
fn scrolling_back_unpins_and_new_entries_do_not_yank_the_viewport() {
    // Reading a line that just scrolled past is the one thing an auto-
    // scrolling log makes impossible. Once the reader scrolls up, arriving
    // entries must not drag the viewport out from under them.
    let mut c = console(3, 100);
    fill(&mut c, 10);
    c.scroll_by(-4);
    assert!(!c.is_following());
    assert_eq!(c.scroll_offset(), 3);
    fill(&mut c, 20);
    assert_eq!(c.scroll_offset(), 3, "appends moved an unpinned viewport");
    let rows: Vec<&str> = c.visible_entries().map(|(_, e)| e.plain()).collect();
    assert_eq!(rows, ["line 3", "line 4", "line 5"]);
}

#[test]
fn eviction_while_unpinned_keeps_the_same_lines_in_view() {
    // The offset counts entries, so evicting from the front renumbers every
    // line. Without a compensating shift the reader's page slides forward
    // one line per arriving entry — a yank by another name.
    let mut c = console(3, 10);
    fill(&mut c, 10);
    c.scroll_by(-2);
    let before: Vec<String> = c
        .visible_entries()
        .map(|(_, e)| e.plain().to_owned())
        .collect();
    assert_eq!(c.scroll_offset(), 5);
    fill(&mut c, 3); // full, so three appends evict three
    let after: Vec<String> = c
        .visible_entries()
        .map(|(_, e)| e.plain().to_owned())
        .collect();
    assert_eq!(c.scroll_offset(), 2, "offset did not absorb the eviction");
    assert_eq!(before, after);
}

#[test]
fn scrolling_back_to_the_bottom_repins() {
    // Returning to the tail is how a reader says "resume following"; making
    // them call a separate method for it would be a surprise.
    let mut c = console(3, 100);
    fill(&mut c, 10);
    c.scroll_by(-4);
    assert!(!c.is_following());
    c.scroll_by(4);
    assert!(c.is_following());
    c.push(LogLevel::Info, "newest");
    assert_eq!(c.scroll_offset(), c.max_offset());
}

#[test]
fn scroll_offset_clamps_to_the_content() {
    // Scrolling past either end would show blank rows where log lines are
    // expected and desynchronize the scrollbar from the content.
    let mut c = console(4, 100);
    fill(&mut c, 10);
    assert_eq!(c.max_offset(), 6);
    c.set_offset(9_999);
    assert_eq!(c.scroll_offset(), 6);
    c.scroll_by(i64::MIN);
    assert_eq!(c.scroll_offset(), 0);
    // Content that fits has nothing to scroll.
    let mut small = console(10, 100);
    fill(&mut small, 3);
    assert_eq!(small.max_offset(), 0);
    small.scroll_by(50);
    assert_eq!(small.scroll_offset(), 0);
}

#[test]
fn hidden_console_draws_nothing() {
    // Hiding has to mean hidden: leaving cells behind would paint the
    // console over whatever surface replaced it.
    let mut c = console(3, 100);
    fill(&mut c, 10);
    c.set_visible(false);
    assert_eq!(c.visible_entries().count(), 0);
    let mut buffer = OptimizedBuffer::new(40, 3);
    buffer.clear(Rgba::BLACK);
    c.render(&mut buffer, &LevelStyles::default());
    assert_eq!(row_text(&buffer, 0, 40), "");
}

#[test]
fn each_level_draws_in_its_own_style() -> Result<(), &'static str> {
    // Level styling is the reason a log is scannable at all: a reader picks
    // errors out by color before reading a word.
    let styles = LevelStyles::default();
    let mut c = console(4, 100);
    c.push(LogLevel::Debug, "d");
    c.push(LogLevel::Info, "i");
    c.push(LogLevel::Warn, "w");
    c.push(LogLevel::Error, "e");
    let mut buffer = OptimizedBuffer::new(40, 4);
    c.render(&mut buffer, &styles);
    fn fg_of(buffer: &OptimizedBuffer, y: u32) -> Result<Rgba, &'static str> {
        Ok(buffer.get(0, y).ok_or("missing rendered cell")?.fg)
    }
    assert_eq!(row_text(&buffer, 0, 40), "d");
    assert_eq!(
        fg_of(&buffer, 0)?,
        styles.debug.fg.ok_or("missing debug fg")?
    );
    assert_eq!(fg_of(&buffer, 1)?, styles.info.fg.ok_or("missing info fg")?);
    assert_eq!(fg_of(&buffer, 2)?, styles.warn.fg.ok_or("missing warn fg")?);
    assert_eq!(
        fg_of(&buffer, 3)?,
        styles.error.fg.ok_or("missing error fg")?
    );
    assert_ne!(fg_of(&buffer, 0)?, fg_of(&buffer, 3)?);
    // An override must reach the drawn cells, not just the struct.
    let mut custom = styles;
    custom.set(LogLevel::Warn, Style::fg(Rgba::GREEN));
    c.render(&mut buffer, &custom);
    assert_eq!(fg_of(&buffer, 2)?, Rgba::GREEN);
    Ok(())
}

#[test]
fn wide_lines_are_truncated_by_display_width() -> Result<(), &'static str> {
    // A CJK line measured by bytes would be cut to a third of the viewport,
    // and one measured by character count would overrun it and corrupt the
    // cells to the right of the console.
    let mut c = LogConsole::new(Rect::new(0, 0, 6, 2), 100);
    c.push(LogLevel::Info, "日本語テスト");
    let mut buffer = OptimizedBuffer::new(10, 2);
    buffer.clear(Rgba::BLACK);
    c.render(&mut buffer, &LevelStyles::default());
    // Six cells hold exactly three two-cell characters.
    assert_eq!(c.get(0).ok_or("missing entry")?.truncated(6), "日本語");
    // Nothing was written past the viewport's right edge.
    for x in 6..10 {
        assert_eq!(
            buffer.get(x, 0).ok_or("missing buffer cell")?.content,
            CellContent::Empty,
            "drew past the viewport's right edge at x={x}"
        );
    }
    Ok(())
}

#[test]
fn ansi_entries_lay_out_by_stripped_width() -> Result<(), &'static str> {
    // Upstream PR #1108: the raw bytes stay available for pass-through
    // output, while layout uses the stripped width. Measuring the escapes
    // would truncate a colored line to nothing.
    let mut c = LogConsole::new(Rect::new(0, 0, 10, 2), 100);
    c.push(LogLevel::Warn, "\x1b[33mlow disk\x1b[0m");
    let mut buffer = OptimizedBuffer::new(10, 2);
    buffer.clear(Rgba::BLACK);
    c.render(&mut buffer, &LevelStyles::default());
    assert_eq!(row_text(&buffer, 0, 10), "low disk");
    assert_eq!(
        c.get(0).ok_or("missing entry")?.raw(),
        "\x1b[33mlow disk\x1b[0m"
    );
    Ok(())
}

#[test]
fn ansi_spans_draw_in_their_own_colors_over_the_level_style() -> Result<(), &'static str> {
    // A captured line that a program colored itself has to keep that color:
    // painting it in the level color throws away the distinction the
    // producer drew (which word failed), which is the whole reason it
    // emitted escapes. The level style stays the fallback for the text no
    // escape covers, so an uncolored word still reads as an info line.
    let styles = LevelStyles::default();
    let mut c = LogConsole::new(Rect::new(0, 0, 20, 2), 100);
    c.push(LogLevel::Info, "ok \x1b[1;31mfail\x1b[0m end");
    let mut buffer = OptimizedBuffer::new(20, 2);
    buffer.clear(Rgba::BLACK);
    c.render(&mut buffer, &styles);

    assert_eq!(row_text(&buffer, 0, 20), "ok fail end");
    let info = styles.info.fg.ok_or("missing info fg")?;
    let red = Rgba::from_256_color(1);
    let cell_ok = buffer.get(0, 0).ok_or("missing cell at x=0")?;
    let cell_fail = buffer.get(3, 0).ok_or("missing cell at x=3")?;
    let cell_end = buffer.get(8, 0).ok_or("missing cell at x=8")?;
    // "ok " precedes any escape, so it falls back to the level color.
    assert_eq!(cell_ok.fg, info);
    // "fail" is the span's own color and attribute, not the level's.
    assert_eq!(cell_fail.fg, red);
    assert!(cell_fail.attributes.contains(TextAttributes::BOLD));
    assert!(
        !cell_ok.attributes.contains(TextAttributes::BOLD),
        "the span's bold leaked into the text before it"
    );
    // The reset returns the rest of the row to the level style.
    assert_eq!(cell_end.fg, info);
    Ok(())
}

#[test]
fn ansi_background_spans_reach_the_drawn_cells() -> Result<(), &'static str> {
    // Backgrounds are how captured output highlights a match or a diff; a
    // span color that only reached the foreground would drop half of it.
    let mut c = LogConsole::new(Rect::new(0, 0, 20, 1), 100);
    c.push(LogLevel::Info, "a\x1b[48;2;10;20;30mb");
    let mut buffer = OptimizedBuffer::new(20, 1);
    buffer.clear(Rgba::BLACK);
    c.render(&mut buffer, &LevelStyles::default());
    let cell_a = buffer.get(0, 0).ok_or("missing first cell")?;
    let cell_b = buffer.get(1, 0).ok_or("missing second cell")?;
    assert_eq!(row_text(&buffer, 0, 20), "ab");
    assert_eq!(cell_a.bg, Rgba::BLACK);
    assert_eq!(cell_b.bg, Rgba::from_rgb_u8(10, 20, 30));
    assert_ne!(cell_a.bg, cell_b.bg);
    Ok(())
}

#[test]
fn styled_entries_truncate_at_the_viewport_edge() -> Result<(), &'static str> {
    // Span drawing advances a column of its own, so a span cut by the
    // viewport must stop there and a later span must not be drawn at all —
    // otherwise a colored line writes over the surface beside the console.
    let mut c = LogConsole::new(Rect::new(0, 0, 4, 1), 100);
    c.push(LogLevel::Info, "ab\x1b[31mcdef\x1b[32mgh");
    let mut buffer = OptimizedBuffer::new(8, 1);
    buffer.clear(Rgba::BLACK);
    c.render(&mut buffer, &LevelStyles::default());
    assert_eq!(row_text(&buffer, 0, 8), "abcd");
    assert_eq!(
        buffer.get(3, 0).ok_or("missing cell at x=3")?.fg,
        Rgba::from_256_color(1)
    );
    for x in 4..8 {
        assert_eq!(
            buffer.get(x, 0).ok_or("missing buffer cell")?.content,
            CellContent::Empty,
            "drew past the viewport's right edge at x={x}"
        );
    }
    Ok(())
}

#[test]
fn span_offsets_line_up_with_the_stripped_entry_text() {
    // The parser's ranges index stripped text and the entry stores stripped
    // text; if the two ever disagreed on which bytes are invisible, every
    // span after the first escape would slice the wrong characters. This
    // pins the shared scanner they both use.
    let raw = "\x1b]0;title\x07head \x1b[31m日本\x1b[0m tail";
    let entry = LogEntry::new(LogLevel::Info, raw);
    assert_eq!(entry.plain(), "head 日本 tail");
    let pieces: Vec<&str> = parse_sgr_spans(raw)
        .into_iter()
        .map(|(range, _)| &entry.plain()[range])
        .collect();
    assert_eq!(pieces, ["head ", "日本", " tail"]);
    assert_eq!(pieces.concat(), entry.plain());
}

#[test]
fn drain_returns_entries_in_arrival_order() {
    // Upstream #293: a console that captured output has to hand it back in
    // the order it arrived when it is torn down, or the restored log is
    // scrambled.
    let mut c = console(3, 100);
    fill(&mut c, 5);
    let drained = c.drain();
    let texts: Vec<&str> = drained.iter().map(LogEntry::plain).collect();
    assert_eq!(texts, ["line 0", "line 1", "line 2", "line 3", "line 4"]);
    assert!(c.is_empty());
    assert_eq!(c.total_bytes(), 0);
    assert_eq!(c.scroll_offset(), 0);
}

#[test]
fn resize_keeps_a_pinned_console_on_the_newest_entry() {
    // A terminal resize must not push the tail of a live log off screen.
    let mut c = console(3, 100);
    fill(&mut c, 20);
    c.set_viewport(Rect::new(0, 0, 40, 8));
    assert_eq!(c.scroll_offset(), c.max_offset());
    assert_eq!(c.visible_entries().count(), 8);
}
