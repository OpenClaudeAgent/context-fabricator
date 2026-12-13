//! Evidence selection over the bounded projection of one published comparison.

use std::collections::BTreeMap;

use super::{
    AddedEntry, Anchor, AnswerError, HistoryStore, HunkKey, PinnedCandidates, SearchQuery,
    Selection, additions,
    declarations::{LanguageKind, rust_function},
};
use crate::domain::github::history::hunks::Hunk;

#[derive(Default)]
pub(super) enum Pinned {
    #[default]
    Unread,
    Read(Option<PinnedCandidates>),
}

impl Pinned {
    pub(super) fn load(
        &mut self,
        history: &dyn HistoryStore,
        selection: Selection<'_>,
    ) -> Result<Option<&PinnedCandidates>, AnswerError> {
        if matches!(self, Self::Unread) {
            *self = Self::Read(history.pinned_candidates(selection)?);
        }
        match self {
            Self::Read(candidates) => Ok(candidates.as_ref()),
            Self::Unread => Ok(None),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum ChildStrategy<'a> {
    Declaration(&'a str),
    Changelog,
    Text,
}

impl<'a> ChildStrategy<'a> {
    pub(super) fn for_query(query: &'a SearchQuery, no_pairs: bool) -> Option<Self> {
        if let Some(name) = additions::added_symbol(query) {
            Some(Self::Declaration(name))
        } else if !no_pairs {
            None
        } else if additions::asks_entry(query) {
            Some(Self::Changelog)
        } else {
            Some(Self::Text)
        }
    }

    pub(super) fn select(
        self,
        history: &dyn HistoryStore,
        selection: Selection<'_>,
        query: &SearchQuery,
        candidates: &PinnedCandidates,
    ) -> Result<Option<AddedEntry>, AnswerError> {
        match self {
            Self::Declaration(name) => named_addition(history, selection, candidates, name),
            Self::Changelog => unique_addition(history, selection, candidates, 1800, 12, |after| {
                additions::changelog(&after.path)
            }),
            Self::Text => match rank(query, &candidates.hunks) {
                Some((key, hunk)) => reopen_child(history, selection, candidates, *key, hunk),
                None => Ok(None),
            },
        }
    }
}

fn named_addition(
    history: &dyn HistoryStore,
    selection: Selection<'_>,
    candidates: &PinnedCandidates,
    name: &str,
) -> Result<Option<AddedEntry>, AnswerError> {
    let mut found = None;
    for (key, hunk) in &candidates.hunks {
        let Some(after) = &hunk.after else { continue };
        if hunk.before.is_some() || !after.text.contains(name) {
            continue;
        }
        let function = if let Some(language) = LanguageKind::for_path(&after.path) {
            let Some(current) = history.reopen_sources(selection, &candidates.parent, *key)? else {
                continue;
            };
            if current.retained
                || current.hunk.before.is_some()
                || current.hunk.after.as_ref() != Some(after)
            {
                continue;
            }
            let Some(sources) = current.sources else {
                continue;
            };
            language.inserted_function(sources.before.as_deref(), &sources.after, after, name)
        } else {
            rust_function(after, name)
        };
        let Some(function) = function else { continue };
        if found.is_some() || !fits(after, 4000, 64) {
            return Ok(None);
        }
        found = Some((*key, hunk, function));
    }
    let Some((key, hunk, function)) = found else {
        return Ok(None);
    };
    Ok(
        reopen_child(history, selection, candidates, key, hunk)?.map(|entry| AddedEntry {
            function: Some(function),
            ..entry
        }),
    )
}

pub(super) fn unique_addition(
    history: &dyn HistoryStore,
    selection: Selection<'_>,
    candidates: &PinnedCandidates,
    max_bytes: usize,
    max_lines: usize,
    matches: impl Fn(&Anchor) -> bool,
) -> Result<Option<AddedEntry>, AnswerError> {
    let mut matches = candidates
        .hunks
        .iter()
        .filter(|(_, hunk)| hunk.before.is_none() && hunk.after.as_ref().is_some_and(&matches));
    let Some((key, hunk)) = matches.next() else {
        return Ok(None);
    };
    if matches.next().is_some()
        || !hunk
            .after
            .as_ref()
            .is_some_and(|after| fits(after, max_bytes, max_lines))
    {
        return Ok(None);
    }
    reopen_child(history, selection, candidates, *key, hunk)
}

fn reopen_child(
    history: &dyn HistoryStore,
    selection: Selection<'_>,
    candidates: &PinnedCandidates,
    key: HunkKey,
    hunk: &Hunk,
) -> Result<Option<AddedEntry>, AnswerError> {
    let Some(after) = &hunk.after else {
        return Ok(None);
    };
    let entry = AddedEntry {
        repository: candidates.repository.clone(),
        parent: candidates.parent.clone(),
        key,
        before: hunk.before.clone(),
        after: after.clone(),
        function: None,
    };
    Ok(entry.reopen_matches(history, selection)?.then_some(entry))
}

fn fits(anchor: &Anchor, max_bytes: usize, max_lines: usize) -> bool {
    anchor.text.len() <= max_bytes && anchor.end_line.saturating_sub(anchor.start_line) < max_lines
}

// Score each query term at most once per hunk. Its weight comes from the
// frequency across the selected comparison, using both sides as source text.
// Keep the original change/hunk order for ties.
fn rank<'a>(query: &SearchQuery, hunks: &'a [(HunkKey, Hunk)]) -> Option<&'a (HunkKey, Hunk)> {
    let mut terms: BTreeMap<_, u32> = query
        .terms()
        .iter()
        .map(|term| (term.to_lowercase(), 0))
        .collect();
    let documents: Vec<_> = hunks
        .iter()
        .map(|(_, hunk)| {
            let mut present: Vec<_> = [&hunk.before, &hunk.after]
                .into_iter()
                .flatten()
                .flat_map(|anchor| [anchor.path.as_str(), anchor.text.as_str()])
                .flat_map(|text| text.split(|c: char| !c.is_alphanumeric()))
                .filter(|word| !word.is_empty())
                .map(str::to_lowercase)
                .filter(|word| terms.contains_key(word))
                .collect();
            present.sort_unstable();
            present.dedup();
            for word in &present {
                if let Some(count) = terms.get_mut(word) {
                    *count += 1;
                }
            }
            present
        })
        .collect();

    let mut eligible = hunks.iter().zip(documents).filter(|(candidate, _)| {
        candidate
            .1
            .after
            .as_ref()
            .is_some_and(|after| fits(after, 4000, 64))
    });
    let first = eligible.next()?;
    let Some(second) = eligible.next() else {
        // A lone admissible child span is the comparison's only visible excerpt.
        // The generation step still has to support the answer with exact quotes.
        return Some(first.0);
    };
    let document_count = f64::from(u32::try_from(hunks.len()).ok()?) + 1.0;
    let mut best = None;
    for (candidate, present) in [first, second].into_iter().chain(eligible) {
        let score = present
            .iter()
            .map(|term| (document_count / (f64::from(terms[term]) + 1.0)).ln())
            .sum::<f64>();
        if score > 0.0 && best.as_ref().is_none_or(|(prior, _)| score > *prior) {
            best = Some((score, candidate));
        }
    }
    best.map(|(_, candidate)| candidate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::{
        CodeScope,
        answers::history::{LocatedPair, Pair},
        github::history::Reopened,
    };

    struct Port {
        candidates: PinnedCandidates,
        invalid: Option<HunkKey>,
    }

    impl HistoryStore for Port {
        fn discover(&self, _: &SearchQuery) -> Result<Vec<LocatedPair>, AnswerError> {
            Ok(Vec::new())
        }

        fn pairs(&self, _: &SearchQuery, _: Selection<'_>) -> Result<Vec<Pair>, AnswerError> {
            Ok(Vec::new())
        }

        fn pinned_candidates(
            &self,
            _: Selection<'_>,
        ) -> Result<Option<PinnedCandidates>, AnswerError> {
            Ok(None)
        }

        fn reopen_sources(
            &self,
            selection: Selection<'_>,
            parent: &str,
            key: HunkKey,
        ) -> Result<Option<Reopened>, AnswerError> {
            Ok(self.reopen(selection, parent, key)?.map(|mut current| {
                current.sources = current.hunk.after.as_ref().map(|after| {
                    crate::application::github::history::ReopenedSources {
                        before: current
                            .hunk
                            .before
                            .as_ref()
                            .map(|before| before.text.clone()),
                        after: after.text.clone(),
                    }
                });
                current
            }))
        }

        fn reopen(
            &self,
            selection: Selection<'_>,
            parent: &str,
            key: HunkKey,
        ) -> Result<Option<Reopened>, AnswerError> {
            assert_eq!(selection.scope.repository_id, 71);
            assert_eq!(selection.scope.branch, "main");
            assert_eq!(selection.child, "b".repeat(40));
            assert_eq!(parent, self.candidates.parent);
            Ok(self
                .candidates
                .hunks
                .iter()
                .find(|(candidate, _)| *candidate == key)
                .filter(|(candidate, _)| Some(*candidate) != self.invalid)
                .map(|(_, hunk)| Reopened {
                    hunk: hunk.clone(),
                    retained: false,
                    adjacent: Vec::new(),
                    sources: None,
                }))
        }
    }

    fn anchor(path: &str, text: &str) -> Anchor {
        Anchor {
            path: path.into(),
            blob: "c".repeat(40),
            start_byte: 0,
            end_byte: text.len(),
            start_line: 1,
            end_line: text.lines().count(),
            text: text.into(),
        }
    }

    fn port(hunks: &[(&str, Option<&str>, &str)]) -> Port {
        Port {
            candidates: PinnedCandidates {
                repository: "example/repo".into(),
                parent: "a".repeat(40),
                hunks: (0_u32..)
                    .zip(hunks)
                    .map(|(change, (path, old, new))| {
                        (
                            HunkKey { change, hunk: 0 },
                            Hunk {
                                before: old.map(|text| anchor(path, text)),
                                after: Some(anchor(path, new)),
                            },
                        )
                    })
                    .collect(),
            },
            invalid: None,
        }
    }

    fn scope() -> CodeScope {
        CodeScope {
            repository_id: 71,
            branch: "main".into(),
        }
    }

    #[test]
    fn named_addition_needs_a_verified_declaration() -> Result<(), Box<dyn std::error::Error>> {
        let scope = scope();
        let selection = Selection {
            scope: &scope,
            child: &"b".repeat(40),
        };
        let query = SearchQuery::parse("What did adding `copy_range` make available?")?;
        let strategy = ChildStrategy::for_query(&query, false).ok_or("declaration route")?;
        let cases = [
            ("buffer.rs", "fn copy_range() { append(); }\n", true),
            ("buffer.py", "def copy_range():\n    append()\n", true),
            ("buffer.ts", "function copy_range() { append(); }\n", true),
            ("buffer.rs", "copy_range();\n", false),
            ("buffer.rs", "// fn copy_range() { append(); }\n", false),
        ];
        for (path, text, supported) in cases {
            let mut port = port(&[(path, None, text)]);
            let selected = strategy.select(&port, selection, &query, &port.candidates)?;
            assert_eq!(selected.is_some(), supported, "{path}: {text}");
            if let Some(entry) = selected {
                port.invalid = Some(entry.key);
                assert!(!entry.reopen_matches(&port, selection)?);
            }
        }
        let duplicate = port(&[
            ("buffer.rs", None, "fn copy_range() {}"),
            ("other.rs", None, "fn copy_range() {}"),
        ]);
        assert!(
            strategy
                .select(&duplicate, selection, &query, &duplicate.candidates)?
                .is_none()
        );
        Ok(())
    }

    #[test]
    fn corpus_frequency_prefers_the_implementation_and_a_singleton_needs_no_term_match()
    -> Result<(), Box<dyn std::error::Error>> {
        let scope = scope();
        let selection = Selection {
            scope: &scope,
            child: &"b".repeat(40),
        };
        let query = SearchQuery::parse(
            "What happens to promises already scheduled when iteration throws, and what happens to the original error?",
        )?;
        let implementation = port(&[
            (
                "readme.md",
                None,
                "If iteration throws, the promise rejects.",
            ),
            (
                "index.js",
                Some("schedule(promises); // iteration"),
                "try { schedule(); } catch (error) { detach(promises); throw original; }",
            ),
            (
                "index.d.ts",
                None,
                "If iteration throws, the promise rejects.",
            ),
        ]);
        let selected = ChildStrategy::Text
            .select(
                &implementation,
                selection,
                &query,
                &implementation.candidates,
            )?
            .ok_or("best implementation span")?;
        assert_eq!(selected.after.path, "index.js");
        assert!(selected.before.is_some());

        let readme = port(&[(
            "readme.md",
            None,
            "Now available natively as `RegExp.escape()`.",
        )]);
        let query =
            SearchQuery::parse("Which native API did the documentation change point readers to?")?;
        let chosen = ChildStrategy::Text
            .select(&readme, selection, &query, &readme.candidates)?
            .ok_or("sole published child excerpt")?;
        assert_eq!(chosen.after.path, "readme.md");
        Ok(())
    }

    #[test]
    fn changelog_strategy_requires_a_unique_added_entry() -> Result<(), Box<dyn std::error::Error>>
    {
        let scope = scope();
        let selection = Selection {
            scope: &scope,
            child: &"b".repeat(40),
        };
        let query = SearchQuery::parse("What link did the changelog say was fixed?")?;
        let strategy = ChildStrategy::for_query(&query, true).ok_or("selected child strategy")?;
        let changes = port(&[
            ("README.md", None, "Document the release notes."),
            ("docs/changes.xml", None, "Fix the broken link."),
            ("NEWS.md", Some("Original"), "Reword existing news."),
        ]);
        let selected = strategy
            .select(&changes, selection, &query, &changes.candidates)?
            .ok_or("added changelog")?;
        assert_eq!(selected.after.path, "docs/changes.xml");
        let changes = port(&[
            ("docs/changes.xml", None, "Fix the broken link."),
            ("docs/NEWS.md", None, "Document the release."),
        ]);
        assert!(
            strategy
                .select(&changes, selection, &query, &changes.candidates)?
                .is_none()
        );
        Ok(())
    }

    #[test]
    fn release_and_import_proofs_require_their_separate_reopened_hunks()
    -> Result<(), Box<dyn std::error::Error>> {
        use super::super::structural;
        let scope = scope();
        let selection = Selection {
            scope: &scope,
            child: &"b".repeat(40),
        };
        let release =
            SearchQuery::parse("Did the documentation URL change as well as the crate version?")?;
        let mut publication = port(&[
            (
                "Cargo.toml",
                Some("version = \"1.0.1\""),
                "version = \"1.0.2\"",
            ),
            (
                "src/lib.rs",
                Some("#![doc(html_root_url = \"https://docs.rs/lib/1.0.1\")]"),
                "#![doc(html_root_url = \"https://docs.rs/lib/1.0.2\")]",
            ),
        ]);
        let (_, citations) =
            structural::answer(&publication, selection, &release, &publication.candidates)?
                .ok_or("release citations")?;
        assert_eq!(citations.len(), 4);
        publication.invalid = Some(HunkKey { change: 1, hunk: 0 });
        assert!(
            structural::answer(&publication, selection, &release, &publication.candidates)?
                .is_none()
        );

        let import = SearchQuery::parse(
            "What did callers have to import after the Number constructor moved?",
        )?;
        let mut publication = port(&[
            (
                "src/number.rs",
                Some("pub fn unchecked() -> Number {"),
                "impl NumberTestingExt for Number {\n    fn unchecked() -> Number {",
            ),
            ("tests/test.rs", None, "use number::NumberTestingExt;"),
        ]);
        let (_, citations) =
            structural::answer(&publication, selection, &import, &publication.candidates)?
                .ok_or("trait move citations")?;
        assert_eq!(citations.len(), 3);
        publication.invalid = Some(HunkKey { change: 1, hunk: 0 });
        assert!(
            structural::answer(&publication, selection, &import, &publication.candidates)?
                .is_none()
        );
        Ok(())
    }
}
