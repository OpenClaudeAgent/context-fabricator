//! Resolve method ranges and local delegation in pinned Java source.

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    path::Path,
};

use tree_sitter::Node;

use super::{Mention, word};
use crate::{application::SearchQuery, domain::java::parse_source};

const MAX_METHOD_BYTES: usize = 600;

pub(crate) struct MethodAnalysis {
    pub(crate) delegated: Option<DelegatedMethod>,
    pub(crate) selected: Option<(Range<u32>, bool)>,
}

pub(crate) struct DelegatedMethod {
    pub(crate) wrapper: Range<u32>,
    pub(crate) target: Range<u32>,
    pub(crate) implementation_lines: [(usize, usize); 2],
}

pub(crate) fn analyze(
    path: &str,
    text: &str,
    query: &SearchQuery,
    mention: &Mention<'_>,
    allow_class_local: bool,
) -> Option<MethodAnalysis> {
    let owner = Path::new(path).file_stem()?.to_str()?;
    let tree = parse_source(text)?;
    let body = declared_body(tree.root_node(), text, owner)?;
    let class_local = allow_class_local && !mention.qualified && distinctive_class(query, owner);
    let delegated =
        delegated_implementation(body, text, query.original(), mention).map(|(wrapper, target)| {
            let lines = |span: &Range<u32>| {
                let line = |offset: u32| {
                    text[..offset as usize]
                        .bytes()
                        .filter(|&b| b == b'\n')
                        .count()
                        + 1
                };
                (line(span.start), line(span.end))
            };
            DelegatedMethod {
                implementation_lines: [lines(&target), lines(&wrapper)],
                wrapper,
                target,
            }
        });
    let selected = selected_method(
        body,
        text,
        &mention.methods,
        class_local.then_some((query, owner)),
    )
    .and_then(|(span, class_local)| {
        Some((
            u32::try_from(span.start).ok()?..u32::try_from(span.end).ok()?,
            class_local,
        ))
    });
    Some(MethodAnalysis {
        delegated,
        selected,
    })
}

fn declared_body<'tree>(root: Node<'tree>, text: &str, owner: &str) -> Option<Node<'tree>> {
    let mut cursor = root.walk();
    let mut owners = root.named_children(&mut cursor).filter(|node| {
        matches!(
            node.kind(),
            "class_declaration" | "interface_declaration" | "record_declaration"
        ) && is_public(*node)
    });
    let node = owners.next()?;
    if owners.next().is_some() || node_name(node, text)? != owner {
        return None;
    }
    node.child_by_field_name("body")
}

/// Resolve a typed invocation through one directly returned, same-class call.
fn delegated_implementation(
    body: Node<'_>,
    text: &str,
    question: &str,
    mention: &Mention<'_>,
) -> Option<(Range<u32>, Range<u32>)> {
    if !mention.qualified {
        return None;
    }
    let name = *mention.methods.first()?;
    let (_, arguments) = question.split_once(&format!("{name}("))?;
    let (types, _) = arguments.split_once(')')?;
    let types: Vec<_> = types
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let mut cursor = body.walk();
    let declarations: Vec<_> = body
        .named_children(&mut cursor)
        .filter(|n| n.kind() == "method_declaration")
        .collect();
    let mut overloads = declarations.iter().copied().filter(|n| {
        node_name(*n, text) == Some(name)
            && bounded_public(*n)
            && n.child_by_field_name("parameters").is_some_and(|params| {
                let mut cursor = params.walk();
                params
                    .named_children(&mut cursor)
                    .map(|p| {
                        p.child_by_field_name("type")
                            .and_then(|t| text.get(t.byte_range()))
                    })
                    .eq(types.iter().copied().map(Some))
            })
    });
    let wrapper = overloads.next()?;
    if overloads.next().is_some() {
        return None;
    }
    let block = wrapper.child_by_field_name("body")?;
    let ret = block.named_child(u32::try_from(block.named_child_count().checked_sub(1)?).ok()?)?;
    let call = ret.named_child(0)?;
    if ret.kind() != "return_statement"
        || call.kind() != "method_invocation"
        || call
            .child_by_field_name("object")
            .is_some_and(|o| o.kind() != "this")
    {
        return None;
    }
    let callee = node_name(call, text)?;
    let arity = call.child_by_field_name("arguments")?.named_child_count();
    let mut targets = declarations.iter().copied().filter(|m| {
        node_name(*m, text) == Some(callee)
            && m.child_by_field_name("parameters")
                .is_some_and(|p| p.named_child_count() == arity)
    });
    let target = targets.next()?;
    if targets.next().is_some() || target == wrapper || target.byte_range().len() > 4096 {
        return None;
    }
    target.child_by_field_name("body")?;
    let span =
        |n: Node<'_>| Some(u32::try_from(n.start_byte()).ok()?..u32::try_from(n.end_byte()).ok()?);
    Some((span(wrapper)?, span(target)?))
}

