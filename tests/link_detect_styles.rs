//! Behaviour tests for the link label style that `detect_links_with_syntax_style`
//! gives bare URLs. Expected values are from upstream
//! `lib/detect-links.test.ts`, "styles only bare URLs like link labels and
//! keeps their attributes". The content is ASCII, so upstream's UTF-16
//! offsets equal byte offsets.

use std::error::Error;

use cellblit::highlight::{StyleDefinitionInput, SyntaxStyleRegistry};
use cellblit::{
    LinkHighlight, Rgba, TextAttributes, TextChunk, detect_links_with_syntax_style,
};

type TestResult = Result<(), Box<dyn Error>>;

const CONTENT: &str = "<https://auto.test> https://bare.test";

/// A registry with `markup.link.label` set to fg (100, 150, 255) and underline.
fn label_registry() -> Result<SyntaxStyleRegistry, Box<dyn Error>> {
    let mut registry = SyntaxStyleRegistry::new();
    let style = StyleDefinitionInput::new()
        .with_fg(Rgba::from_rgb_u8(100, 150, 255))
        .with_underline(true);
    registry.register_style("markup.link.label", &style)?;
    Ok(registry)
}

/// One chunk over the whole content, white, with the given attributes.
fn whole_content_chunk(attributes: Option<TextAttributes>) -> Vec<TextChunk> {
    vec![TextChunk {
        text: CONTENT.to_owned(),
        fg: Some(Rgba::WHITE),
        bg: None,
        attributes,
        link: None,
    }]
}

/// Upstream row "styles only bare URLs like link labels and keeps their
/// attributes": the bare URL takes the label colour and ORs in underline.
#[test]
fn bare_url_takes_link_label_style_and_keeps_its_attributes() -> TestResult {
    let result = detect_links_with_syntax_style(
        whole_content_chunk(Some(TextAttributes::BOLD)),
        CONTENT,
        &[LinkHighlight::new(1, 18, "markup.link.url")],
        None,
        &label_registry()?,
    );
    let texts: Vec<&str> = result.iter().map(|chunk| chunk.text.as_str()).collect();
    assert_eq!(texts, ["<", "https://auto.test", "> ", "https://bare.test"]);
    for chunk in &result[..3] {
        assert_eq!(chunk.fg, Some(Rgba::WHITE), "{:?}", chunk.text);
        assert_eq!(
            chunk.attributes,
            Some(TextAttributes::BOLD),
            "{:?}",
            chunk.text
        );
    }
    assert_eq!(
        result[1].link.as_ref().map(|link| link.url.as_str()),
        Some("https://auto.test")
    );
    let bare = &result[3];
    assert_eq!(bare.fg, Some(Rgba::from_rgb_u8(100, 150, 255)));
    assert_eq!(
        bare.attributes,
        Some(TextAttributes::BOLD | TextAttributes::UNDERLINE)
    );
    assert_eq!(
        bare.link.as_ref().map(|link| link.url.as_str()),
        Some("https://bare.test")
    );
    Ok(())
}

/// The same input with no chunk attributes: the bare URL gets the label's
/// underline alone.
#[test]
fn bare_url_without_attributes_gets_the_label_attributes() -> TestResult {
    let result = detect_links_with_syntax_style(
        whole_content_chunk(None),
        CONTENT,
        &[LinkHighlight::new(1, 18, "markup.link.url")],
        None,
        &label_registry()?,
    );
    let bare = result.last().ok_or("no chunks returned")?;
    assert_eq!(bare.text, "https://bare.test");
    assert_eq!(bare.attributes, Some(TextAttributes::UNDERLINE));
    Ok(())
}
