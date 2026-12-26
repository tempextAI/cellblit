//! Behaviour tests for the bare URL scan of [`detect_link_ranges`], after the
//! `BARE_URL` match and trim loop in `lib/detect-links.ts` of
//! `anomalyco/opentui`.

use std::error::Error;

use super::{
    LinkHighlight, LinkRange, detect_link_ranges, detect_links, detect_links_with_policy,
    normalize_markdown_link_target,
};
use crate::color::Rgba;
use crate::link::LinkPolicy;
use crate::text::{TextChunk, TextChunkLink};

type TestResult = Result<(), Box<dyn Error>>;

/// Each range as `(start, end, url)`, the form the expected values use.
fn triples(ranges: &[LinkRange]) -> Vec<(usize, usize, &str)> {
    ranges
        .iter()
        .map(|range| (range.start, range.end, range.url.as_str()))
        .collect()
}

/// Each range as `(start, end, url, is_label)`.
fn quads(ranges: &[LinkRange]) -> Vec<(usize, usize, &str, bool)> {
    ranges
        .iter()
        .map(|range| (range.start, range.end, range.url.as_str(), range.is_label))
        .collect()
}

#[test]
fn bare_url_drops_a_trailing_period() -> TestResult {
    let ranges = detect_link_ranges("See https://a.com/x.", &[]);

    assert_eq!(ranges.len(), 1);
    let range = ranges.first().ok_or("missing range")?;
    assert_eq!((range.start, range.end), (4, 19));
    assert_eq!(range.url, "https://a.com/x");
    assert!(!range.is_label);
    Ok(())
}

#[test]
fn bare_url_keeps_balanced_closing_parens() -> TestResult {
    let nested = detect_link_ranges("(https://a.com/p(q)).", &[]);
    let wrapped = detect_link_ranges("(see https://a.com/b)", &[]);

    assert_eq!(triples(&nested), vec![(1, 19, "https://a.com/p(q)")]);
    assert_eq!(triples(&wrapped), vec![(5, 20, "https://a.com/b")]);
    let range = wrapped.first().ok_or("missing range")?;
    assert!(!range.is_label);
    Ok(())
}

#[test]
fn bare_url_scheme_edges() -> TestResult {
    let scheme_only = detect_link_ranges("http://.", &[]);
    let range = scheme_only.first().ok_or("missing range")?;

    assert_eq!(triples(&scheme_only), vec![(0, 7, "http://")]);
    assert!(!range.is_label);
    assert_eq!(detect_link_ranges("http://", &[]), Vec::new());
    assert_eq!(
        triples(&detect_link_ranges("HTTPS://A.COM", &[])),
        vec![(0, 13, "HTTPS://A.COM")]
    );
    assert_eq!(detect_link_ranges("mail me@x.com", &[]), Vec::new());
    assert_eq!(detect_link_ranges("ftp://a.com", &[]), Vec::new());
    Ok(())
}

#[test]
fn bare_url_offsets_are_bytes_in_order() -> TestResult {
    let after_emoji = detect_link_ranges("\u{1f600} https://a.com", &[]);
    let two = detect_link_ranges("a https://x.io, https://y.io!", &[]);

    assert_eq!(triples(&after_emoji), vec![(5, 18, "https://a.com")]);
    assert_eq!(
        triples(&two),
        vec![(2, 14, "https://x.io"), (16, 28, "https://y.io")]
    );
    let second = two.get(1).ok_or("missing range")?;
    assert!(!second.is_label);
    Ok(())
}

#[test]
fn concealed_delimiters_are_cut_from_a_bare_url() -> TestResult {
    let content = "**https://a.com**";
    let highlights = [
        LinkHighlight::new(0, 2, "conceal").with_conceal_empty(true),
        LinkHighlight::new(15, 17, "conceal").with_conceal_empty(true),
    ];
    let concealed = detect_link_ranges(content, &highlights);
    let plain = detect_link_ranges(content, &[]);

    assert_eq!(triples(&concealed), vec![(2, 15, "https://a.com")]);
    assert_eq!(triples(&plain), vec![(2, 17, "https://a.com**")]);
    let range = concealed.first().ok_or("missing range")?;
    assert!(!range.is_label);
    Ok(())
}

#[test]
fn raw_highlight_drops_a_bare_url_inside_it() -> TestResult {
    let content = "`https://a.com`";
    let raw = detect_link_ranges(content, &[LinkHighlight::new(0, 15, "markup.raw.inline")]);
    let plain = detect_link_ranges(content, &[]);

    assert_eq!(raw, Vec::new());
    assert_eq!(triples(&plain), vec![(1, 14, "https://a.com")]);
    let range = plain.first().ok_or("missing range")?;
    assert!(!range.is_label);
    Ok(())
}

