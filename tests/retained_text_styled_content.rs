//! Behaviour of `TextRenderable::styled_content`, the styled side of upstream
//! `Text.content` and `Text.chunks` (`src/renderables/Text.ts` of
//! `anomalyco/opentui`). Task  piece 5.

use cellblit::color::Rgba;
use cellblit::retained::{TextOptions, TextRenderable};
use cellblit::text::{StyledText, TextChunk};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const RED: Rgba = Rgba::rgb(1.0, 0.0, 0.0);
const BLUE: Rgba = Rgba::rgb(0.0, 0.0, 1.0);

fn chunk(text: &str, fg: Option<Rgba>) -> TextChunk {
    TextChunk {
        text: text.to_owned(),
        fg,
        bg: None,
        attributes: None,
        link: None,
    }
}

fn two_chunk_text() -> TextRenderable {
    TextRenderable::with_options(
        "styled",
        TextOptions {
            content: StyledText::new(vec![chunk("ab", Some(RED)), chunk("cd", Some(BLUE))]),
            ..TextOptions::default()
        },
    )
}

#[test]
fn with_options_content_is_returned_as_its_chunks() -> TestResult {
    let text = two_chunk_text();
    let styled = text.styled_content();

    assert_eq!(styled.chunks.len(), 2);
    let first = styled.chunks.first().ok_or("missing first chunk")?;
    let second = styled.chunks.get(1).ok_or("missing second chunk")?;
    assert_eq!(first.text, "ab");
    assert_eq!(second.text, "cd");
    assert_eq!(first.fg, Some(RED));
    assert_eq!(second.fg, Some(BLUE));
    assert_eq!(text.content(), "abcd");
    Ok(())
}

#[test]
fn set_styled_content_replaces_the_chunks() -> TestResult {
    let mut text = two_chunk_text();
    text.set_styled_content(StyledText::new(vec![chunk("x", Some(BLUE))]));
    let styled = text.styled_content();

    assert_eq!(styled.chunks.len(), 1);
    let only = styled.chunks.first().ok_or("missing chunk")?;
    assert_eq!(only.text, "x");
    assert_eq!(only.fg, Some(BLUE));
    assert_eq!(text.content(), "x");
    Ok(())
}

#[test]
fn set_content_gives_one_unstyled_chunk() -> TestResult {
    let mut text = two_chunk_text();
    text.set_content("plain");
    let styled = text.styled_content();

    // `set_content` stores `StyledText::from(String)`: one chunk, no style.
    assert_eq!(styled.plain_text(), "plain");
    assert_eq!(styled.chunks.len(), 1);
    let only = styled.chunks.first().ok_or("missing chunk")?;
    assert_eq!(only.fg, None);
    assert_eq!(only.bg, None);
    assert_eq!(only.attributes, None);
    Ok(())
}

#[test]
fn default_options_give_zero_chunks() -> TestResult {
    // Zero chunks, not one empty chunk. `TextOptions::default()` sets
    // `content: StyledText::default()` (src/retained/text.rs), `StyledText`
    // derives `Default`, so its `chunks` is an empty `Vec`, and
    // `with_options` stores that content unchanged. (`TextRenderable::new`
    // with `""` differs: it goes through `From<String>`, which always builds
    // one chunk. Upstream's default `""` also gives one empty chunk.)
    let text = TextRenderable::with_options("empty", TextOptions::default());
    let styled = text.styled_content();

    assert_eq!(styled.chunks.len(), 0);
    assert_eq!(styled, &StyledText::default());
    assert_eq!(styled.plain_text(), "");
    assert_eq!(text.content(), "");
    Ok(())
}
