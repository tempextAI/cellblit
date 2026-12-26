//! Upstream's open HAST node shape and its conversion to styled chunks.
//!
//! [`HastRecord`] is upstream OpenTUI's `HASTNode` union from
//! `lib/hast-styled-text.ts`: a text node or an element with a tag name,
//! optional properties and children. [`hast_to_styled_text`] is upstream's
//! `hastToStyledText`. The closed [`HastNode`](super::HastNode) enum and
//! [`HastRenderer`](super::HastRenderer) are separate and unchanged.
//!
//! The conversion walks the tree without recursion. The derived `Clone`,
//! `Debug`, `PartialEq` and `Drop` of a nested record still recurse once per
//! level, as upstream's own conversion does.

use crate::highlight::SyntaxStyleRegistry;
use crate::text::{StyledText, TextChunk};

/// The style name merged for text that no ancestor gives a class.
///
/// Upstream hard-codes this name and gives no way to change it.
const DEFAULT_STYLE_NAME: &str = "default";

/// One node of an upstream HAST tree: upstream's `HASTNode`.
///
/// Upstream's union has no other node type. A root node is not part of it;
/// wrap a root's children in an element.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum HastRecord {
    /// A text node, upstream's `HASTText`.
    Text(HastText),
    /// An element node, upstream's `HASTElement`.
    Element(HastElement),
}

/// A text node: upstream's `HASTText` (`type: "text"`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct HastText {
    /// The text, upstream's `value`.
    pub value: String,
}

impl HastText {
    /// A text node that holds `value`.
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self {
            value: value.into(),
        }
    }
}

/// An element node: upstream's `HASTElement` (`type: "element"`).
///
/// The conversion never reads the tag name, as upstream does not. A known
/// tag and an unknown tag with the same properties give the same chunks.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct HastElement {
    /// The tag name, upstream's `tagName`.
    pub tag_name: String,
    /// The optional properties, upstream's `properties`.
    pub properties: Option<HastProperties>,
    /// The child nodes in order, upstream's `children`.
    pub children: Vec<HastRecord>,
}

impl HastElement {
    /// An element with `tag_name`, `properties` and `children`.
    #[must_use]
    pub fn new(
        tag_name: impl Into<String>,
        properties: Option<HastProperties>,
        children: Vec<HastRecord>,
    ) -> Self {
        Self {
            tag_name: tag_name.into(),
            properties,
            children,
        }
    }
}

/// The properties of an element: upstream's `properties` object.
///
/// Upstream declares and reads only `className`, so only `class_name` is
/// held.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct HastProperties {
    /// The class names as one string, upstream's `className`.
    pub class_name: Option<String>,
}

impl HastProperties {
    /// Properties with no class name.
    #[must_use]
    pub const fn new() -> Self {
        Self { class_name: None }
    }

    /// These properties with the class name set to `class_name`.
    #[must_use]
    pub fn with_class_name(mut self, class_name: impl Into<String>) -> Self {
        self.class_name = Some(class_name.into());
        self
    }
}

impl HastRecord {
    /// A text node that holds `value`.
    #[must_use]
    pub fn text(value: impl Into<String>) -> Self {
        Self::Text(HastText::new(value))
    }

    /// An element with `tag_name`, an optional class name and `children`.
    ///
    /// With `None` the element has no properties.
    #[must_use]
    pub fn element(
        tag_name: impl Into<String>,
        class_name: Option<&str>,
        children: Vec<HastRecord>,
    ) -> Self {
        let properties = class_name.map(|name| HastProperties::new().with_class_name(name));
        Self::Element(HastElement::new(tag_name, properties, children))
    }
}

