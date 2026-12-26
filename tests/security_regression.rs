//! Security Regression Tests
//!
//! This module ensures that security fixes cannot regress. All tests here
//! verify critical security properties that must never be violated.
//!
//! Security areas covered:
//! - Escape sequence injection prevention
//! - Paste buffer overflow protection
//! - OSC 8 URL escaping (hyperlink injection prevention)

use cellblit as opentui;
use opentui::ansi::escape_url_for_osc8;
use opentui::input::{Event, InputParser, ParseError};
use opentui::terminal::Terminal;

type TestResult = Result<(), Box<dyn std::error::Error>>;

// =============================================================================
// Escape Sequence Injection Tests
// =============================================================================

/// Test that `set_title()` filters C0 control characters.
#[test]
fn security_title_filters_c0_controls() -> TestResult {
    let mut output = Vec::new();
    {
        let mut term = Terminal::new(&mut output);
        // ESC (0x1B) - the critical injection vector
        term.set_title("Hello\x1bWorld")?;
    }
    let s = String::from_utf8_lossy(&output);

    // ESC should be filtered out, not present in title content
    // The only ESC should be the OSC sequence markers
    let title_start = s.find("\x1b]0;").ok_or("Should have OSC prefix")?;
    let title_end = s.find("\x1b\\").ok_or("Should have ST terminator")?;
    let title_content = &s[title_start + 4..title_end];

    assert!(
        !title_content.contains('\x1b'),
        "Title content should not contain ESC: {title_content:?}"
    );
    assert_eq!(title_content, "HelloWorld");
    Ok(())
}

/// Test that `set_title()` filters BEL (0x07) which could terminate OSC early.
#[test]
fn security_title_filters_bel() -> TestResult {
    let mut output = Vec::new();
    {
        let mut term = Terminal::new(&mut output);
        term.set_title("Hello\x07World")?;
    }
    let s = String::from_utf8_lossy(&output);

    let title_start = s.find("\x1b]0;").ok_or("missing OSC 0 prefix")?;
    let title_end = s.find("\x1b\\").ok_or("missing ST terminator")?;
    let title_content = &s[title_start + 4..title_end];

    assert!(
        !title_content.contains('\x07'),
        "Title content should not contain BEL"
    );
    assert_eq!(title_content, "HelloWorld");
    Ok(())
}

/// Test that `set_title()` filters C1 control characters (U+0080-U+009F).
/// These are critical because they can inject terminal commands:
/// - U+009B (CSI) - equivalent to ESC [
/// - U+009C (ST) - String Terminator
/// - U+009D (OSC) - equivalent to ESC ]
#[test]
fn security_title_filters_c1_controls() -> TestResult {
    let mut output = Vec::new();
    {
        let mut term = Terminal::new(&mut output);
        // CSI (U+009B) - could inject commands like "clear screen"
        term.set_title("Hello\u{009B}2JWorld")?;
    }
    let s = String::from_utf8_lossy(&output);

    let title_start = s.find("\x1b]0;").ok_or("missing OSC 0 prefix")?;
    let title_end = s.find("\x1b\\").ok_or("missing ST terminator")?;
    let title_content = &s[title_start + 4..title_end];

    assert!(
        !title_content.contains('\u{009B}'),
        "Title should not contain CSI (U+009B)"
    );
    assert_eq!(title_content, "Hello2JWorld");
    Ok(())
}

/// Test that `set_title()` filters OSC control (U+009D).
#[test]
fn security_title_filters_osc_c1() -> TestResult {
    let mut output = Vec::new();
    {
        let mut term = Terminal::new(&mut output);
        // OSC (U+009D) - could start new OSC sequence
        term.set_title("Hello\u{009D}0;EvilTitle\u{009C}World")?;
    }
    let s = String::from_utf8_lossy(&output);

    let title_start = s.find("\x1b]0;").ok_or("missing OSC 0 prefix")?;
    let title_end = s.find("\x1b\\").ok_or("missing ST terminator")?;
    let title_content = &s[title_start + 4..title_end];

    assert!(
        !title_content.contains('\u{009D}'),
        "Title should not contain OSC (U+009D)"
    );
    assert!(
        !title_content.contains('\u{009C}'),
        "Title should not contain ST (U+009C)"
    );
    assert_eq!(title_content, "Hello0;EvilTitleWorld");
    Ok(())
}

