//! Look for an implementation before truncating a scoped ranking. These are
//! lexical hints only. The snippets remain original, independently citable hits.
use std::collections::BTreeSet;

use super::{AnswerError, EvidenceStore, Excerpt, SearchQuery, ranking, selection};
use crate::domain::declarations::{callable, supports_declaration_scan};

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|ch: char| ch != '_' && !ch.is_alphanumeric())
        .filter(|word| word.chars().count() >= 3)
}

pub(super) fn named(question: &str, name: &str, first: bool) -> bool {
    // A bare declaration cannot identify the owner of a qualified method.
    // Only extend such a hit if the original search already ranked it first.
    question
        .split(|c: char| !c.is_alphanumeric() && !matches!(c, '_' | '.' | ':'))
        .filter(|s| !s.is_empty())
        .enumerate()
        .any(|(i, word)| {
            let word = word.trim_end_matches(['.', ':']);
            if word.contains(['.', ':']) {
                return first && word.rsplit(['.', ':']).next() == Some(name);
            }
            word == name
                && (name.contains('_')
                    || name.chars().skip(1).any(char::is_uppercase)
                    || (i != 0 && name.starts_with(char::is_uppercase))
                    || question.contains(&format!("`{name}`"))
                    || question
                        .split_once(&format!("{name}("))
                        .is_some_and(|(prefix, _)| {
                            prefix.is_empty() || prefix.ends_with(char::is_whitespace)
                        }))
        })
}

fn overlap<'a>(tokens: impl Iterator<Item = &'a str>, terms: &BTreeSet<String>) -> usize {
    tokens
        .map(str::to_lowercase)
        .filter(|word| terms.contains(word))
        .collect::<BTreeSet<_>>()
        .len()
}

// Match natural language terms against the components of compound identifiers.
fn components(mut word: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        if word.is_empty() {
            return None;
        }
        let end = word
            .as_bytes()
            .windows(2)
            .position(|pair| pair[0].is_ascii_lowercase() && pair[1].is_ascii_uppercase())
            .map_or(word.len(), |offset| offset + 1);
        let (part, rest) = word.split_at(end);
        word = rest;
        Some(part)
    })
}

#[derive(PartialEq, Eq, PartialOrd, Ord, Clone, Copy)]
enum Match {
    Cooccurrence(usize, usize),
    Declaration(usize),
}

fn signal(text: &str, query: &SearchQuery, terms: &BTreeSet<String>, first: bool) -> Option<Match> {
    let mut lines = text.lines();
    let mut best = None;
    while let Some(line) = lines.next() {
        let trimmed = line.trim_start();
        if !line.contains('(') || trimmed.starts_with(['/', '#', '*']) {
            continue;
        }
        if let Some(name) = callable(line)
            && named(query.original(), name, first)
        {
            // Stop at the end of the indented body so a different function in
            // the same chunk cannot win the tie between two declarations.
            let indent = line.len() - trimmed.len();
            let body = lines
                .clone()
                .take_while(|s| s.trim().is_empty() || s.len() - s.trim_start().len() > indent);
            let count = overlap(std::iter::once(line).chain(body).flat_map(words), terms);
            best = best.max(Some(Match::Declaration(count)));
        }
        // A call with several different query terms can support an answer
        // even when the user does not know the symbol name.
        let count = overlap(words(line).flat_map(components), terms);
        if count >= 3 {
            // Prefer identifiers in the call over incidental words in its arguments.
            let callee = line.split_once('(').map_or(line, |(prefix, _)| prefix);
            let symbols = overlap(words(callee).flat_map(components), terms);
            best = best.max(Some(Match::Cooccurrence(count, symbols)));
        }
    }
    best
}