/// Convert a HAST tree to styled text: upstream's `hastToStyledText`.
///
/// Each text node gives one chunk, in document order, including a text node
/// with an empty value. An element with no children gives no chunk.
///
/// Each element adds the parts of its class name to the class list its
/// children inherit. The class name splits on U+0020 only, as upstream's
/// `split(" ")` does: `"a  b"` gives `"a"`, `""` and `"b"`, and an empty part
/// matches no style. An empty class name adds nothing. Each chunk takes the
/// colors and attributes of [`SyntaxStyleRegistry::merge_styles`] for the
/// inherited class list, root first. Only when that list is empty does the
/// chunk take the style name `"default"`, which upstream hard-codes; a class
/// with no registered style gives no colors and no attributes. Every chunk
/// has `attributes` set and no link.
///
/// As upstream, the registry caches one merge for each distinct class list.
///
/// The walk keeps a path of child-list cursors, so it uses no recursion. Its
/// memory grows with the tree depth and the inherited class count only.
/// There is no depth cap, as upstream has none.
#[must_use]
pub fn hast_to_styled_text(hast: &HastRecord, syntax_style: &SyntaxStyleRegistry) -> StyledText {
    let mut chunks = Vec::new();
    // The class list of the node being read, root classes first.
    let mut classes: Vec<&str> = Vec::new();
    // Each path entry is a list of siblings, the position of the next one to
    // read, and the length of the class list their parent inherited. The last
    // entry is the list being read; when its nodes run out it is dropped and
    // the class list is cut back to that length. The loop runs once per node
    // and once per list.
    let mut path: Vec<(&[HastRecord], usize, usize)> = vec![(std::slice::from_ref(hast), 0, 0)];
    while let Some((siblings, position, inherited)) = path.last_mut() {
        let siblings: &[HastRecord] = siblings;
        let Some(node) = siblings.get(*position) else {
            classes.truncate(*inherited);
            path.truncate(path.len().saturating_sub(1));
            continue;
        };
        *position += 1;
        match node {
            HastRecord::Text(text) => {
                let merged = if classes.is_empty() {
                    syntax_style.merge_styles(&[DEFAULT_STYLE_NAME])
                } else {
                    syntax_style.merge_styles(&classes)
                };
                chunks.push(TextChunk {
                    text: text.value.clone(),
                    fg: merged.fg,
                    bg: merged.bg,
                    attributes: Some(merged.attributes),
                    link: None,
                });
            }
            HastRecord::Element(element) => {
                let inherited = classes.len();
                if let Some(class_name) = element
                    .properties
                    .as_ref()
                    .and_then(|properties| properties.class_name.as_deref())
                    .filter(|class_name| !class_name.is_empty())
                {
                    classes.extend(class_name.split(' '));
                }
                path.push((&element.children, 0, inherited));
            }
        }
    }
    StyledText::new(chunks)
}

#[cfg(test)]
mod tests {
    use super::{HastElement, HastProperties, HastRecord, hast_to_styled_text};
    use crate::color::{RgbTriplet, Rgba};
    use crate::highlight::{StyleDefinitionInput, SyntaxStyleRegistry};
    use crate::style::TextAttributes;
    use crate::text::TextChunk;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    const WHITE: Option<RgbTriplet> = Some((255, 255, 255));

    /// The fixture registry `R` of the  survey.
    fn registry() -> Result<SyntaxStyleRegistry, Box<dyn std::error::Error>> {
        Ok(SyntaxStyleRegistry::from_styles([
            ("default", StyleDefinitionInput::new().with_fg("#FFFFFF")),
            (
                "keyword",
                StyleDefinitionInput::new()
                    .with_fg("#FF0000")
                    .with_bold(true),
            ),
            (
                "string",
                StyleDefinitionInput::new()
                    .with_fg("#00FF00")
                    .with_bg("#000080")
                    .with_italic(true),
            ),
            ("plain", StyleDefinitionInput::new().with_bold(false)),
        ])?)
    }

    fn fg(chunk: &TextChunk) -> Option<RgbTriplet> {
        chunk.fg.map(Rgba::to_rgb_u8)
    }

    #[test]
    fn text_record_gives_one_default_chunk() -> TestResult {
        let styled = hast_to_styled_text(&HastRecord::text("hi"), &registry()?);
        assert_eq!(styled.chunks.len(), 1);
        let chunk = styled.chunks.first().ok_or("no chunk")?;
        assert_eq!(chunk.text, "hi");
        assert_eq!(fg(chunk), WHITE);
        assert_eq!(chunk.bg, None);
        assert_eq!(chunk.attributes, Some(TextAttributes::empty()));
        assert_eq!(chunk.link, None);
        Ok(())
    }

    #[test]
    fn element_children_give_chunks_in_document_order() -> TestResult {
        let tree = HastRecord::element(
            "div",
            None,
            vec![
                HastRecord::text("a"),
                HastRecord::element("em", None, vec![HastRecord::text("b")]),
                HastRecord::text("c"),
            ],
        );
        let styled = hast_to_styled_text(&tree, &registry()?);
        let texts: Vec<&str> = styled.chunks.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(texts, ["a", "b", "c"]);
        for chunk in &styled.chunks {
            assert_eq!(fg(chunk), WHITE);
            assert_eq!(chunk.bg, None);
            assert_eq!(chunk.attributes, Some(TextAttributes::empty()));
        }
        Ok(())
    }