/// Test that `set_title()` preserves normal Unicode (non-control) characters.
#[test]
fn security_title_preserves_normal_unicode() -> TestResult {
    let mut output = Vec::new();
    {
        let mut term = Terminal::new(&mut output);
        term.set_title("日本語タイトル 🎉 Émojis")?;
    }
    let s = String::from_utf8_lossy(&output);

    assert!(s.contains("日本語タイトル"), "Japanese should be preserved");
    assert!(s.contains("🎉"), "Emoji should be preserved");
    assert!(s.contains("Émojis"), "Accented chars should be preserved");
    Ok(())
}

// =============================================================================
// OSC 8 Hyperlink Injection Tests
// =============================================================================

/// Test that `escape_url_for_osc8()` escapes ESC character.
#[test]
fn security_osc8_escapes_esc() {
    let malicious = "http://evil.com/\x1b]0;Pwned\x1b\\";
    let escaped = escape_url_for_osc8(malicious);

    assert!(!escaped.contains('\x1b'), "ESC should be percent-encoded");
    assert!(escaped.contains("%1B"), "ESC should become %1B");
    assert_eq!(escaped, "http://evil.com/%1B]0;Pwned%1B\\");
    assert_eq!(
        escape_url_for_osc8("http://safe.com/path"),
        "http://safe.com/path"
    );
}

/// Test that `escape_url_for_osc8()` escapes BEL character.
#[test]
fn security_osc8_escapes_bel() {
    let malicious = "http://evil.com/\x07";
    let escaped = escape_url_for_osc8(malicious);

    assert!(!escaped.contains('\x07'), "BEL should be percent-encoded");
    assert!(escaped.contains("%07"), "BEL should become %07");
    assert_eq!(escaped, "http://evil.com/%07");
    assert_eq!(
        escape_url_for_osc8("http://evil.com/ok"),
        "http://evil.com/ok"
    );
}

/// Test that `escape_url_for_osc8()` escapes C1 controls.
#[test]
fn security_osc8_escapes_c1_controls() {
    // CSI (U+009B) - could inject terminal commands
    let url_with_csi = "http://evil.com/\u{009B}2J";
    let escaped = escape_url_for_osc8(url_with_csi);
    assert!(
        !escaped.contains('\u{009B}'),
        "CSI should be percent-encoded"
    );

    // ST (U+009C) - could terminate OSC early
    let url_with_st = "http://evil.com/\u{009C}";
    let escaped = escape_url_for_osc8(url_with_st);
    assert!(
        !escaped.contains('\u{009C}'),
        "ST should be percent-encoded"
    );

    // OSC (U+009D) - could start new command
    let url_with_osc = "http://evil.com/\u{009D}";
    let escaped = escape_url_for_osc8(url_with_osc);
    assert!(
        !escaped.contains('\u{009D}'),
        "OSC should be percent-encoded"
    );
}

/// Test that `escape_url_for_osc8()` handles a realistic injection attempt.
#[test]
fn security_osc8_injection_attempt() {
    // Attacker tries to:
    // 1. End the current OSC 8 with ST (ESC \)
    // 2. Clear the screen with CSI 2 J
    // 3. Start a new fake title
    let malicious = "http://x\x1b\\\x1b[2J\x1b]0;Pwned";
    let escaped = escape_url_for_osc8(malicious);

    // Count ESC characters - should be zero (all escaped)
    let esc_count = escaped.chars().filter(|&c| c == '\x1b').count();
    assert_eq!(esc_count, 0, "All ESC should be percent-encoded");

    // The escaped URL should be safe to include in OSC 8
    assert_eq!(
        escaped.matches("%1B").count(),
        3,
        "All 3 ESC bytes become %1B"
    );
    assert_eq!(escaped, "http://x%1B\\%1B[2J%1B]0;Pwned");
}

/// Test that `escape_url_for_osc8()` preserves valid URL characters.
#[test]
fn security_osc8_preserves_valid_urls() {
    let valid_url = "https://example.com/path?query=value&other=123#anchor";
    let escaped = escape_url_for_osc8(valid_url);
    assert_eq!(escaped, valid_url, "Valid URL should not be modified");
}

