//! The QML sources as the tests read them: each file parsed with the QML grammar (`tree-sitter-qmljs`) and asked about by its
//! syntax. A comment, a string or a nested block is what the grammar says it is, so the tests don't guess at quotes and
//! braces by scanning characters (RV-0811). Test code only.

use tree_sitter::{Node, Parser, Tree};

/// The desktop's crates, relative to this one, whose sources and QML the tests scan: the window's QML is spread over
/// them. A crate with no `qml` (or no `src` or `cpp`) folder is skipped by the scan that reads it.
pub(crate) const DESKTOP_CRATES: &[&str] = &[
    "../desktop",
    "../desktop-core",
    "../desktop-gallery",
    "../desktop-library",
    "../desktop-media",
    "../desktop-search",
    "../desktop-shared",
];

/// A QML source, parsed.
pub(crate) struct Qml<'a> {
    text: &'a str,
    tree: Tree,
}

/// An object of one of the text kinds (`Label`, `Text`, `TextArea`): its line, its `text` binding's source (`None` when it
/// has none), and whether it sets a `textFormat`.
pub(crate) struct TextObject {
    pub(crate) line: usize,
    pub(crate) text: Option<String>,
    pub(crate) text_format: bool,
}

impl<'a> Qml<'a> {
    /// The source `text`, parsed. A source the grammar cannot parse at all is a bug in the test's input, so it panics.
    pub(crate) fn parse(text: &'a str) -> Qml<'a> {
        let mut parser = Parser::new();
        parser.set_language(&tree_sitter_qmljs::LANGUAGE.into()).expect("the QML grammar loads");
        let tree = parser.parse(text, None).expect("the QML source parses");
        Qml { text, tree }
    }

    fn source(&self, node: Node<'_>) -> &'a str {
        node.utf8_text(self.text.as_bytes()).expect("a node of a UTF-8 source is UTF-8")
    }

    /// The string literals, each with its line (1-based) and its contents without the quotes, in order. A comment is not
    /// a string.
    pub(crate) fn strings(&self) -> Vec<(usize, &'a str)> {
        let mut out = Vec::new();
        self.visit(self.tree.root_node(), &mut |node| {
            if node.kind() == "string" {
                let text = self.source(node);
                out.push((node.start_position().row + 1, text.get(1..text.len() - 1).unwrap_or_default()));
            }
        });
        out
    }

    /// The calls of `callee` (a dotted name such as `words.text`), each with its first argument's contents when that is a
    /// string literal, in order.
    pub(crate) fn calls(&self, callee: &str) -> Vec<Option<&'a str>> {
        let mut out = Vec::new();
        self.visit(self.tree.root_node(), &mut |node| {
            if node.kind() != "call_expression" {
                return;
            }
            let Some(function) = node.child_by_field_name("function") else { return };
            if self.source(function) != callee {
                return;
            }
            let first = node.child_by_field_name("arguments").and_then(|args| args.named_child(0));
            out.push(first.filter(|arg| arg.kind() == "string").map(|arg| {
                let text = self.source(arg);
                text.get(1..text.len() - 1).unwrap_or_default()
            }));
        });
        out
    }

    /// The member names of the enum `name` (`enum <name> { A, B = 1, … }`), in order; `None` when the source has no such
    /// enum.
    pub(crate) fn enum_members(&self, name: &str) -> Option<Vec<&'a str>> {
        let mut found = None;
        self.visit(self.tree.root_node(), &mut |node| {
            if found.is_some() || node.kind() != "enum_declaration" {
                return;
            }
            let named = node.child_by_field_name("name").map(|n| self.source(n));
            if named != Some(name) {
                return;
            }
            let Some(body) = node.child_by_field_name("body") else { return };
            let mut members = Vec::new();
            let mut cursor = body.walk();
            for member in body.named_children(&mut cursor) {
                let member_name = match member.kind() {
                    "enum_assignment" => member.child_by_field_name("name"),
                    _ => Some(member),
                };
                if let Some(member_name) = member_name {
                    members.push(self.source(member_name));
                }
            }
            found = Some(members);
        });
        found
    }

    /// The objects whose type is one of `kinds`, each with its `text` and `textFormat` bindings. A binding in a nested
    /// object (`ToolTip.text`) or in a comment is not one of its bindings.
    pub(crate) fn text_objects(&self, kinds: &[&str]) -> Vec<TextObject> {
        let mut out = Vec::new();
        self.visit(self.tree.root_node(), &mut |node| {
            if node.kind() != "ui_object_definition" {
                return;
            }
            let Some(type_name) = node.child_by_field_name("type_name") else { return };
            if !kinds.contains(&self.source(type_name)) {
                return;
            }
            let mut object = TextObject { line: node.start_position().row + 1, text: None, text_format: false };
            let Some(initializer) = node.child_by_field_name("initializer") else { return };
            let mut cursor = initializer.walk();
            for member in initializer.named_children(&mut cursor) {
                if member.kind() != "ui_binding" {
                    continue;
                }
                let name = member.child_by_field_name("name").map(|n| self.source(n));
                match name {
                    Some("text") => {
                        object.text = member.child_by_field_name("value").map(|v| self.source(v).trim().to_string());
                    }
                    Some("textFormat") => object.text_format = true,
                    _ => {}
                }
            }
            out.push(object);
        });
        out
    }

    /// Every object's type name and line: a `Label { .. }` and the object of an inline component (`component Chip: Button`,
    /// whose object definition is the component's own).
    pub(crate) fn object_types(&self) -> Vec<(usize, &'a str)> {
        let mut out = Vec::new();
        self.visit(self.tree.root_node(), &mut |node| {
            if node.kind() != "ui_object_definition" {
                return;
            }
            if let Some(type_name) = node.child_by_field_name("type_name") {
                out.push((node.start_position().row + 1, self.source(type_name)));
            }
        });
        out
    }

    /// Calls `f` on every node of the tree, parents first, in order.
    fn visit(&self, node: Node<'_>, f: &mut impl FnMut(Node<'_>)) {
        f(node);
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            self.visit(child, f);
        }
    }
}