fn best_match(query: &SearchQuery, pool: &[Excerpt]) -> Option<(usize, Match)> {
    let terms = words(query.original()).map(str::to_lowercase).collect();
    let mut best = None;
    let mut tied = false;
    for (index, p) in pool.iter().enumerate() {
        let Some(location) = &p.evidence.location else {
            continue;
        };
        if p.evidence.kind != "current"
            || !(supports_declaration_scan(&location.path)
                || std::path::Path::new(&location.path)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("py")))
        {
            continue;
        }
        if let Some(score) = signal(&p.text, query, &terms, index == 0) {
            if best.is_none_or(|(_, prior)| score > prior) {
                best = Some((index, score));
                tied = false;
            } else if best.is_some_and(|(_, prior)| score == prior) {
                tied = true;
            }
        }
    }
    best.filter(|_| !tied)
}

pub(super) fn skip(query: &SearchQuery, pool: &[Excerpt]) -> bool {
    (query.scope().is_none() && !query.is_pinned_corpus())
        || ranking::asks_for_fixtures(query)
        || query.markdown_readme_reference().is_some()
        || query.referenced_files().any(|file| {
            pool.iter().any(|p| {
                p.evidence
                    .location
                    .as_ref()
                    .is_some_and(|l| std::path::Path::new(&l.path).ends_with(file))
            })
        })
}

pub(super) fn prioritize(
    store: &dyn EvidenceStore,
    query: &SearchQuery,
    pool: &mut Vec<Excerpt>,
) -> Result<(), AnswerError> {
    if skip(query, pool) {
        return Ok(());
    }
    promote_match(store, query, pool)?;
    support(query, pool);
    Ok(())
}

fn promote_match(
    store: &dyn EvidenceStore,
    query: &SearchQuery,
    pool: &mut Vec<Excerpt>,
) -> Result<(), AnswerError> {
    let Some((index, kind)) = best_match(query, pool) else {
        return Ok(());
    };
    if matches!(kind, Match::Cooccurrence(..)) {
        if index > 1 && query.referenced_identifiers().is_empty() {
            pool[1..=index].rotate_right(1);
        }
        return Ok(());
    }
    // An unqualified signature alone cannot disambiguate competing owners.
    let head = &pool[index];
    if index == 0
        && head.text.lines().filter_map(callable).any(|name| {
            named(query.original(), name, true)
                && !named(query.original(), name, false)
                && pool.iter().skip(1).any(|p| {
                    p.evidence.source != head.evidence.source
                        && p.text
                            .lines()
                            .filter_map(callable)
                            .any(|other| other == name)
                })
        })
    {
        return Ok(());
    }
    pool[..=index].rotate_right(1);
    complete_boundary(store, query, pool)
}

fn complete_boundary(
    store: &dyn EvidenceStore,
    query: &SearchQuery,
    pool: &mut Vec<Excerpt>,
) -> Result<(), AnswerError> {
    let head = &pool[0];
    if head.text.trim_end().ends_with('}') {
        return Ok(());
    }
    if let Some(at) = pool.iter().position(|p| selection::adjacent(head, p)) {
        if continues(query, head, &pool[at]) {
            pool[1..=at].rotate_right(1);
        }
    } else if let Some(next) = store
        .following(std::slice::from_ref(&head.evidence), query.scope())?
        .pop()
        && selection::adjacent(head, &next)
        && continues(query, head, &next)
    {
        pool.insert(1, next);
    }
    Ok(())
}

