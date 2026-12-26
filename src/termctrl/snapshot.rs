//! The `termctrl-semantic-snapshot-v1` payload.
//!
//! The shape is fixed by the tool that consumes it, so the types here mirror it
//! exactly rather than inventing a nicer one. Two properties of that format are
//! worth knowing before you build a snapshot:
//!
//! - The node list is **flat**. There is no nesting and no parent link; a node
//!   names itself and nothing else.
//! - There are **no bounds**. Position and size are not part of the payload,
//!   because the consumer identifies elements by id and asks the screen about
//!   geometry separately.

use std::collections::HashSet;

use super::json::JsonWriter;

/// What a node is, from the point of view of something driving the interface.
///
/// The set is closed because the consumer matches on these three strings; a
/// role it does not recognize is not more informative, only less useful.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Accepts typed text.
    Textbox,
    /// Responds to a click.
    Button,
    /// Focusable, but neither of the above.
    Control,
}

impl Role {
    /// The wire string for this role: `"textbox"`, `"button"`, or
    /// `"control"`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Textbox => "textbox",
            Self::Button => "button",
            Self::Control => "control",
        }
    }
}

/// One element a driver can find and act on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticNode {
    /// Unique within a snapshot. [`SemanticSnapshot::new`] enforces that.
    pub id: String,
    /// What the element is; written as the `role` string.
    pub role: Role,
    /// What a person would call this element. Omitted when there is nothing
    /// honest to say — an empty label is worse than none, because it reads as
    /// "this element has a blank name" rather than "the name is unknown".
    pub label: Option<String>,
    /// The renderable this node came from, as a stable numeric handle.
    pub element: u64,
    /// Whether the element has keyboard focus; `false` by default.
    pub focused: bool,
    /// Whether the element refuses input; `false` by default.
    pub disabled: bool,
}

impl SemanticNode {
    /// A node with the given identity, unfocused and enabled.
    #[must_use]
    pub fn new(id: impl Into<String>, role: Role, element: u64) -> Self {
        Self {
            id: id.into(),
            role,
            label: None,
            element,
            focused: false,
            disabled: false,
        }
    }

    /// Set the label; an empty string clears it to `None`.
    #[must_use]
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        let label = label.into();
        self.label = if label.is_empty() { None } else { Some(label) };
        self
    }

    /// Set whether the element has keyboard focus.
    #[must_use]
    pub const fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    /// Set whether the element refuses input.
    #[must_use]
    pub const fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

/// A complete answer to one snapshot request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SemanticSnapshot {
    nodes: Vec<SemanticNode>,
}

impl SemanticSnapshot {
    /// The format string every v1 payload carries.
    pub const FORMAT: &'static str = "termctrl-semantic-snapshot-v1";

    /// Build a snapshot, making the ids unique.
    ///
    /// Ids must be unique within a snapshot, and a renderable tree does not
    /// guarantee that — two buttons built from the same widget commonly share
    /// one. Rather than reject the snapshot or silently drop a node, a repeat
    /// gains a numeric suffix, and an empty id becomes `renderable-{element}`.
    /// Both rules match the reference adapter, so a driver written against one
    /// implementation sees the same ids from the other.
    #[must_use]
    pub fn new(nodes: impl IntoIterator<Item = SemanticNode>) -> Self {
        let mut seen: HashSet<String> = HashSet::new();
        let nodes = nodes
            .into_iter()
            .map(|mut node| {
                let preferred = if node.id.is_empty() {
                    format!("renderable-{}", node.element)
                } else {
                    node.id.clone()
                };
                let mut id = preferred.clone();
                let mut suffix = node.element;
                while seen.contains(&id) {
                    id = format!("{preferred}-{suffix}");
                    suffix = suffix.wrapping_add(1);
                }
                seen.insert(id.clone());
                node.id = id;
                node
            })
            .collect();
        Self { nodes }
    }

    /// An answer with nothing in it, which is a legitimate answer: an
    /// application that has no focusable or clickable elements yet reports
    /// none, and the driver treats that as "nothing to act on".
    #[must_use]
    pub fn empty() -> Self {
        Self { nodes: Vec::new() }
    }

    /// The nodes in the order given to [`new`](Self::new), with unique ids.
    #[must_use]
    pub fn nodes(&self) -> &[SemanticNode] {
        &self.nodes
    }