/// Test that `escape_url_for_osc8()` preserves Unicode in URLs.
#[test]
fn security_osc8_preserves_unicode() {
    let unicode_url = "https://example.com/路径/файл?q=日本語";
    let escaped = escape_url_for_osc8(unicode_url);
    assert_eq!(escaped, unicode_url, "Unicode should be preserved");
}

// =============================================================================
// Paste Buffer Overflow Tests
// =============================================================================

/// Maximum paste buffer size (must match `MAX_PASTE_BUFFER_SIZE`).
const MAX_PASTE_SIZE: usize = cellblit::input::MAX_PASTE_BUFFER_SIZE;

/// Test that paste overflow returns an error instead of silently truncating.
#[test]
fn security_paste_overflow_returns_error() {
    let mut parser = InputParser::new();

    // Start bracketed paste
    let start_paste = b"\x1b[200~";
    let result = parser.parse(start_paste);
    assert!(result.is_err()); // Incomplete, waiting for more data

    // Send data that exceeds the limit
    let large_chunk = vec![b'x'; MAX_PASTE_SIZE + 100];
    let result = parser.parse(&large_chunk);

    assert!(
        matches!(result, Err(ParseError::PasteBufferOverflow)),
        "Should return PasteBufferOverflow error, got: {result:?}"
    );
}

/// Test that paste overflow resets parser state for next paste.
#[test]
fn security_paste_overflow_resets_state() {
    let mut parser = InputParser::new();

    // Trigger overflow
    let _ = parser.parse(b"\x1b[200~");
    let large_chunk = vec![b'x'; MAX_PASTE_SIZE + 100];
    let overflow_result = parser.parse(&large_chunk);
    assert!(matches!(
        overflow_result,
        Err(ParseError::PasteBufferOverflow)
    ));

    // After overflow, parser should be reset. Start a new paste.
    // First, we need to enter paste mode again
    let start_result = parser.parse(b"\x1b[200~");
    assert!(
        matches!(start_result, Err(ParseError::Incomplete)),
        "Should enter paste mode: {start_result:?}"
    );

    // Then send content with end sequence
    let content_result = parser.parse(b"hello\x1b[201~");
    assert!(
        content_result.is_ok(),
        "Parser should accept normal paste after overflow: {content_result:?}"
    );
}

/// Test that incremental paste accumulation respects the limit.
#[test]
fn security_paste_incremental_overflow() {
    let mut parser = InputParser::new();

    // Start paste
    let _ = parser.parse(b"\x1b[200~");

    // Send chunks that together exceed the limit
    let chunk_size = MAX_PASTE_SIZE / 4;
    let chunk = vec![b'a'; chunk_size];

    // First 4 chunks should be fine (total = MAX_PASTE_SIZE)
    for i in 0..4 {
        let result = parser.parse(&chunk);
        assert!(
            matches!(result, Err(ParseError::Incomplete)),
            "Chunk {i} should return Incomplete"
        );
    }

    // 5th chunk should trigger overflow
    let result = parser.parse(&chunk);
    assert!(
        matches!(result, Err(ParseError::PasteBufferOverflow)),
        "5th chunk should trigger overflow: {result:?}"
    );
}

/// Test that paste exactly at limit succeeds.
#[test]
fn security_paste_at_limit_succeeds() -> TestResult {
    let mut parser = InputParser::new();

    // Enter paste mode first
    let start = parser.parse(b"\x1b[200~");
    assert!(matches!(start, Err(ParseError::Incomplete)));

    // Create paste content exactly at limit with end sequence
    let content = vec![b'x'; MAX_PASTE_SIZE];
    let mut paste_data = content;
    paste_data.extend_from_slice(b"\x1b[201~");

    let (event, consumed) = parser.parse(&paste_data)?;
    assert_eq!(consumed, paste_data.len());
    match event {
        Event::Paste(paste) => {
            assert_eq!(paste.content.len(), MAX_PASTE_SIZE);
            assert!(paste.content.starts_with("xxxx"));
            assert!(paste.content.ends_with("xxxx"));
        }
        other => return Err(format!("expected Paste event, got {other:?}").into()),
    }
    Ok(())
}

// =============================================================================
// Combined Security Scenarios
// =============================================================================