fn selected_method(
    body: Node<'_>,
    text: &str,
    methods: &[&str],
    class_local: Option<(&SearchQuery, &str)>,
) -> Option<(Range<usize>, bool)> {
    let mut cursor = body.walk();
    let mut exact = body.named_children(&mut cursor).filter(|node| {
        node.kind() == "method_declaration"
            && node_name(*node, text).is_some_and(|name| methods.contains(&name))
    });
    if let Some(method) = exact.next() {
        return (exact.next().is_none() && bounded_public(method))
            .then(|| (method.byte_range(), false));
    }
    let (query, owner) = class_local?;
    ranked_class_method(body, text, query, owner).map(|span| (span, true))
}

fn bounded_public(method: Node<'_>) -> bool {
    is_public(method)
        && method.child_by_field_name("body").is_some()
        && method.byte_range().len() <= MAX_METHOD_BYTES
}

fn distinctive_class(query: &SearchQuery, owner: &str) -> bool {
    let quoted: Vec<_> = query.original().split('`').skip(1).collect();
    let literals: Vec<_> = quoted
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| pair[0])
        .collect();
    if quoted.len() % 2 != 0 || literals.iter().any(|&literal| literal != owner) {
        return false;
    }
    let compound = owner.bytes().skip(1).any(|b| b.is_ascii_uppercase())
        && owner.bytes().any(|b| b.is_ascii_lowercase());
    (literals.contains(&owner) || compound)
        && query
            .referenced_identifiers()
            .iter()
            .all(|value| *value == owner)
        && !query
            .original()
            .split(|c| !word(c))
            .filter(|part| !part.is_empty())
            .skip(1)
            .any(|part| part != owner && part.len() > 1 && part.as_bytes()[0].is_ascii_uppercase())
}

fn ranked_class_method(
    body: Node<'_>,
    text: &str,
    query: &SearchQuery,
    owner: &str,
) -> Option<Range<usize>> {
    let terms: BTreeSet<_> = query
        .terms()
        .iter()
        .map(|term| term.to_ascii_lowercase())
        .filter(|term| term.len() > 1 && !term.eq_ignore_ascii_case(owner))
        .collect();
    let mut cursor = body.walk();
    let mut best = None;
    let mut tied = false;
    for method in body
        .named_children(&mut cursor)
        .filter(|n| n.kind() == "method_declaration" && bounded_public(*n))
    {
        let extent = method.byte_range();
        let counts = matching_terms(text.get(extent.clone())?, &terms);
        if counts.len() < 2 {
            continue;
        }
        // Distinct matching terms matter first, then repeated, bounded use inside the method.
        let score = (
            counts.len(),
            counts.values().map(|n| (*n).min(3)).sum::<usize>(),
        );
        if best.as_ref().is_none_or(|(prior, _)| score > *prior) {
            best = Some((score, extent));
            tied = false;
        } else if best.as_ref().is_some_and(|(prior, _)| score == *prior) {
            tied = true;
        }
    }
    (!tied).then(|| best.map(|(_, extent)| extent)).flatten()
}

fn matching_terms(source: &str, terms: &BTreeSet<String>) -> BTreeMap<String, usize> {
    let mut matches = BTreeMap::new();
    let mut add = |part: &str| {
        let token = part.to_ascii_lowercase();
        if terms.contains(&token) {
            *matches.entry(token).or_default() += 1;
        }
    };
    for word in source
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
    {
        add(word);
        let mut start = 0;
        for (i, pair) in word.as_bytes().windows(2).enumerate() {
            if pair[0].is_ascii_lowercase() && pair[1].is_ascii_uppercase() {
                add(&word[start..=i]);
                start = i + 1;
            }
        }
        if start > 0 {
            add(&word[start..]);
        }
    }
    matches
}

