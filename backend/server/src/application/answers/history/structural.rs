//! Short structural changes whose old and new facts can be read directly.
use super::super::rust_syntax::is_rust;
use super::verification::{Origin, anchor_citation, matches_pair};
use super::{
    AnswerError, AnswerLanguage, Citation, HistoryStore, Pair, PinnedCandidates, SearchQuery,
    Selection, Side, candidates::unique_addition, citation,
};

fn imports_name(line: &str, name: &str) -> bool {
    let Some(path) = line
        .trim()
        .strip_prefix("use ")
        .and_then(|l| l.strip_suffix(';'))
    else {
        return false;
    };
    let path = path.split_once(" as ").map_or(path, |(path, _)| path);
    path.rsplit("::").next() == Some(name)
}

fn version_and_docs(query: &SearchQuery) -> bool {
    let q = query.original().to_lowercase();
    q.contains("version")
        && (q.contains("documentation") || q.contains("docs.rs"))
        && (q.contains("crate") || q.contains("package"))
}

fn version(text: &str) -> Option<&str> {
    let value = text
        .trim()
        .strip_prefix("version = \"")?
        .strip_suffix('"')?;
    (value.split('.').count() == 3
        && value
            .split('.')
            .all(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit())))
    .then_some(value)
}

fn fact_lines(
    history: &dyn HistoryStore,
    selection: Selection<'_>,
    pair: &Pair,
    before: usize,
    after: usize,
) -> Result<Option<Vec<Citation>>, AnswerError> {
    let Some(current) = history.reopen(selection, &pair.parent, pair.key)? else {
        return Ok(None);
    };
    if !matches_pair(&current, pair) {
        return Ok(None);
    }
    Ok([
        (Side::Before, pair.before.start_line + before),
        (Side::After, pair.after.start_line + after),
    ]
    .into_iter()
    .map(|(side, line)| citation(selection, pair, side, line, current.retained))
    .collect())
}

fn asks_trait_import(question: &str) -> bool {
    question.contains("import") && (question.contains("constructor") || question.contains("method"))
}

pub(super) fn applies(query: &SearchQuery) -> bool {
    version_and_docs(query) || asks_trait_import(&query.original().to_lowercase())
}

pub(super) fn supports_language(query: &SearchQuery, language: AnswerLanguage) -> bool {
    matches!(
        language.resolve(Some(whichlang::detect_language(query.original()))),
        AnswerLanguage::En | AnswerLanguage::Auto
    )
}

pub(super) fn answer(
    history: &dyn HistoryStore,
    selection: Selection<'_>,
    query: &SearchQuery,
    candidates: &PinnedCandidates,
) -> Result<Option<(String, Vec<Citation>)>, AnswerError> {
    let pairs: Vec<_> = candidates
        .hunks
        .iter()
        .filter_map(|(key, hunk)| {
            let (before, after) = (hunk.before.as_ref()?, hunk.after.as_ref()?);
            Some(Pair {
                key: *key,
                repository: candidates.repository.clone(),
                parent: candidates.parent.clone(),
                before: before.clone(),
                after: after.clone(),
            })
        })
        .collect();
    if version_and_docs(query) {
        return release_change(history, selection, &pairs);
    }
    let question = query.original().to_lowercase();
    let mut matches = pairs
        .iter()
        .filter_map(|pair| Some((pair, trait_move(pair, &question)?)));
    let Some((pair, change)) = matches.next() else {
        return Ok(None);
    };
    if matches.next().is_some() {
        return Ok(None);
    }
    let (old_line, impl_line, trait_name, owner, method) = change;
    let Some(import) = unique_addition(history, selection, candidates, 4000, 64, |anchor| {
        is_rust(&anchor.path)
            && anchor
                .text
                .lines()
                .any(|line| imports_name(line, trait_name))
    })?
    else {
        return Ok(None);
    };
    let Some(line) = import
        .after
        .text
        .lines()
        .position(|l| imports_name(l, trait_name))
    else {
        return Ok(None);
    };
    let Some(usage) = anchor_citation(
        selection,
        Origin {
            repository: &import.repository,
            parent: &import.parent,
            key: import.key,
        },
        Side::After,
        &import.after,
        import.after.start_line + line,
        false,
    ) else {
        return Ok(None);
    };
    let Some(mut citations) = fact_lines(history, selection, pair, old_line, impl_line)? else {
        return Ok(None);
    };
    citations.push(usage);
    Ok(Some((
        format!(
            "Callers must bring the {trait_name} trait into scope. It now supplies {owner}::{method}."
        ),
        citations,
    )))
}

