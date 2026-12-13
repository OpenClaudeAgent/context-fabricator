use super::{
    Anchor, AnswerError, Citation, ComparisonCitation, ComparisonDraft, ComparisonEvidence,
    HistoryStore, HunkKey, Pair, Reopened, Request, SearchQuery, Selection, Side,
};
use crate::application::SearchHit;
use crate::domain::{
    corpus::snapshot::Location,
    github::{
        history::hunks::AlignedLine,
        source::{pinned_file_url, pinned_line_url},
    },
};

pub(super) enum Verified {
    Cited {
        citations: Vec<Citation>,
        kind: ComparisonEvidence,
    },
    MissingPair,
    ScopeChanged,
    QuoteMismatch,
}

pub(super) struct Window {
    pub(super) lines: Vec<AlignedLine>,
    pub(super) witness: usize,
}

fn unchanged_witness(pair: &Pair, lines: &[AlignedLine], identifiers: &[&str]) -> Option<usize> {
    if identifiers.is_empty()
        || [&pair.before, &pair.after].into_iter().any(|anchor| {
            anchor.text.lines().any(|line| {
                identifiers
                    .iter()
                    .any(|name| starts_call(line, name).is_some())
            })
        })
    {
        return None;
    }
    let mut matches = lines.iter().enumerate().filter(|(_, line)| {
        line.before.text == line.after.text
            && !line.before.text.contains(['"', '\''])
            && !line.before.text.contains("/*")
            && identifiers
                .iter()
                .all(|name| starts_call(&line.before.text, name).is_some_and(ends_call))
    });
    let (index, _) = matches.next()?;
    matches.next().is_none().then_some(index)
}

fn starts_call<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let line = line.trim();
    if line.starts_with(['#', '*', '/']) {
        return None;
    }
    let line = line.split("//").next()?;
    line.match_indices(name).find_map(|(start, _)| {
        let prefix = &line[..start];
        if prefix
            .chars()
            .next_back()
            .is_some_and(|c| c == '_' || c.is_alphanumeric())
            || prefix.split_whitespace().next_back() == Some("fn")
        {
            return None;
        }
        line[start + name.len()..].trim_start().strip_prefix('(')
    })
}

fn ends_call(arguments: &str) -> bool {
    let mut depth = 1_usize;
    for token in arguments.bytes() {
        match token {
            b'(' => depth += 1,
            b')' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return true;
        }
    }
    false
}

pub(super) fn prepare_windows(
    history: &dyn HistoryStore,
    selection: Selection<'_>,
    pairs: &[Pair],
    query: &SearchQuery,
    request: &Request<'_>,
) -> Result<Vec<Option<Window>>, AnswerError> {
    let identifiers = query.referenced_identifiers();
    if identifiers.is_empty() {
        return Ok((0..pairs.len()).map(|_| None).collect());
    }
    pairs
        .iter()
        .map(|pair| {
            request.check_cancelled()?;
            Ok(history
                .reopen(selection, &pair.parent, pair.key)?
                .filter(|current| matches_pair(current, pair))
                .and_then(|current| {
                    let witness = unchanged_witness(pair, &current.adjacent, &identifiers)?;
                    Some(Window {
                        lines: current.adjacent,
                        witness,
                    })
                }))
        })
        .collect()
}

pub(super) fn verify(
    history: &dyn HistoryStore,
    selection: Selection<'_>,
    pairs: &[Pair],
    adjacent: Option<&[Option<Window>]>,
    draft: &ComparisonDraft,
) -> Result<Verified, AnswerError> {
    if !draft.supported || draft.answer.trim().is_empty() || draft.answer.len() > 2_048 {
        return Ok(Verified::MissingPair);
    }
    let Some(index) = draft
        .pair
        .checked_sub(1)
        .filter(|index| *index < pairs.len())
    else {
        return Ok(Verified::MissingPair);
    };
    let pair = &pairs[index];
    let Some(current) = history.reopen(selection, &pair.parent, pair.key)? else {
        return Ok(Verified::ScopeChanged);
    };
    let shown = adjacent.and_then(|windows| windows[index].as_ref());
    if !matches_pair(&current, pair) || shown.is_some_and(|window| window.lines != current.adjacent)
    {
        return Ok(Verified::ScopeChanged);
    }
    // Exact selectors of the admitted, reopened witness determine its evidence kind.
    let witness = shown.and_then(|window| {
        window.lines.get(window.witness).filter(|line| {
            line.before.start_line == draft.before_line && line.after.start_line == draft.after_line
        })
    });
    if let Some(reopened) = witness {
        let before = citation_at(
            selection,
            pair,
            Side::Before,
            &reopened.before,
            draft.before_line,
            current.retained,
        );
        let after = citation_at(
            selection,
            pair,
            Side::After,
            &reopened.after,
            draft.after_line,
            current.retained,
        );
        return Ok(match (before, after) {
            (Some(before), Some(after)) if before.quote == after.quote => Verified::Cited {
                citations: vec![before, after],
                kind: ComparisonEvidence::Unchanged,
            },
            _ => Verified::QuoteMismatch,
        });
    }
    if draft.evidence_kind == ComparisonEvidence::Unchanged {
        return Ok(Verified::QuoteMismatch);
    }
    let before = citation(
        selection,
        pair,
        Side::Before,
        draft.before_line,
        current.retained,
    );
    let after = citation(
        selection,
        pair,
        Side::After,
        draft.after_line,
        current.retained,
    );
    let (Some(before), Some(after)) = (before, after) else {
        return Ok(Verified::QuoteMismatch);
    };
    if before.quote.trim() == after.quote.trim() {
        return Ok(Verified::QuoteMismatch);
    }
    Ok(Verified::Cited {
        citations: vec![before, after],
        kind: ComparisonEvidence::Changed,
    })
}