    /// Whether the snapshot has no nodes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Serialize to the wire format.
    pub fn write_json(&self, out: &mut JsonWriter) {
        out.begin_object();
        out.field_str("format", Self::FORMAT);
        out.key("nodes");
        out.begin_array();
        for node in &self.nodes {
            out.begin_object();
            out.field_str("id", &node.id);
            out.field_str("role", node.role.as_str());
            if let Some(label) = &node.label {
                out.field_str("label", label);
            }
            out.field_u64("element", node.element);
            out.field_bool("focused", node.focused);
            out.field_bool("disabled", node.disabled);
            out.end_object();
        }
        out.end_array();
        out.end_object();
    }

    /// The payload as a JSON string.
    #[must_use]
    pub fn to_json(&self) -> String {
        let mut out = JsonWriter::new();
        self.write_json(&mut out);
        out.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_snapshot_is_still_a_valid_payload() {
        // A driver must be able to tell "no interactive elements" from "the
        // application is not answering"; the empty payload is how.
        let json = SemanticSnapshot::empty().to_json();
        assert_eq!(
            json,
            r#"{"format":"termctrl-semantic-snapshot-v1","nodes":[]}"#
        );
    }

    #[test]
    fn a_node_serializes_every_required_field() {
        let snapshot = SemanticSnapshot::new([SemanticNode::new("save", Role::Button, 7)
            .with_label("Save")
            .focused(true)]);
        assert_eq!(
            snapshot.to_json(),
            r#"{"format":"termctrl-semantic-snapshot-v1","nodes":[{"id":"save","role":"button","label":"Save","element":7,"focused":true,"disabled":false}]}"#
        );
    }

    #[test]
    fn an_absent_label_is_omitted_rather_than_sent_empty() {
        // An empty string reads as "this element is called nothing", which is a
        // claim; omitting the key says only that we do not know.
        const EXPECTED_OMITTED: &str = r#"{"format":"termctrl-semantic-snapshot-v1","nodes":[{"id":"a","role":"control","element":1,"focused":false,"disabled":false}]}"#;
        const EXPECTED_LABELED: &str = r#"{"format":"termctrl-semantic-snapshot-v1","nodes":[{"id":"a","role":"control","label":"Action","element":1,"focused":false,"disabled":false}]}"#;

        let snapshot = SemanticSnapshot::new([SemanticNode::new("a", Role::Control, 1)]);
        let snapshot_json = snapshot.to_json();
        assert_eq!(snapshot.nodes()[0].label, None);
        assert_eq!(snapshot_json, EXPECTED_OMITTED);
        assert!(!snapshot_json.contains("label"));

        let blanked =
            SemanticSnapshot::new([SemanticNode::new("a", Role::Control, 1).with_label("")]);
        let blanked_json = blanked.to_json();
        assert_eq!(blanked.nodes()[0].label, None);
        assert_eq!(blanked_json, EXPECTED_OMITTED);
        assert!(!blanked_json.contains("label"));

        let labeled =
            SemanticSnapshot::new([SemanticNode::new("a", Role::Control, 1).with_label("Action")]);
        let labeled_json = labeled.to_json();
        assert_eq!(labeled.nodes()[0].label.as_deref(), Some("Action"));
        assert_eq!(labeled_json, EXPECTED_LABELED);
        assert_ne!(labeled_json, snapshot_json);
    }

    #[test]
    fn duplicate_ids_are_made_unique_instead_of_colliding() {
        // Ids must be unique per snapshot, and a widget used twice naturally
        // produces the same id. Dropping one node would hide a real element.
        let snapshot = SemanticSnapshot::new([
            SemanticNode::new("row", Role::Button, 3),
            SemanticNode::new("row", Role::Button, 4),
            SemanticNode::new("row", Role::Button, 5),
        ]);
        let ids: Vec<&str> = snapshot.nodes().iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids, ["row", "row-4", "row-5"]);
        assert_eq!(snapshot.nodes().len(), 3, "no node may be dropped");
    }

    #[test]
    fn an_empty_id_falls_back_to_the_element_handle() {
        let snapshot = SemanticSnapshot::new([SemanticNode::new("", Role::Control, 12)]);
        assert_eq!(snapshot.nodes()[0].id, "renderable-12");
    }

    #[test]
    fn labels_needing_escapes_stay_parseable() {
        let snapshot = SemanticSnapshot::new([
            SemanticNode::new("x", Role::Button, 1).with_label("say \"hi\"\n\tor don't")
        ]);
        let json = snapshot.to_json();
        assert!(
            json.contains(r#""label":"say \"hi\"\n\tor don't""#),
            "{json}"
        );
    }
}
