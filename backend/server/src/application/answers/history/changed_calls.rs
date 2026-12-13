//! Attach changed return statements alongside declarations for named function comparisons.
use std::ops::RangeInclusive;

use tree_sitter::Node;

use super::super::rust_syntax::nodes;
use super::declarations::LanguageKind;
use super::verification::{Origin, anchor_range_citation, matches_pair};
use super::{Anchor, AnswerError, Citation, HistoryStore, Pair, SearchQuery, Selection, Side};

pub(super) fn cite(
    history: &dyn HistoryStore,
    selection: Selection<'_>,
    pair: &Pair,
    query: &SearchQuery,
    citations: &mut Vec<Citation>,
) -> Result<(), AnswerError> {
    let Some(language) = LanguageKind::for_path(&pair.after.path) else {
        return Ok(());
    };
    if pair.before.path != pair.after.path {
        return Ok(());
    }
    let Some(current) = history.reopen_sources(selection, &pair.parent, pair.key)? else {
        return Ok(());
    };
    if !matches_pair(&current, pair) {
        return Ok(());
    }
    let Some(sources) = current.sources else {
        return Ok(());
    };
    let Some(evidence) = sources
        .before
        .as_deref()
        .and_then(|before| compare(language, before, &sources.after, pair, query.original()))
    else {
        return Ok(());
    };
    let origin = Origin {
        repository: &pair.repository,
        parent: &pair.parent,
        key: pair.key,
    };
    for (side, anchor, ranges) in [
        (Side::Before, &pair.before, evidence.before),
        (Side::After, &pair.after, evidence.after),
    ] {
        for range in ranges {
            if citations.len() < super::super::MAX_SOURCES
                && let Some(citation) =
                    anchor_range_citation(selection, origin, side, anchor, range, current.retained)
                && !citations
                    .iter()
                    .any(|prior| prior.line_url == citation.line_url)
            {
                citations.push(citation);
            }
        }
    }
    Ok(())
}

struct Evidence {
    before: Vec<RangeInclusive<usize>>,
    after: Vec<RangeInclusive<usize>>,
}

fn compare(
    language: LanguageKind,
    before: &str,
    after: &str,
    pair: &Pair,
    question: &str,
) -> Option<Evidence> {
    let old_tree = language.parse(before)?;
    let new_tree = language.parse(after)?;
    let old = named_function(
        language,
        old_tree.root_node(),
        before,
        &pair.before,
        question,
    )?;
    let new = named_function(language, new_tree.root_node(), after, &pair.after, question)?;
    if old.0 != new.0 {
        return None;
    }
    let old_return = changed_return(old.1, &pair.before)?;
    let new_return = changed_return(new.1, &pair.after)?;
    if (!has_call(old_return) && !has_call(new_return))
        || tokens(old_return, before)? == tokens(new_return, after)?
    {
        return None;
    }
    let mut evidence = Evidence {
        before: vec![lines(old_return)],
        after: vec![lines(new_return)],
    };
    if let (Some(old_type), Some(new_type)) = (
        old.1.child_by_field_name("return_type"),
        new.1.child_by_field_name("return_type"),
    ) && tokens(old_type, before)? != tokens(new_type, after)?
        && in_hunk(old_type, &pair.before)
        && in_hunk(new_type, &pair.after)
    {
        evidence.before.push(lines(old_type));
        evidence.after.push(lines(new_type));
    }
    Some(evidence)
}

fn named_function<'a, 'tree>(
    language: LanguageKind,
    root: Node<'tree>,
    source: &'a str,
    anchor: &Anchor,
    question: &str,
) -> Option<(&'a str, Node<'tree>)> {
    let mut matches = nodes(root).into_iter().filter_map(|node| {
        let name = source.get(language.name(node)?.byte_range())?;
        if !question
            .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '$')
            .any(|word| word == name)
        {
            return None;
        }
        let callable = if node.kind() == "variable_declarator" {
            node.child_by_field_name("value")?
        } else {
            node
        };
        let body = callable.child_by_field_name("body")?;
        (body.start_byte() < anchor.end_byte && body.end_byte() > anchor.start_byte)
            .then_some((name, callable))
    });
    let target = matches.next()?;
    matches.next().is_none().then_some(target)
}

fn changed_return<'tree>(function: Node<'tree>, anchor: &Anchor) -> Option<Node<'tree>> {
    let body = function.child_by_field_name("body")?;
    let mut cursor = body.walk();
    let mut returns = body
        .named_children(&mut cursor)
        .filter(|node| node.kind() == "return_statement" && in_hunk(*node, anchor));
    let statement = returns.next()?;
    returns.next().is_none().then_some(statement)
}

fn has_call(statement: Node<'_>) -> bool {
    nodes(statement)
        .iter()
        .any(|part| matches!(part.kind(), "call_expression" | "call"))
}