#[test]
fn label_highlight_before_a_url_gives_a_label_range() -> TestResult {
    let docs = detect_link_ranges(
        "[docs](https://a.com)",
        &[
            LinkHighlight::new(1, 5, "markup.link.label"),
            LinkHighlight::new(7, 20, "markup.link.url"),
        ],
    );
    let angled = detect_link_ranges(
        "[d](<https://a.com>)",
        &[
            LinkHighlight::new(1, 2, "markup.link.label"),
            LinkHighlight::new(5, 18, "markup.link.url"),
        ],
    );

    assert_eq!(
        quads(&docs),
        vec![
            (1, 5, "https://a.com", true),
            (7, 20, "https://a.com", false)
        ]
    );
    assert_eq!(
        quads(&angled),
        vec![
            (1, 2, "https://a.com", true),
            (5, 18, "https://a.com", false)
        ]
    );
    let label = docs.first().ok_or("missing range")?;
    assert!(label.is_label);
    Ok(())
}

#[test]
fn escaped_link_target_is_normalized() -> TestResult {
    let escaped = detect_link_ranges(
        "[a](https://x.io/a\\_b)",
        &[
            LinkHighlight::new(1, 2, "markup.link.label"),
            LinkHighlight::new(4, 21, "markup.link.url"),
        ],
    );
    let mailto = detect_link_ranges(
        "mailto:me@x.com",
        &[LinkHighlight::new(0, 15, "string.special.url")],
    );

    assert_eq!(
        quads(&escaped),
        vec![
            (1, 2, "https://x.io/a_b", true),
            (4, 21, "https://x.io/a_b", false)
        ]
    );
    assert_eq!(normalize_markdown_link_target("a\\_b\\q"), "a_b\\q");
    assert_eq!(triples(&mailto), vec![(0, 15, "mailto:me@x.com")]);
    let label = escaped.first().ok_or("missing range")?;
    assert!(label.is_label);
    Ok(())
}

/// An unstyled chunk of `text`, linked to `url` when one is given.
fn text_chunk(text: &str, url: Option<&str>) -> TextChunk {
    TextChunk {
        text: text.to_owned(),
        fg: None,
        bg: None,
        attributes: None,
        link: url.map(|url| TextChunkLink {
            url: url.to_owned(),
        }),
    }
}

/// Each chunk as `(text, link url)`.
fn parts(chunks: &[TextChunk]) -> Vec<(&str, Option<&str>)> {
    chunks
        .iter()
        .map(|chunk| {
            let url = chunk.link.as_ref().map(|link| link.url.as_str());
            (chunk.text.as_str(), url)
        })
        .collect()
}

#[test]
fn detect_links_splits_a_chunk_at_link_edges() -> TestResult {
    let fg = Some(Rgba::from_rgb_u8(255, 0, 0));
    let chunk = TextChunk {
        fg,
        ..text_chunk("see https://a.com now", None)
    };
    let linked = detect_links(vec![chunk], "see https://a.com now", &[], None);

    assert_eq!(
        parts(&linked),
        vec![
            ("see ", None),
            ("https://a.com", Some("https://a.com")),
            (" now", None)
        ]
    );
    let middle = linked.get(1).ok_or("missing chunk")?;
    assert_eq!(
        middle.link,
        Some(TextChunkLink {
            url: "https://a.com".to_owned()
        })
    );
    assert!(linked.iter().all(|part| part.fg == fg));
    Ok(())
}

#[test]
fn detect_links_carries_a_link_across_chunks() -> TestResult {
    let chunks = vec![
        text_chunk("see https://a", None),
        text_chunk(".com now", None),
    ];
    let linked = detect_links(chunks, "see https://a.com now", &[], None);

    assert_eq!(linked.len(), 4);
    assert_eq!(
        parts(&linked),
        vec![
            ("see ", None),
            ("https://a", Some("https://a.com")),
            (".com", Some("https://a.com")),
            (" now", None)
        ]
    );
    let last = linked.get(3).ok_or("missing chunk")?;
    assert_eq!(last.link, None);
    Ok(())
}

#[test]
fn detect_links_passes_through_empty_and_linked_chunks() -> TestResult {
    let content = "see https://a.com now";
    let kept = vec![
        text_chunk("", None),
        text_chunk(content, Some("https://b.com")),
    ];
    let no_url = vec![text_chunk("see a now", None)];
    let sourced = detect_links(
        vec![
            text_chunk("see https://a", None),
            text_chunk(".com now", None),
        ],
        content,
        &[],
        Some(&[0..13, 13..21]),
    );

    assert_eq!(detect_links(kept.clone(), content, &[], None), kept);
    assert_eq!(detect_links(no_url.clone(), "see a now", &[], None), no_url);
    assert_eq!(
        parts(&sourced),
        vec![
            ("see ", None),
            ("https://a", Some("https://a.com")),
            (".com", Some("https://a.com")),
            (" now", None)
        ]
    );
    let first = sourced.first().ok_or("missing chunk")?;
    assert_eq!(first.link, None);
    Ok(())
}