/// Test that a multi-vector attack is properly defended.
#[test]
fn security_combined_attack_vectors() -> TestResult {
    // This tests a hypothetical attacker who:
    // 1. Tries C1 injection in title
    // 2. Tries ESC injection in hyperlink URL
    // 3. Tries to overflow paste buffer

    // 1. Title with C1 injection attempt
    let mut output = Vec::new();
    {
        let mut term = Terminal::new(&mut output);
        term.set_title("Safe\u{009B}[2J\u{009D}Evil")?;
    }
    let title_output = String::from_utf8_lossy(&output);
    assert!(
        !title_output.contains('\u{009B}'),
        "C1 injection in title blocked"
    );

    // 2. Hyperlink with ESC injection attempt
    let malicious_url = "http://x\x1b]0;Pwned\x1b\\click";
    let escaped = escape_url_for_osc8(malicious_url);
    assert!(!escaped.contains('\x1b'), "ESC injection in URL blocked");

    // 3. Paste overflow attempt
    let mut parser = InputParser::new();
    let _ = parser.parse(b"\x1b[200~");
    let overflow = vec![b'x'; MAX_PASTE_SIZE + 1];
    let result = parser.parse(&overflow);
    assert!(
        matches!(result, Err(ParseError::PasteBufferOverflow)),
        "Paste overflow blocked"
    );
    Ok(())
}