#[cfg(test)]
fn declared_method(text: &str, owner: &str, methods: &[&str]) -> Option<Range<usize>> {
    let tree = parse_source(text)?;
    let body = declared_body(tree.root_node(), text, owner)?;
    selected_method(body, text, methods, None).map(|(span, _)| span)
}

fn node_name<'a>(node: Node<'_>, text: &'a str) -> Option<&'a str> {
    text.get(node.child_by_field_name("name")?.byte_range())
}

fn is_public(node: Node<'_>) -> bool {
    let mut cursor = node.walk();
    let Some(modifiers) = node
        .named_children(&mut cursor)
        .find(|n| n.kind() == "modifiers")
    else {
        return false;
    };
    let mut cursor = modifiers.walk();
    modifiers
        .children(&mut cursor)
        .any(|child| child.kind() == "public")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::java_reference::mention;

    #[test]
    fn typed_overload_follows_only_unambiguous_local_return_calls()
    -> Result<(), Box<dyn std::error::Error>> {
        let q = SearchQuery::parse("What does Parser.read(Stream) return?")?;
        let mention = mention(&q).ok_or("explicit method")?;
        for (call, extra, expected) in [
            ("helper(s)", "", true),
            ("this.helper(s)", "", true),
            ("other.helper(s)", "", false),
            ("helper(s)", "int helper(int x){return x;}", false),
        ] {
            let source = format!(
                "public class Parser {{\n public int read(int x){{return x;}}\n public int read(Stream s){{return {call};}}\n private int helper(Stream s){{return 1;}} {extra}\n }}"
            );
            let analysis =
                analyze("src/Parser.java", &source, &q, &mention, false).ok_or("valid class")?;
            assert_eq!(
                analysis.delegated.as_ref().map(|delegation| {
                    &source[delegation.target.start as usize..delegation.target.end as usize]
                }),
                expected.then_some("private int helper(Stream s){return 1;}")
            );
            assert_eq!(
                analysis
                    .delegated
                    .map(|delegation| delegation.implementation_lines),
                expected.then_some([(4, 4), (3, 3)])
            );
        }
        Ok(())
    }

    #[test]
    fn plain_named_class_and_member_keep_exact_case() -> Result<(), Box<dyn std::error::Error>> {
        let query = SearchQuery::parse("When does Option equals compare unrecognized values?")?;
        let selection = mention(&query).ok_or("plain type/member")?;
        assert!(selection.owners.contains(&"Option"));
        assert!(selection.methods.contains(&"equals"));
        for query in [
            "What does the README say about Option equals?",
            "How does Option equals work in src/other/Option.java?",
            "Compare Option.equals and Option.hashCode",
        ] {
            assert!(mention(&SearchQuery::parse(query)?).is_none());
        }
        let unit =
            "public class Option { public boolean equals(Object value) { return value == this; } }";
        let range = declared_method(unit, "Option", &selection.methods).ok_or("exact method")?;
        assert_eq!(
            &unit[range],
            "public boolean equals(Object value) { return value == this; }"
        );
        let overloaded = "public class Option {
           public boolean equals(Object value) { return value == this; }
           private boolean equals(String value) { return false; }
        }";
        assert!(declared_method(overloaded, "Option", &selection.methods).is_none());
        Ok(())
    }
    #[test]
    fn class_local_selection_declines_tied_or_ambiguous_declarations()
    -> Result<(), Box<dyn std::error::Error>> {
        let source = "public class WidgetState {
            public boolean once(Object value) { return value == null; }
            public boolean again(Object value) { return value == null; }
        }";
        let query = SearchQuery::parse("When WidgetState receives a null value, what happens?")?;
        let tree = parse_source(source).ok_or("fixture Java")?;
        let body = declared_body(tree.root_node(), source, "WidgetState").ok_or("class body")?;
        assert!(selected_method(body, source, &[], Some((&query, "WidgetState"))).is_none());
        assert!(
            selected_method(
                body,
                source,
                &["once", "again"],
                Some((&query, "WidgetState"))
            )
            .is_none()
        );
        Ok(())
    }
}
