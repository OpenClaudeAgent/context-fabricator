//! Fill up to two support slots with related, already retrieved evidence.
//! Structural hints affect selection only. Every citation keeps its original range.
use super::{Excerpt, SearchQuery, anchors, selection};
use crate::application::answers::MAX_SOURCES;

mod calls;

pub(super) fn complete(query: &SearchQuery, pool: &[Excerpt], selected: &mut Vec<Excerpt>) {
    if anchors::skip(query, pool) || anchors::asks_for_documentation(query) {
        return;
    }
    let Some((head, tail)) =
        calls::related(query, pool).or_else(|| split_guard(query, pool, selected))
    else {
        return;
    };
    for part in [Some(head), tail].into_iter().flatten() {
        if selection::covered(selected, part) {
            continue;
        }
        if selected.len() == MAX_SOURCES {
            let Some(slot) = (MAX_SOURCES - 2..MAX_SOURCES).rev().find(|&i| {
                let kept = &selected[i..=i];
                !selection::covered(kept, head)
                    && !tail.is_some_and(|other| selection::covered(kept, other))
            }) else {
                return;
            };
            selected.remove(slot);
        }
        selected.push(part.clone());
    }
}

// Look on either side of a selected fragment. Only a condition mentioning
// a term from the question and an indented continuation can form a pair.
fn split_guard<'a>(
    query: &SearchQuery,
    pool: &'a [Excerpt],
    selected: &[Excerpt],
) -> Option<(&'a Excerpt, Option<&'a Excerpt>)> {
    for head in pool.iter().filter(|p| anchors::implementation(p)) {
        let Some(guard) = head.text.lines().rev().take(3).find(|line| {
            let text = line.trim();
            (text.starts_with("if ") || text.starts_with("if(")) && text.ends_with(['{', ':'])
        }) else {
            continue;
        };
        if !query
            .original()
            .split(|c: char| !c.is_alphanumeric() && !matches!(c, '_' | '-'))
            .filter(|token| token.len() >= 4)
            .any(|token| {
                guard
                    .split(|c: char| !c.is_alphanumeric() && !matches!(c, '_' | '-'))
                    .any(|word| word.eq_ignore_ascii_case(token))
            })
        {
            continue;
        }
        let Some(tail) = pool.iter().find(|p| selection::adjacent(head, p)) else {
            continue;
        };
        if selection::covered(selected, head) == selection::covered(selected, tail) {
            continue;
        }
        let indent = guard.len() - guard.trim_start().len();
        if tail
            .text
            .lines()
            .find(|l| !l.trim().is_empty())
            .is_some_and(|line| line.len() - line.trim_start().len() > indent)
        {
            return Some((head, Some(tail)));
        }
    }
    None
}