    #[test]
    fn empty_element_gives_no_chunk_and_empty_text_gives_one() -> TestResult {
        let registry = registry()?;
        let section = hast_to_styled_text(&HastRecord::element("section", None, vec![]), &registry);
        assert_eq!(section.chunks.len(), 0);
        let paragraph = hast_to_styled_text(
            &HastRecord::element("p", None, vec![HastRecord::text("")]),
            &registry,
        );
        assert_eq!(paragraph.chunks.len(), 1);
        let chunk = paragraph.chunks.first().ok_or("no chunk")?;
        assert_eq!(chunk.text, "");
        assert_eq!(fg(chunk), WHITE);
        Ok(())
    }

    #[test]
    fn empty_registry_gives_chunk_with_no_style() -> TestResult {
        let styled = hast_to_styled_text(&HastRecord::text("q"), &SyntaxStyleRegistry::new());
        assert_eq!(styled.chunks.len(), 1);
        let chunk = styled.chunks.first().ok_or("no chunk")?;
        assert_eq!(chunk.text, "q");
        assert_eq!(chunk.fg, None);
        assert_eq!(chunk.bg, None);
        assert_eq!(chunk.attributes, Some(TextAttributes::empty()));
        Ok(())
    }

    #[test]
    fn unknown_tag_converts_as_a_known_tag() -> TestResult {
        let registry = registry()?;
        let unknown = hast_to_styled_text(
            &HastRecord::element("x-unknown-tag", None, vec![HastRecord::text("u")]),
            &registry,
        );
        let known = hast_to_styled_text(
            &HastRecord::element("span", None, vec![HastRecord::text("u")]),
            &registry,
        );
        let chunk = unknown.chunks.first().ok_or("no chunk")?;
        assert_eq!(chunk.text, "u");
        assert_eq!(fg(chunk), WHITE);
        assert_eq!(unknown.chunks.len(), 1);
        assert_eq!(unknown, known);
        Ok(())
    }

    #[test]
    fn thousand_nested_elements_give_one_chunk() -> TestResult {
        let mut tree = HastRecord::text("deep");
        for _ in 0..1_000 {
            tree = HastRecord::element("span", None, vec![tree]);
        }
        let styled = hast_to_styled_text(&tree, &registry()?);
        assert_eq!(styled.chunks.len(), 1);
        let chunk = styled.chunks.first().ok_or("no chunk")?;
        assert_eq!(chunk.text, "deep");
        assert_eq!(fg(chunk), WHITE);
        Ok(())
    }

    const RED: Option<RgbTriplet> = Some((255, 0, 0));
    const GREEN: Option<RgbTriplet> = Some((0, 255, 0));
    const NAVY: Option<RgbTriplet> = Some((0, 0, 128));

    fn bg(chunk: &TextChunk) -> Option<RgbTriplet> {
        chunk.bg.map(Rgba::to_rgb_u8)
    }

    /// The single chunk of a `span` with class `class_name` around `text`.
    fn span_chunk(
        class_name: &str,
        text: &str,
        registry: &SyntaxStyleRegistry,
    ) -> Result<TextChunk, Box<dyn std::error::Error>> {
        let tree = HastRecord::element("span", Some(class_name), vec![HastRecord::text(text)]);
        let styled = hast_to_styled_text(&tree, registry);
        if styled.chunks.len() != 1 {
            return Err(format!("{} chunks for one text", styled.chunks.len()).into());
        }
        Ok(styled.chunks.into_iter().next().ok_or("no chunk")?)
    }

    #[test]
    fn class_name_replaces_the_default_style() -> TestResult {
        let chunk = span_chunk("keyword", "let", &registry()?)?;
        assert_eq!(chunk.text, "let");
        assert_eq!(fg(&chunk), RED);
        assert_eq!(chunk.bg, None);
        assert_eq!(chunk.attributes, Some(TextAttributes::BOLD));
        assert_eq!(chunk.link, None);
        Ok(())
    }

    #[test]
    fn child_classes_add_to_parent_classes() -> TestResult {
        let tree = HastRecord::element(
            "span",
            Some("keyword"),
            vec![HastRecord::element(
                "span",
                Some("string"),
                vec![HastRecord::text("s")],
            )],
        );
        let styled = hast_to_styled_text(&tree, &registry()?);
        assert_eq!(styled.chunks.len(), 1);
        let chunk = styled.chunks.first().ok_or("no chunk")?;
        assert_eq!(chunk.text, "s");
        assert_eq!(fg(chunk), GREEN);
        assert_eq!(bg(chunk), NAVY);
        assert_eq!(
            chunk.attributes,
            Some(TextAttributes::BOLD | TextAttributes::ITALIC)
        );
        Ok(())
    }

