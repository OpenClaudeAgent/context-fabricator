//! Trace small straight-line TypeScript object transformations from a verified declaration.

use std::collections::BTreeSet;

use serde_json::{Value, json};
use tree_sitter::Node;

pub(super) fn summarize(callable: Node<'_>, body: Node<'_>, source: &str) -> Option<Value> {
    if body.kind() != "statement_block" {
        return None;
    }
    let parameters = children(callable.child_by_field_name("parameters")?);
    let [parameter] = parameters.as_slice() else {
        return None;
    };
    if parameter.child_by_field_name("value").is_some()
        || parameter.child_by_field_name("decorator").is_some()
    {
        return None;
    }
    let input = parameter
        .child_by_field_name("pattern")
        .or_else(|| parameter.child_by_field_name("name"))?;
    if input.kind() != "identifier" {
        return None;
    }
    let input = source.get(input.byte_range())?;
    let statements = children(body);
    let [binding, writes @ .., returned] = statements.as_slice() else {
        return None;
    };
    if binding.kind() != "lexical_declaration"
        || binding.child_by_field_name("kind")?.kind() != "const"
        || returned.kind() != "return_statement"
        || writes.is_empty()
    {
        return None;
    }
    let local = only_child(*binding)?;
    let name = local.child_by_field_name("name")?;
    if name.kind() != "identifier" {
        return None;
    }
    let local_name = source.get(name.byte_range())?;
    let value = local.child_by_field_name("value")?;
    let copied = if value.kind() == "object" {
        let spread = only_child(value)?;
        if spread.kind() != "spread_element" || !identifies(only_child(spread)?, source, input) {
            return None;
        }
        true
    } else if identifies(value, source, input) {
        false
    } else {
        return None;
    };
    let result = only_child(*returned)?;
    let result = if result.kind() == "as_expression" {
        result.named_child(0)?
    } else {
        result
    };
    if !identifies(result, source, local_name) {
        return None;
    }

    let mut overwritten_fields = BTreeSet::new();
    let mut targets = Vec::new();
    let mut directly_writes_input = false;
    let mut writes_through_copy = false;
    for write in writes {
        if write.kind() != "expression_statement" {
            return None;
        }
        let (target, property, nested) = write_target(only_child(*write)?, source)?;
        let on_input = target == input || target == local_name && !copied;
        if !on_input && target != local_name {
            return None;
        }
        // Replacing a top-level field can break sharing before a nested write.
        if nested
            && (overwritten_fields.contains(&Some(property)) || overwritten_fields.contains(&None))
        {
            return None;
        }
        if !nested {
            overwritten_fields.insert((!property.is_empty()).then_some(property));
        }
        let destination = if on_input {
            directly_writes_input = true;
            "original input"
        } else if nested {
            writes_through_copy = true;
            "nested object reached through the shallow copy"
        } else {
            "copy only"
        };
        targets.push(json!({"line": write.start_position().row + 1, "target": destination}));
    }
    let writes_to_original = match (directly_writes_input, writes_through_copy) {
        (true, _) => "direct write to original",
        (false, true) => "nested write can affect original through shared references",
        (false, false) => "writes only to the copy",
    };
    Some(json!({
        "returnedObject": if copied { "shallow copy" } else { "original input" },
        "writes": targets,
        "effectOnOriginal": writes_to_original,
    }))
}

fn write_target<'s>(expression: Node<'_>, source: &'s str) -> Option<(&'s str, &'s str, bool)> {
    match expression.kind() {
        "assignment_expression" => {
            if !literal(expression.child_by_field_name("right")?) {
                return None;
            }
            let (object, field) = member(expression.child_by_field_name("left")?)?;
            let (target, property, nested) = if object.kind() == "member_expression" {
                let (base, property) = member(object)?;
                (base, property, true)
            } else {
                (object, field, false)
            };
            (target.kind() == "identifier").then_some((
                source.get(target.byte_range())?,
                source.get(property.byte_range())?,
                nested,
            ))
        }
        "call_expression" => {
            let function = expression.child_by_field_name("function")?;
            if source.get(function.byte_range())? != "Object.defineProperty" {
                return None;
            }
            let args = children(expression.child_by_field_name("arguments")?);
            let [target, property, descriptor] = args.as_slice() else {
                return None;
            };
            if target.kind() != "identifier"
                || !matches!(property.kind(), "identifier" | "string")
                || descriptor.kind() != "object"
                || !children(*descriptor).into_iter().all(|item| {
                    item.kind() == "pair"
                        && item.child_by_field_name("key").is_some_and(|key| {
                            matches!(key.kind(), "property_identifier" | "string")
                        })
                        && item.child_by_field_name("value").is_some_and(literal)
                })
            {
                return None;
            }
            Some((source.get(target.byte_range())?, "", false))
        }
        _ => None,
    }
}

fn member(node: Node<'_>) -> Option<(Node<'_>, Node<'_>)> {
    if node.kind() != "member_expression" || node.child_by_field_name("optional_chain").is_some() {
        return None;
    }
    let property = node.child_by_field_name("property")?;
    (property.kind() == "property_identifier")
        .then_some((node.child_by_field_name("object")?, property))
}

fn identifies(node: Node<'_>, source: &str, name: &str) -> bool {
    node.kind() == "identifier" && source.get(node.byte_range()) == Some(name)
}

fn literal(node: Node<'_>) -> bool {
    matches!(node.kind(), "number" | "string" | "true" | "false" | "null")
}

fn children(node: Node<'_>) -> Vec<Node<'_>> {
    node.named_children(&mut node.walk())
        .filter(|child| child.kind() != "comment")
        .collect()
}

fn only_child(node: Node<'_>) -> Option<Node<'_>> {
    let children = children(node);
    let [child] = children.as_slice() else {
        return None;
    };
    Some(*child)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::answers::rust_syntax::nodes;

    #[test]
    fn distinguishes_copy_writes_from_input_writes() -> Result<(), Box<dyn std::error::Error>> {
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into())?;
        for (initializer, writes, expected) in [
            (
                "{...input}",
                "Object.defineProperty(result, marker, {value: true, enumerable: false});",
                Some("writes only to the copy"),
            ),
            (
                "{...input}",
                "result.label = 'ready'; input.flags = true;",
                Some("direct write to original"),
            ),
            (
                "input",
                "result.label = 'ready';",
                Some("direct write to original"),
            ),
            (
                "{...input}",
                "result.flags.ready = true;",
                Some("nested write can affect original through shared references"),
            ),
            ("{...input}", "opaque(result, input);", None),
            (
                "{...input}",
                "Object.defineProperty(result, marker, {value: true}); result.flags.ready = true;",
                None,
            ),
        ] {
            let source = format!(
                "function decorate(input) {{ const result = {initializer}; {writes} return result; }}"
            );
            let tree = parser.parse(&source, None).ok_or("fixture syntax")?;
            let callable = nodes(tree.root_node())
                .into_iter()
                .find(|node| node.kind() == "function_declaration")
                .ok_or("fixture declaration")?;
            let body = callable.child_by_field_name("body").ok_or("fixture body")?;
            let effects = summarize(callable, body, &source);
            assert_eq!(
                effects
                    .as_ref()
                    .and_then(|effect| effect["effectOnOriginal"].as_str()),
                expected,
                "{source}"
            );
        }
        Ok(())
    }
}
