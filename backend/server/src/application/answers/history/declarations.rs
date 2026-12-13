//! Verify inserted functions and locate their signatures and executable bodies.

use std::{collections::BTreeSet, ops::RangeInclusive};

use tree_sitter::{Language, Node, Parser, Tree};

use super::Anchor;
use crate::application::answers::rust_syntax::nodes;

pub(super) struct FunctionEvidence {
    pub(super) declaration: RangeInclusive<usize>,
    pub(super) function: RangeInclusive<usize>,
    pub(super) executable: BTreeSet<usize>,
    pub(super) panic_contract: Option<RangeInclusive<usize>>,
    pub(super) object_effects: Option<serde_json::Value>,
}

impl FunctionEvidence {
    fn from_node(node: Node<'_>, body: Node<'_>, row_offset: usize) -> Self {
        let start = node.start_position().row + row_offset;
        let end = body.end_position();
        let end = end.row + row_offset - usize::from(end.column == 0);
        let mut executable = BTreeSet::new();
        let is_block = matches!(body.kind(), "block" | "statement_block");
        let mut cursor = body.walk();
        let statements: Vec<_> = if is_block {
            body.named_children(&mut cursor).collect()
        } else {
            vec![body]
        };
        for statement in statements {
            // Python docstrings and other standalone string expressions do not establish behavior.
            if statement.kind() == "expression_statement"
                && statement.named_child_count() == 1
                && statement
                    .named_child(0)
                    .is_some_and(|child| matches!(child.kind(), "string" | "concatenated_string"))
            {
                continue;
            }
            for part in nodes(statement) {
                if !is_comment(part) {
                    executable.insert(part.start_position().row + row_offset);
                }
            }
        }
        Self {
            declaration: start
                ..=if body.kind() == "block" && node.kind() == "function_definition" {
                    // Python's block begins at its first statement. The colon ends the signature.
                    std::iter::successors(body.prev_sibling(), Node::prev_sibling)
                        .find(|sibling| !is_comment(*sibling))
                        .map_or(start, |colon| colon.start_position().row + row_offset)
                } else {
                    body.start_position().row + row_offset
                },
            function: start..=end,
            executable,
            panic_contract: None,
            object_effects: None,
        }
    }
}

fn is_comment(node: Node<'_>) -> bool {
    matches!(node.kind(), "comment" | "line_comment" | "block_comment")
}

#[derive(Clone, Copy)]
pub(super) enum LanguageKind {
    Python,
    TypeScript,
    Tsx,
}

impl LanguageKind {
    pub(super) fn for_path(path: &str) -> Option<Self> {
        match std::path::Path::new(path).extension()?.to_str()? {
            "py" => Some(Self::Python),
            "ts" | "mts" | "cts" => Some(Self::TypeScript),
            "tsx" => Some(Self::Tsx),
            _ => None,
        }
    }

    pub(super) fn parse(self, source: &str) -> Option<Tree> {
        let language: Language = match self {
            Self::Python => tree_sitter_python::LANGUAGE.into(),
            Self::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Self::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
        };
        let mut parser = Parser::new();
        parser.set_language(&language).ok()?;
        let tree = parser.parse(source, None)?;
        let root = tree.root_node();
        (!root.has_error() && root.descendant_count() <= 65_536).then_some(tree)
    }