fn in_hunk(node: Node<'_>, anchor: &Anchor) -> bool {
    node.start_byte() >= anchor.start_byte && node.end_byte() <= anchor.end_byte
}

fn lines(node: Node<'_>) -> RangeInclusive<usize> {
    let end = node.end_position();
    node.start_position().row + 1..=end.row + usize::from(end.column != 0)
}

fn tokens<'a>(node: Node<'_>, source: &'a str) -> Option<Vec<&'a str>> {
    // Traverse unnamed children too, so that changes to return operators count.
    let mut stack = vec![node];
    let mut tokens = Vec::new();
    while let Some(part) = stack.pop() {
        if part.kind() == "comment" {
            continue;
        }
        if part.child_count() == 0 {
            tokens.push(source.get(part.byte_range())?);
        } else {
            let mut cursor = part.walk();
            let mut children = part.children(&mut cursor).collect::<Vec<_>>();
            stack.extend(children.drain(..).rev());
        }
    }
    Some(tokens)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::answers::history::HunkKey;

    fn anchor(source: &str, first_line: usize, last_line: usize) -> Anchor {
        let mut lines = source.split_inclusive('\n');
        let start_byte = lines.by_ref().take(first_line - 1).map(str::len).sum();
        let length: usize = lines.take(last_line - first_line + 1).map(str::len).sum();
        let end_byte = start_byte + length;
        Anchor {
            path: "src/results.ts".into(),
            blob: String::new(),
            start_byte,
            end_byte,
            start_line: first_line,
            end_line: last_line,
            text: source[start_byte..end_byte].into(),
        }
    }

    fn evidence(before: &str, after: &str, question: &str, last_line: usize) -> Option<Evidence> {
        let pair = Pair {
            key: HunkKey { change: 0, hunk: 0 },
            repository: "owner/project".into(),
            parent: String::new(),
            before: anchor(before, 1, last_line),
            after: anchor(after, 1, last_line),
        };
        compare(LanguageKind::TypeScript, before, after, &pair, question)
    }

    #[test]
    fn finds_both_return_statements_and_changed_types_in_the_selected_hunk()
    -> Result<(), Box<dyn std::error::Error>> {
        let before = "function accepts(x: unknown): x is Alpha {\n return isAlpha(x);\n}\n";
        let after = "function accepts(x: unknown): x is Alpha | Beta {\n return isAlpha(x) || isBeta(x);\n}\n";
        let found = evidence(before, after, "How did `accepts` change?", 2)
            .ok_or("expected changed call evidence")?;
        assert_eq!(found.before, [2..=2, 1..=1]);
        assert_eq!(found.after, [2..=2, 1..=1]);
        assert!(evidence(before, after, "How did accepts change?", 1).is_none());
        assert!(evidence(before, after, "How did isBeta change?", 2).is_none());
        Ok(())
    }

    #[test]
    fn ignores_type_only_changes_and_comments() {
        let before = "function accepts(x: unknown): x is Alpha {\n return isAlpha(x);\n}\n";
        let after = "function accepts(x: unknown): x is Alpha | Beta {\n return /* isBeta(x) */ isAlpha(x);\n}\n";
        assert!(evidence(before, after, "How did accepts change?", 2).is_none());
    }

    #[test]
    fn accepts_call_addition_and_removal_and_ignores_literal_only_changes()
    -> Result<(), Box<dyn std::error::Error>> {
        let before = "function accepts() {\n return true;\n}\n";
        let after = "function accepts() {\n return check();\n}\n";
        for (old, new) in [(before, after), (after, before)] {
            let found = evidence(old, new, "How did accepts change?", 2)
                .ok_or("expected changed call evidence")?;
            assert_eq!(found.before, std::slice::from_ref(&(2..=2)));
            assert_eq!(found.after, std::slice::from_ref(&(2..=2)));
        }
        let after = "function accepts() {\n return false;\n}\n";
        assert!(evidence(before, after, "How did accepts change?", 2).is_none());
        Ok(())
    }

    #[test]
    fn recognizes_changed_operators_and_requires_an_unambiguous_return()
    -> Result<(), Box<dyn std::error::Error>> {
        let before = "function accepts(x: unknown) {\n return first(x) && second(x);\n}\n";
        let after = "function accepts(x: unknown) {\n return first(x) || second(x);\n}\n";
        let found = evidence(before, after, "How did accepts change?", 2)
            .ok_or("expected changed call evidence")?;
        assert_eq!(found.before, std::slice::from_ref(&(2..=2)));
        assert_eq!(found.after, std::slice::from_ref(&(2..=2)));
        let before = "function accepts(x: unknown) {\n return first(x) && second(x);\n return other(x);\n}\n";
        let after = "function accepts(x: unknown) {\n return first(x) || second(x);\n return other(x);\n}\n";
        assert!(evidence(before, after, "How did accepts change?", 3).is_none());
        Ok(())
    }
}