// Do not spend a slot on the continuation of an unrelated function later
// in the same passage. A directly called helper may start across the boundary.
fn continues(query: &SearchQuery, head: &Excerpt, next: &Excerpt) -> bool {
    let mut lines = head.text.lines();
    let helper = next.text.lines().find_map(callable);
    while let Some(line) = lines.next() {
        if !callable(line).is_some_and(|name| named(query.original(), name, true)) {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        for rest in lines.by_ref().filter(|s| !s.trim().is_empty()) {
            if rest.len() - rest.trim_start().len() <= indent {
                return false;
            }
            if helper.is_some_and(|name| {
                rest.match_indices('(')
                    .any(|(at, _)| words(&rest[..at]).last() == Some(name))
            }) {
                return true;
            }
        }
        return next
            .text
            .lines()
            .find(|s| !s.trim().is_empty())
            .is_some_and(|s| s.len() - s.trim_start().len() > indent);
    }
    false
}

// Keep the strongest hit, even when it is an example. Reserve room alongside
// it for implementation evidence already present in the same retrieval.
fn support(query: &SearchQuery, pool: &mut [Excerpt]) {
    if asks_for_documentation(query) {
        return;
    }
    let Some(first) = pool.iter().position(implementation) else {
        return;
    };
    if first > 1 {
        pool[1..=first].rotate_right(1);
    }
    let head = first.min(1);
    let source = &pool[head];
    // A ranked continuation of an open block can supply its missing body.
    // Never infer adjacency from filenames or consecutive ranks.
    let continuation = pool.iter().position(|next| {
        selection::adjacent(source, next)
            && next
                .text
                .lines()
                .find(|line| !line.trim().is_empty())
                .is_some_and(|line| line.starts_with(char::is_whitespace))
    });
    let second = continuation.or_else(|| {
        pool.iter()
            .enumerate()
            .skip(head + 1)
            .find(|(_, item)| implementation(item))
            .map(|(i, _)| i)
    });
    if let Some(i) = second.filter(|&i| i > 2) {
        pool[2..=i].rotate_right(1);
    }
    // The lead, implementation and possible continuation already have slots.
    // Rank the remaining support without changing the original fusion trace.
    if let Some(tail) = pool.get_mut(3..) {
        rank_support(query, tail);
    }
}

fn rank_support(query: &SearchQuery, tail: &mut [Excerpt]) {
    if tail.len() < 2 || query.original().split_whitespace().nth(1).is_none() {
        return;
    }
    let names = query.referenced_identifiers();
    // Stable ties preserve the hybrid ranking. Only match whole identifiers,
    // so a partial name cannot promote an unrelated implementation.
    tail.sort_by_cached_key(|passage| {
        if !implementation(passage) {
            return Support::Other;
        }
        if !names.is_empty()
            && words(&passage.text)
                .any(|word| names.iter().any(|name| word.eq_ignore_ascii_case(name)))
        {
            Support::NamedImplementation
        } else {
            Support::Implementation
        }
    });
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Support {
    NamedImplementation,
    Implementation,
    Other,
}

pub(super) fn implementation(p: &Excerpt) -> bool {
    let hit = &p.evidence;
    hit.kind == "current"
        && !ranking::is_fixture(hit)
        && hit.location.as_ref().is_some_and(|loc| {
            let path = &loc.path;
            let file = path.rsplit('/').next().unwrap_or(path);
            let Some((stem, ext)) = file.rsplit_once('.') else {
                return false;
            };
            (supports_declaration_scan(path)
                || matches!(
                    ext,
                    "py" | "java" | "kt" | "cs" | "rb" | "cpp" | "c" | "php"
                ))
                && !path.split('/').any(|dir| {
                    matches!(dir, "dist" | "vendor" | "examples" | "bench" | "benchmark")
                })
                && !file.ends_with(".d.ts")
                && !std::path::Path::new(stem)
                    .extension()
                    .is_some_and(|suffix| suffix.eq_ignore_ascii_case("min"))
                && !stem.split(['.', '-', '_']).any(|part| {
                    ["test", "tests", "spec"]
                        .iter()
                        .any(|tag| part.eq_ignore_ascii_case(tag))
                })
        })
}

pub(super) fn asks_for_documentation(query: &SearchQuery) -> bool {
    query.terms().iter().any(|term| {
        matches!(
            term.to_ascii_lowercase().as_str(),
            "docs" | "documentation" | "example" | "examples" | "readme" | "changelog"
        )
    })
}

pub(super) fn ends_at_named_signature(query: &SearchQuery, excerpt: &Excerpt) -> bool {
    let Some(last) = excerpt.text.trim_end().lines().next_back() else {
        return false;
    };
    last.ends_with(['{', ':'])
        && callable(last).is_some_and(|name| named(query.original(), name, false))
        && implementation(excerpt)
        && !ranking::asks_for_fixtures(query)
        && !asks_for_documentation(query)
        && query.referenced_files().next().is_none()
}
