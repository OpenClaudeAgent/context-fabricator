//! Promote retrieved passages that overlap an explicitly named Python function.
use std::collections::HashMap;
use std::ops::Range;

use tree_sitter::Parser;

use super::{AnswerError, EvidenceStore, Excerpt, SearchQuery};

fn is_python(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("py"))
}

pub(super) fn prioritize(
    store: &dyn EvidenceStore,
    query: &SearchQuery,
    excerpts: &mut [Excerpt],
) -> Result<(), AnswerError> {
    let identifiers = query.referenced_identifiers();
    let [name] = identifiers.as_slice() else {
        return Ok(());
    };
    if query.scope().is_none() || query.referenced_files().next().is_some() {
        return Ok(());
    }

    let mut spans = HashMap::new();
    for excerpt in excerpts.iter() {
        let Some(loc) = &excerpt.evidence.location else {
            continue;
        };
        if excerpt.evidence.kind != "current" || !is_python(&loc.path) {
            continue;
        }
        if let std::collections::hash_map::Entry::Vacant(entry) = spans.entry(loc.blob.clone()) {
            let span = store
                .current_document(excerpt, query.scope())?
                .and_then(|source| {
                    source
                        .contains(name)
                        .then(|| definition(&source, name))
                        .flatten()
                });
            entry.insert(span);
        }
    }

    excerpts.sort_by_key(|excerpt| {
        let overlaps = excerpt.evidence.location.as_ref().is_some_and(|loc| {
            spans
                .get(&loc.blob)
                .and_then(Option::as_ref)
                .is_some_and(|span| {
                    (loc.start_byte as usize) < span.end && (loc.end_byte as usize) > span.start
                })
        });
        !overlaps
    });
    Ok(())
}

fn definition(source: &str, name: &str) -> Option<Range<usize>> {
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_python::LANGUAGE.into())
        .ok()?;
    let tree = parser.parse(source, None)?;
    let root = tree.root_node();
    if root.has_error() || root.descendant_count() > 65_536 {
        return None;
    }
    let mut matches = super::rust_syntax::nodes(root).into_iter().filter(|node| {
        node.kind() == "function_definition"
            && node
                .child_by_field_name("name")
                .is_some_and(|n| source.get(n.byte_range()) == Some(name))
    });
    let node = matches.next()?;
    matches.next().is_none().then_some(node.byte_range())
}

#[cfg(test)]
mod tests {
    use super::definition;

    #[test]
    fn only_an_unambiguous_definition_owns_its_body() {
        let source = "note = 'def convert_value(x):'\nasync def convert_value(x):\n    return process(x)\nconvert_value(1)\n";
        assert_eq!(
            definition(source, "convert_value").map(|span| &source[span]),
            Some("async def convert_value(x):\n    return process(x)")
        );
        assert!(definition(source, "process").is_none());
        assert!(
            definition(
                &format!("{source}\ndef convert_value(x): pass"),
                "convert_value"
            )
            .is_none()
        );
    }
}