#[test]
fn detect_links_keeps_a_chunk_missing_from_the_content() -> TestResult {
    let missing = vec![text_chunk("https://b.com", None)];
    let linked = detect_links(missing.clone(), "see https://a.com now", &[], None);

    assert_eq!(linked.len(), 1);
    assert_eq!(linked, missing);
    let chunk = linked.first().ok_or("missing chunk")?;
    assert_eq!(chunk.link, None);
    Ok(())
}

/// URL length limit for the policy tests that do not test the length.
const MAX_URL_BYTES: usize = 2048;

#[test]
fn policy_rejects_a_highlighted_url_and_its_label() -> TestResult {
    let content = "[x](javascript:alert(1))";
    let highlights = [
        LinkHighlight::new(1, 2, "markup.link.label"),
        LinkHighlight::new(4, 23, "markup.link.url"),
    ];
    let chunks = vec![text_chunk(content, None)];
    let mut javascript = LinkPolicy::new();
    javascript.set_allowed_schemes(["javascript"]);
    let rejected = detect_links_with_policy(
        chunks.clone(),
        content,
        &highlights,
        None,
        &LinkPolicy::new(),
        MAX_URL_BYTES,
    );
    let allowed = detect_links_with_policy(
        chunks.clone(),
        content,
        &highlights,
        None,
        &javascript,
        MAX_URL_BYTES,
    );

    assert_eq!(rejected, chunks);
    assert_eq!(
        parts(&allowed),
        vec![
            ("[", None),
            ("x", Some("javascript:alert(1)")),
            ("](", None),
            ("javascript:alert(1)", Some("javascript:alert(1)")),
            (")", None)
        ]
    );
    let url = allowed.get(3).ok_or("missing chunk")?;
    assert_eq!(url.text, "javascript:alert(1)");
    assert_eq!(
        url.link,
        Some(TextChunkLink {
            url: "javascript:alert(1)".to_owned()
        })
    );
    Ok(())
}

#[test]
fn policy_checks_every_bare_url() -> TestResult {
    let content = "http://a.com https://b.com";
    let mut https = LinkPolicy::new();
    https.set_allowed_schemes(["https"]);
    let linked = detect_links_with_policy(
        vec![text_chunk(content, None)],
        content,
        &[],
        None,
        &https,
        MAX_URL_BYTES,
    );

    assert_eq!(
        parts(&linked),
        vec![
            ("http://a.com ", None),
            ("https://b.com", Some("https://b.com"))
        ]
    );
    let first = linked.first().ok_or("missing chunk")?;
    assert_eq!(first.link, None);
    let second = linked.get(1).ok_or("missing chunk")?;
    assert_eq!(second.text, "https://b.com");
    Ok(())
}

#[test]
fn url_length_limit_is_inclusive() -> TestResult {
    // Both a caller-specified limit (64) and the OSC 8 policy cap (512) are
    // inclusive on the exact byte boundary and drop one byte over.
    for limit in [64_usize, crate::link::MAX_LINK_URL_BYTES] {
        let prefix = "https://a.com/";
        let at_limit = format!("{prefix}{}", "a".repeat(limit - prefix.len()));
        let over_limit = format!("{at_limit}a");
        let link_one = |url: &str| {
            detect_links_with_policy(
                vec![text_chunk(url, None)],
                url,
                &[],
                None,
                &LinkPolicy::new(),
                limit,
            )
        };
        let linked = link_one(&at_limit);
        let unlinked = link_one(&over_limit);

        assert_eq!((at_limit.len(), over_limit.len()), (limit, limit + 1));
        assert_eq!(
            parts(&linked),
            vec![(at_limit.as_str(), Some(at_limit.as_str()))]
        );
        assert_eq!(unlinked, vec![text_chunk(&over_limit, None)]);
        let chunk = unlinked.first().ok_or("missing chunk")?;
        assert_eq!(chunk.link, None);
    }
    Ok(())
}

#[test]
fn disabled_policy_links_nothing() -> TestResult {
    let content = "https://a.com";
    let chunks = vec![text_chunk(content, None)];
    let linked = detect_links_with_policy(
        chunks.clone(),
        content,
        &[],
        None,
        &LinkPolicy::disabled(),
        MAX_URL_BYTES,
    );

    assert_eq!(linked, chunks);
    assert_eq!(linked.len(), 1);
    let chunk = linked.first().ok_or("missing chunk")?;
    assert_eq!(chunk.link, None);
    Ok(())
}