/// GH #70 (upstream PR #1996): OSC 8 link emission rejects empty targets,
/// targets over 512 bytes, and targets containing C0, DEL, or C1 controls,
/// while preserving valid non-ASCII UTF-8 targets and rendering chunk text.
#[test]
fn osc8_drops_control_and_overlong_targets_while_keeping_utf8_and_text()
-> Result<(), Box<dyn std::error::Error>> {
    use cellblit::ansi::AnsiWriter;
    use cellblit::color::Rgba;
    use cellblit::link::{LinkPolicy, LinkPool};
    use cellblit::text::styled_text::{StyledText, TextChunk, TextChunkLink};
    use cellblit::text::styled_text_links::{StyledLinkLimits, allocate_styled_text_links};

    let prefix = "https://example.com/";
    let exact_512 = format!("{prefix}{}", "x".repeat(512 - prefix.len()));
    let over_512 = format!("{exact_512}x");
    assert_eq!(exact_512.len(), 512);
    assert_eq!(over_512.len(), 513);

    let rejected: [(&str, &str); 6] = [
        ("esc_osc52", "https://example.com/a\x1b]52;c;cHduZWQ=\x07"),
        ("bel", "https://example.com/a\x07"),
        ("del", "https://example.com/a\x7f"),
        ("c1_st", "https://example.com/a\u{009c}"),
        ("c1_csi", "https://example.com/a\u{009b}0m"),
        ("over_512", &over_512),
    ];
    let accepted: [(&str, &str); 3] = [
        ("euro", "https://example.com/€"),
        ("city", "https://pl.wikipedia.org/wiki/Łódź"),
        ("exact_512", &exact_512),
    ];

    // 1. AnsiWriter + LinkPool emission path.
    for (label, url) in rejected {
        let mut out = Vec::new();
        let mut pool = LinkPool::new();
        let id = pool.alloc(url);
        let mut writer = AnsiWriter::new(&mut out);
        writer.set_link_policy(LinkPolicy::default());
        writer.set_link(Some(id), pool.get(id));
        writer.write_str("visible");
        writer.set_link(None, None);
        writer.flush()?;
        let rendered = String::from_utf8(out)?;
        assert!(
            !rendered.contains("\x1b]8;"),
            "rejected target {label} emitted OSC 8: {rendered:?}"
        );
        assert!(
            !rendered.contains("\x1b]52;"),
            "rejected target {label} injected OSC 52: {rendered:?}"
        );
        assert!(
            rendered.contains("visible"),
            "rejected target {label} must keep visible text: {rendered:?}"
        );
    }

    // Negative controls: valid UTF-8 and 512-byte targets keep OSC 8 links.
    for (label, url) in accepted {
        let mut out = Vec::new();
        let mut pool = LinkPool::new();
        let id = pool.alloc(url);
        let mut writer = AnsiWriter::new(&mut out);
        writer.set_link_policy(LinkPolicy::default());
        writer.set_link(Some(id), pool.get(id));
        writer.write_str("visible");
        writer.set_link(None, None);
        writer.flush()?;
        let rendered = String::from_utf8(out)?;
        let expected_open = format!("\x1b]8;id={id};{url}\x1b\\");
        assert!(
            rendered.contains(&expected_open),
            "valid target {label} must emit OSC 8 start {expected_open:?}, got {rendered:?}"
        );
        assert!(rendered.contains("visible"));
    }

    // 2. StyledText link allocation drops invalid targets and keeps text + valid UTF-8 links.
    let mut pool = LinkPool::new();
    let chunks = vec![
        TextChunk {
            text: "bad".to_owned(),
            fg: Some(Rgba::WHITE),
            bg: None,
            attributes: None,
            link: Some(TextChunkLink {
                url: rejected[0].1.to_owned(),
            }),
        },
        TextChunk {
            text: "good".to_owned(),
            fg: Some(Rgba::WHITE),
            bg: None,
            attributes: None,
            link: Some(TextChunkLink {
                url: accepted[0].1.to_owned(),
            }),
        },
    ];
    let resolved = allocate_styled_text_links(
        &StyledText::new(chunks),
        &mut pool,
        &StyledLinkLimits::new(),
    );
    assert_eq!(resolved.chunks[0].text, "bad");
    assert_eq!(
        resolved.chunks[0]
            .attributes
            .and_then(cellblit::TextAttributes::link_id),
        None,
        "styled text must drop control-bearing link target while keeping text"
    );
    assert_eq!(resolved.chunks[1].text, "good");
    let good_id = resolved.chunks[1]
        .attributes
        .and_then(cellblit::TextAttributes::link_id)
        .ok_or("valid UTF-8 styled-text link must keep its link id")?;
    assert_eq!(pool.get(good_id), Some(accepted[0].1));

    #[cfg(feature = "markdown")]
    {
        use cellblit::buffer::OptimizedBuffer;
        use cellblit::markdown::{MarkdownRenderer, MarkdownStyle};

        // 3. MarkdownRenderer drops control-bearing and >512 targets, keeps text and valid UTF-8 links.
        let mut buf = OptimizedBuffer::new(80, 4);
        let mut md_pool = LinkPool::new();
        let md = format!(
            "[docs]({}) [euro]({}) [long]({})",
            rejected[0].1, accepted[0].1, over_512
        );
        let mut renderer = MarkdownRenderer::new(MarkdownStyle::default());
        renderer.render_to_with_links(&mut buf, 0, 0, &md, &mut md_pool);
        let mut row_text = String::new();
        let mut found_euro_link = false;
        for x in 0..80 {
            if let Some(cell) = buf.get(x, 0) {
                if let Some(ch) = cell.content.as_char() {
                    row_text.push(ch);
                }
                if let Some(link_id) = cell.attributes.link_id() {
                    let target = md_pool.get(link_id);
                    assert_ne!(
                        target,
                        Some(rejected[0].1),
                        "markdown must not link control-bearing URL"
                    );
                    assert_ne!(
                        target,
                        Some(over_512.as_str()),
                        "markdown must not link >512-byte URL"
                    );
                    if target == Some(accepted[0].1) {
                        found_euro_link = true;
                    }
                }
            }
        }
        assert!(
            row_text.contains("docs") && row_text.contains("euro") && row_text.contains("long"),
            "markdown must keep visible text for rejected and accepted links: {row_text:?}"
        );
        assert!(
            found_euro_link,
            "markdown must keep OSC 8 link for valid UTF-8 target"
        );
    }

    // Direct AnsiWriter::begin_hyperlink negative check for rejected target.
    let mut raw = Vec::new();
    let mut w = AnsiWriter::new(&mut raw);
    w.set_link_policy(LinkPolicy::default());
    w.begin_hyperlink(rejected[0].1);
    w.write_str("plain");
    w.end_hyperlink();
    w.flush()?;
    let raw_str = String::from_utf8(raw)?;
    assert!(
        !raw_str.contains("\x1b]8;id="),
        "begin_hyperlink must drop control-bearing URL: {raw_str:?}"
    );
    assert!(raw_str.contains("plain"));
    Ok(())
}