    #[test]
    fn unknown_class_gives_no_style_and_dotted_class_uses_base_scope() -> TestResult {
        let registry = registry()?;
        let unknown = span_chunk("nosuch", "n", &registry)?;
        assert_eq!(unknown.text, "n");
        assert_eq!(unknown.fg, None);
        assert_eq!(unknown.bg, None);
        assert_eq!(unknown.attributes, Some(TextAttributes::empty()));
        let dotted = span_chunk("keyword.control", "k", &registry)?;
        assert_eq!(dotted.text, "k");
        assert_eq!(fg(&dotted), RED);
        assert_eq!(dotted.attributes, Some(TextAttributes::BOLD));
        Ok(())
    }

    #[test]
    fn empty_class_name_keeps_default_and_single_space_gives_no_style() -> TestResult {
        let registry = registry()?;
        let empty = span_chunk("", "e", &registry)?;
        assert_eq!(empty.text, "e");
        assert_eq!(fg(&empty), WHITE);
        assert_eq!(empty.attributes, Some(TextAttributes::empty()));
        let space = span_chunk(" ", "w", &registry)?;
        assert_eq!(space.text, "w");
        assert_eq!(space.fg, None);
        assert_eq!(space.bg, None);
        assert_eq!(space.attributes, Some(TextAttributes::empty()));
        Ok(())
    }

    #[test]
    fn class_name_splits_on_one_space_only() -> TestResult {
        let registry = registry()?;
        let two_spaces = span_chunk("keyword  string", "t", &registry)?;
        assert_eq!(fg(&two_spaces), GREEN);
        assert_eq!(bg(&two_spaces), NAVY);
        assert_eq!(
            two_spaces.attributes,
            Some(TextAttributes::BOLD | TextAttributes::ITALIC)
        );
        let tab = span_chunk("keyword\tstring", "t", &registry)?;
        assert_eq!(tab.fg, None);
        assert_eq!(tab.bg, None);
        assert_eq!(tab.attributes, Some(TextAttributes::empty()));
        let cleared = span_chunk("keyword plain", "t", &registry)?;
        assert_eq!(fg(&cleared), RED);
        assert_eq!(cleared.attributes, Some(TextAttributes::empty()));
        Ok(())
    }

    /// Upstream `hastToTextChunks`: an element whose `properties.className`
    /// is set adds that class for its text; an element with properties but
    /// no `className` adds none, so its text merges "default".
    #[test]
    fn properties_with_class_name_style_the_element_text() -> TestResult {
        let span = HastElement::new(
            "span",
            Some(HastProperties::new().with_class_name("string")),
            vec![HastRecord::text("s")],
        );
        let tree = HastRecord::Element(HastElement::new(
            "div",
            Some(HastProperties::new()),
            vec![HastRecord::text("a"), HastRecord::Element(span)],
        ));
        let styled = hast_to_styled_text(&tree, &registry()?);
        let texts: Vec<&str> = styled.chunks.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(texts, ["a", "s"]);
        let plain = styled.chunks.first().ok_or("no first chunk")?;
        assert_eq!(fg(plain), WHITE);
        assert_eq!(plain.bg, None);
        assert_eq!(plain.attributes, Some(TextAttributes::empty()));
        let classed = styled.chunks.get(1).ok_or("no second chunk")?;
        assert_eq!(fg(classed), GREEN);
        assert_eq!(bg(classed), NAVY);
        assert_eq!(classed.attributes, Some(TextAttributes::ITALIC));
        Ok(())
    }

    #[test]
    fn merge_cache_holds_one_entry_per_class_list() -> TestResult {
        let registry = registry()?;
        let tree = HastRecord::element(
            "div",
            None,
            vec![
                HastRecord::text("a"),
                HastRecord::element(
                    "span",
                    Some("keyword"),
                    vec![
                        HastRecord::text("b"),
                        HastRecord::element("span", Some("string"), vec![HastRecord::text("c")]),
                    ],
                ),
            ],
        );
        assert_eq!(registry.get_cache_size(), 0);
        let first = hast_to_styled_text(&tree, &registry);
        assert_eq!(registry.get_cache_size(), 3);
        let second = hast_to_styled_text(&tree, &registry);
        assert_eq!(registry.get_cache_size(), 3);
        let texts: Vec<&str> = first.chunks.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(texts, ["a", "b", "c"]);
        assert_eq!(first, second);
        Ok(())
    }
}