pub(super) fn matches_pair(current: &Reopened, pair: &Pair) -> bool {
    current.hunk.before.as_ref() == Some(&pair.before)
        && current.hunk.after.as_ref() == Some(&pair.after)
}

pub(in crate::application::answers) fn citation(
    selection: Selection<'_>,
    pair: &Pair,
    side: Side,
    line: usize,
    retained: bool,
) -> Option<Citation> {
    let anchor = match side {
        Side::Before => &pair.before,
        Side::After => &pair.after,
    };
    citation_at(selection, pair, side, anchor, line, retained)
}

fn citation_at(
    selection: Selection<'_>,
    pair: &Pair,
    side: Side,
    anchor: &Anchor,
    line: usize,
    retained: bool,
) -> Option<Citation> {
    let origin = Origin {
        repository: &pair.repository,
        parent: &pair.parent,
        key: pair.key,
    };
    anchor_citation(selection, origin, side, anchor, line, retained)
}

#[derive(Clone, Copy)]
pub(super) struct Origin<'a> {
    pub(super) repository: &'a str,
    pub(super) parent: &'a str,
    pub(super) key: HunkKey,
}

pub(super) fn anchor_citation(
    selection: Selection<'_>,
    origin: Origin<'_>,
    side: Side,
    anchor: &Anchor,
    line: usize,
    retained: bool,
) -> Option<Citation> {
    anchor_range_citation(selection, origin, side, anchor, line..=line, retained)
}

pub(super) fn anchor_range_citation(
    selection: Selection<'_>,
    origin: Origin<'_>,
    side: Side,
    anchor: &Anchor,
    range: std::ops::RangeInclusive<usize>,
    retained: bool,
) -> Option<Citation> {
    if range.is_empty() || *range.start() < anchor.start_line || *range.end() > anchor.end_line {
        return None;
    }
    let revision = match side {
        Side::Before => origin.parent,
        Side::After => selection.child,
    };
    let mut lines = anchor.text.split_inclusive('\n');
    let offset = lines
        .by_ref()
        .take(range.start() - anchor.start_line)
        .map(str::len)
        .sum::<usize>();
    let length = lines
        .take(range.end() - range.start() + 1)
        .map(str::len)
        .sum::<usize>();
    let quote = anchor.text.get(offset..offset.checked_add(length)?)?;
    let quote = quote
        .strip_suffix("\r\n")
        .or_else(|| quote.strip_suffix('\n'))
        .unwrap_or(quote);
    if quote.trim().is_empty() {
        return None;
    }

    let start = u32::try_from(anchor.start_byte.checked_add(offset)?).ok()?;
    let end = start.checked_add(u32::try_from(quote.len()).ok()?)?;
    let start_line = u32::try_from(*range.start()).ok()?;
    let end_line = u32::try_from(*range.end()).ok()?;
    let location = Location {
        path: anchor.path.clone(),
        blob: anchor.blob.clone(),
        file_url: pinned_file_url(origin.repository, revision, &anchor.path),
        start_byte: start,
        end_byte: end,
        start_line,
        end_line,
    };
    let line_url = pinned_line_url(&location, revision, start_line, end_line);
    Some(Citation {
        evidence: SearchHit {
            source: format!("github:{}:{}", selection.scope.repository_id, anchor.path),
            revision: revision.into(),
            kind: "history".into(),
            tracked_ref: None,
            title: anchor.path.clone(),
            access: if retained { "retained" } else { "available" },
            location: Some(location),
        },
        quote: quote.into(),
        line_url,
        comparison: Some(ComparisonCitation {
            side,
            child: selection.child.into(),
            parent: origin.parent.to_owned(),
            change_index: origin.key.change,
            hunk_index: origin.key.hunk,
        }),
        graph: None,
        workflow_run: None,
    })
}

#[cfg(test)]
mod tests;