fn trait_move<'a>(
    pair: &'a Pair,
    question: &str,
) -> Option<(usize, usize, &'a str, &'a str, &'a str)> {
    if !is_rust(&pair.before.path) || pair.before.path != pair.after.path {
        return None;
    }
    let (old_line, signature) = pair
        .before
        .text
        .lines()
        .enumerate()
        .find_map(|(i, line)| Some((i, line.trim().strip_prefix("pub fn ")?)))?;
    let mut after = pair.after.text.lines().enumerate();
    let (impl_line, (trait_name, owner)) = after.find_map(|(i, line)| {
        Some((
            i,
            line.trim()
                .strip_prefix("impl ")?
                .strip_suffix(" {")?
                .split_once(" for ")?,
        ))
    })?;
    if ![trait_name, owner]
        .iter()
        .all(|s| !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || c == '_'))
        || !after.any(|(_, line)| line.trim().strip_prefix("fn ") == Some(signature))
    {
        return None;
    }
    let (method, _) = signature.split_once('(')?;
    let subjects = [owner, method, trait_name].map(str::to_lowercase);
    question
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .any(|word| subjects.iter().any(|subject| subject == word))
        .then_some((old_line, impl_line, trait_name, owner, method))
}

fn release_change(
    history: &dyn HistoryStore,
    selection: Selection<'_>,
    pairs: &[Pair],
) -> Result<Option<(String, Vec<Citation>)>, AnswerError> {
    let mut manifests = pairs.iter().filter_map(|pair| {
        if pair.before.path != "Cargo.toml" || pair.after.path != pair.before.path {
            return None;
        }
        let old = version(&pair.before.text)?;
        let new = version(&pair.after.text)?;
        (old != new).then_some((pair, old, new))
    });
    let Some((manifest, old, new)) = manifests.next() else {
        return Ok(None);
    };
    if manifests.next().is_some() {
        return Ok(None);
    }
    let old_suffix = format!("/{old}\"");
    let new_suffix = format!("/{new}\"");
    let mut docs = pairs.iter().filter(|pair| {
        pair.before.path == pair.after.path
            && pair.before.text.lines().count() == 1
            && pair.before.text.contains("html_root_url")
            && pair.before.text.contains("https://docs.rs/")
            && pair.before.text.contains(&old_suffix)
            && pair.before.text.replace(&old_suffix, &new_suffix) == pair.after.text
    });
    let Some(doc) = docs.next() else {
        return Ok(None);
    };
    if docs.next().is_some() {
        return Ok(None);
    }
    let (Some(mut citations), Some(link)) = (
        fact_lines(history, selection, manifest, 0, 0)?,
        fact_lines(history, selection, doc, 0, 0)?,
    ) else {
        return Ok(None);
    };
    citations.extend(link);
    Ok(Some((
        format!(
            "Yes. The crate version in Cargo.toml and the docs.rs root URL in {} both changed from {old} to {new}.",
            doc.after.path
        ),
        citations,
    )))
}

/// Attach changed comments and diagnostics explicitly discussed in a comparison answer.
pub(super) fn explain_lines(
    history: &dyn HistoryStore,
    selection: Selection<'_>,
    pairs: &[Pair],
    text: &str,
    citations: &mut Vec<Citation>,
) -> Result<(), AnswerError> {
    let words: std::collections::HashSet<_> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() >= 3)
        .map(str::to_lowercase)
        .collect();
    let Some(path) = citations
        .first()
        .and_then(|c| c.evidence.location.as_ref())
        .map(|l| l.path.clone())
    else {
        return Ok(());
    };
    for pair in pairs.iter().filter(|p| p.after.path == path) {
        for (index, line) in pair.after.text.lines().enumerate() {
            if citations.len() >= super::super::MAX_SOURCES {
                return Ok(());
            }
            let trimmed = line.trim();
            if !(trimmed.starts_with("# ")
                || trimmed.starts_with("// ")
                || trimmed.starts_with("raise "))
            {
                continue;
            }
            let overlap: std::collections::HashSet<_> = trimmed
                .split(|c: char| !c.is_alphanumeric())
                .filter(|w| w.len() >= 3)
                .map(str::to_lowercase)
                .filter(|w| words.contains(w))
                .collect();
            if overlap.len() < 4 || citations.iter().any(|c| c.quote.trim() == trimmed) {
                continue;
            }
            if let Some(current) = history.reopen(selection, &pair.parent, pair.key)?
                && matches_pair(&current, pair)
                && let Some(c) = citation(
                    selection,
                    pair,
                    Side::After,
                    pair.after.start_line + index,
                    current.retained,
                )
            {
                citations.push(c);
            }
        }
    }
    Ok(())
}
