//! Behaviour tests for path links in `detect_links_with_policy` (cip64y):
//! `PATH[:LINE[:COL]]` references become `file://` targets when the policy
//! has a file link base. All content is ASCII, so byte offsets equal
//! character offsets. Every row with the option on uses the base `/work`.

use std::path::Path;

use cellblit::{LinkHighlight, LinkPolicy, TextChunk, detect_links_with_policy};

const MAX_URL_BYTES: usize = 2048;

/// A policy with the file link base set to `/work`.
fn policy_with_base() -> LinkPolicy {
    let mut policy = LinkPolicy::new();
    policy.set_file_link_base(Some(Path::new("/work")));
    policy
}

/// Runs the detector over `content` as one unstyled chunk.
fn detect(content: &str, highlights: &[LinkHighlight], policy: &LinkPolicy) -> Vec<TextChunk> {
    let chunks = vec![TextChunk {
        text: content.to_owned(),
        fg: None,
        bg: None,
        attributes: None,
        link: None,
    }];
    detect_links_with_policy(chunks, content, highlights, None, policy, MAX_URL_BYTES)
}

/// The text of each chunk.
fn texts(chunks: &[TextChunk]) -> Vec<&str> {
    chunks.iter().map(|chunk| chunk.text.as_str()).collect()
}

/// The link target of each chunk.
fn targets(chunks: &[TextChunk]) -> Vec<Option<&str>> {
    chunks
        .iter()
        .map(|chunk| chunk.link.as_ref().map(|link| link.url.as_str()))
        .collect()
}

/// F1: a relative reference with line and column is one link, joined to the base.
#[test]
fn relative_reference_with_line_and_column_is_one_link() {
    let result = detect("see src/app.rs:12:4", &[], &policy_with_base());
    assert_eq!(result.len(), 2);
    assert_eq!(texts(&result), ["see ", "src/app.rs:12:4"]);
    assert_eq!(
        targets(&result),
        [None, Some("file:///work/src/app.rs#12:4")]
    );
}

/// F2: a sentence-ending `.` stays out of both links, with and without a position.
#[test]
fn sentence_end_stays_out_of_path_links() {
    let result = detect(
        "Fixed in /work/src/a.rs. See src/b.rs:7.",
        &[],
        &policy_with_base(),
    );
    assert_eq!(
        texts(&result),
        ["Fixed in ", "/work/src/a.rs", ". See ", "src/b.rs:7", "."]
    );
    assert_eq!(
        targets(&result),
        [
            None,
            Some("file:///work/src/a.rs"),
            None,
            Some("file:///work/src/b.rs#7"),
            None
        ]
    );
}

/// F3: a path inside a `markup.raw` highlight is linked, unlike a bare URL.
#[test]
fn path_in_inline_code_is_linked() {
    let result = detect(
        "see `src/app.rs:12:4`",
        &[LinkHighlight::new(4, 21, "markup.raw")],
        &policy_with_base(),
    );
    assert_eq!(result.len(), 3);
    assert_eq!(texts(&result), ["see `", "src/app.rs:12:4", "`"]);
    assert_eq!(
        targets(&result),
        [None, Some("file:///work/src/app.rs#12:4"), None]
    );
}

/// F4 (guard): with no file link base, a path is not linked; a bare URL still is.
#[test]
fn default_policy_links_no_path() {
    let result = detect(
        "see src/app.rs:12:4 or https://x.dev",
        &[],
        &LinkPolicy::new(),
    );
    assert_eq!(result.len(), 2);
    assert_eq!(texts(&result), ["see src/app.rs:12:4 or ", "https://x.dev"]);
    assert_eq!(targets(&result), [None, Some("https://x.dev")]);
}

/// F5: prose, versions, ratios and addresses are not paths, even with the option on.
#[test]
fn prose_and_versions_are_not_paths() {
    let content =
        "e.g. and/or, v1.2.3, self.cells, the /help command, ratio 3:2 at 12:30, 192.0.2.1:8080";
    let result = detect(content, &[], &policy_with_base());
    assert_eq!(result.len(), 1);
    assert_eq!(texts(&result), [content]);
    assert_eq!(targets(&result), [None]);
}

/// F6: a URL is found as before with paths on, and a path after it is linked.
#[test]
fn urls_are_found_as_before_with_paths_on() {
    let result = detect(
        "see https://x.dev/a/b.rs:3 and src/b.rs:3",
        &[],
        &policy_with_base(),
    );
    assert_eq!(
        texts(&result),
        ["see ", "https://x.dev/a/b.rs:3", " and ", "src/b.rs:3"]
    );
    assert_eq!(
        targets(&result),
        [
            None,
            Some("https://x.dev/a/b.rs:3"),
            None,
            Some("file:///work/src/b.rs#3")
        ]
    );
}