    pub(super) fn name(self, node: Node<'_>) -> Option<Node<'_>> {
        match (self, node.kind()) {
            (Self::Python, "function_definition")
            | (
                Self::TypeScript | Self::Tsx,
                "function_declaration" | "generator_function_declaration" | "method_definition",
            ) => {}
            (Self::TypeScript | Self::Tsx, "variable_declarator") => {
                let value = node.child_by_field_name("value")?;
                if !matches!(
                    value.kind(),
                    "arrow_function" | "function_expression" | "generator_function"
                ) {
                    return None;
                }
            }
            _ => return None,
        }
        let name = node.child_by_field_name("name")?;
        matches!(name.kind(), "identifier" | "property_identifier").then_some(name)
    }

    fn matching_name<'tree>(
        self,
        node: Node<'tree>,
        source: &str,
        symbol: &str,
    ) -> Option<Node<'tree>> {
        self.name(node)
            .filter(|name| source.get(name.byte_range()) == Some(symbol))
    }

    pub(super) fn inserted_function(
        self,
        before: Option<&str>,
        after: &str,
        anchor: &Anchor,
        symbol: &str,
    ) -> Option<FunctionEvidence> {
        if let Some(before) = before {
            let tree = self.parse(before)?;
            if nodes(tree.root_node())
                .into_iter()
                .any(|node| self.matching_name(node, before, symbol).is_some())
            {
                return None;
            }
        }
        let tree = self.parse(after)?;
        let mut declarations = nodes(tree.root_node()).into_iter().filter_map(|node| {
            self.matching_name(node, after, symbol)
                .map(|name| (node, name))
        });
        let (declaration, _) = declarations.next()?;
        if declarations.next().is_some()
            || declaration.start_byte() < anchor.start_byte
            || declaration.end_byte() > anchor.end_byte
        {
            return None;
        }
        let callable = if declaration.kind() == "variable_declarator" {
            declaration.child_by_field_name("value")?
        } else {
            declaration
        };
        let body = callable.child_by_field_name("body")?;
        let mut evidence = FunctionEvidence::from_node(declaration, body, 1);
        if matches!(self, Self::TypeScript | Self::Tsx) {
            evidence.object_effects = super::object_effects::summarize(callable, body, after);
        }
        Some(evidence)
    }
}

pub(super) fn rust_function(anchor: &Anchor, symbol: &str) -> Option<FunctionEvidence> {
    use crate::application::answers::rust_syntax::{is_rust, parse};
    if !is_rust(&anchor.path) {
        return None;
    }
    let tree = parse(&anchor.text)?;
    let mut declarations = nodes(tree.root_node()).into_iter().filter(|node| {
        node.kind() == "function_item"
            && !node.has_error()
            && node
                .child_by_field_name("name")
                .is_some_and(|name| anchor.text.get(name.byte_range()) == Some(symbol))
    });
    let declaration = declarations.next()?;
    if declarations.next().is_some() {
        return None;
    }
    let body = declaration.child_by_field_name("body")?;
    let mut evidence = FunctionEvidence::from_node(declaration, body, anchor.start_line);
    evidence.panic_contract =
        panic_contract(&anchor.text[..declaration.start_byte()], anchor.start_line);
    Some(evidence)
}

/// Only the contiguous outer rustdoc of this declaration owns its contract.
fn panic_contract(prefix: &str, first_line: usize) -> Option<RangeInclusive<usize>> {
    let mut comments = Vec::new();
    for (i, line) in prefix.trim_end_matches([' ', '\t']).lines().enumerate() {
        if let Some(doc) = line
            .trim_start()
            .strip_prefix("///")
            .filter(|s| !s.starts_with('/'))
        {
            comments.push((first_line + i, doc.trim()));
        } else {
            comments.clear();
        }
    }
    let mut section = false;
    let mut fence = false;
    let mut span = None;
    for (number, doc) in comments {
        if doc.starts_with("```") || doc.starts_with("~~~") {
            fence = !fence;
            continue;
        }
        if fence {
            continue;
        }
        if doc.starts_with('#') {
            if section {
                break;
            }
            section = doc.eq_ignore_ascii_case("# Panics");
        } else if section && !doc.is_empty() {
            let start = *span.get_or_insert(number..=number).start();
            span = Some(start..=number);
        }
    }
    span
}

#[cfg(test)]
mod contract_tests {
    use super::panic_contract;
    #[test]
    fn contract_belongs_to_the_documented_declaration() {
        let docs = "    /// # Panics\n    ///\n    /// Panics on empty input.\n    /// # Examples\n    /// example\n    ";
        assert_eq!(panic_contract(docs, 10), Some(12..=12));
        assert_eq!(
            panic_contract(&format!("{docs}fn prior() {{}}\n    "), 10),
            None
        );
        assert_eq!(
            panic_contract("/// ```\n/// # Panics\n/// example\n/// ```\n", 10),
            None
        );
    }
}
