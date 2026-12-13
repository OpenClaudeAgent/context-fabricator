//! Retrieval and citation verification for a selected immutable GitHub change.

use ctxfab_inference::generation::{
    ComparisonDraft, ComparisonEvidence, GenerationAttempt, Request,
};
use serde::Serialize;
use serde_json::json;

use super::evidence_review::{Candidate, EvidenceReview, Source};
use super::{
    Answer, AnswerError, AnswerMode, AnswerPhase, AnswerRequest, Answers, Citation,
    GenerationEvidence, ModelContext, observe_generation,
};
use crate::application::{
    AnswerLanguage, CodeScope, Failure, SearchQuery,
    github::history::Reopened,
    telemetry::{Event, Observation, RetrievalCounts, Stage},
};
use crate::domain::github::{
    history::hunks::{Anchor, Hunk},
    source::valid_object_id,
};

mod additions;
mod candidates;
mod changed_calls;
mod declarations;
mod extraction;
mod object_effects;
mod structural;
mod verification;
use additions::AddedEntry;
pub(super) use verification::citation;
use verification::{Verified, Window, prepare_windows, verify};

pub const MAX_PAIRS: u16 = 2;

#[derive(Clone, Copy)]
pub struct Selection<'a> {
    pub scope: &'a CodeScope,
    pub child: &'a str,
}

impl<'a> Selection<'a> {
    /// # Errors
    /// Requires a validated repository and branch, and a full Git object ID.
    pub fn parse(query: &'a SearchQuery, child: &'a str) -> Result<Self, Failure> {
        Ok(Self {
            scope: query.scope().ok_or(Failure::InvalidHistoryScope)?,
            child: valid_object_id(child)
                .then_some(child)
                .ok_or(Failure::InvalidHistoryScope)?,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HunkKey {
    pub change: u32,
    pub hunk: u32,
}

pub struct Pair {
    pub key: HunkKey,
    pub repository: String,
    pub parent: String,
    pub before: Anchor,
    pub after: Anchor,
}

impl Pair {
    pub(super) fn review_candidate(&self, child: &str) -> Candidate {
        let mut candidate = Candidate::new(
            Source::GitHubHistory,
            format!("{} · {}", self.repository, self.after.path),
            Some(child.to_owned()),
        );
        candidate.preview(&self.after.text);
        candidate
    }
}

pub struct LocatedPair {
    pub scope: CodeScope,
    pub child: String,
    pub pair: Pair,
}

pub struct PinnedCandidates {
    pub repository: String,
    pub parent: String,
    pub hunks: Vec<(HunkKey, Hunk)>,
}

pub trait HistoryStore: Send + Sync {
    /// Find indexed pairs across locally published lineages.
    ///
    /// # Errors
    /// Returns a storage error if the evidence cannot be read.
    fn discover(&self, query: &SearchQuery) -> Result<Vec<LocatedPair>, AnswerError>;

    /// Read ranked complete pairs within the current publication of a selected commit.
    ///
    /// # Errors
    /// Returns a storage error if the scoped snapshot cannot be read.
    fn pairs(
        &self,
        query: &SearchQuery,
        selection: Selection<'_>,
    ) -> Result<Vec<Pair>, AnswerError>;

    /// Read the complete hunk candidates of one published comparison, within the
    /// existing history collection limits and in change/hunk order.
    ///
    /// # Errors
    /// Returns a storage error if the scoped snapshot cannot be read.
    fn pinned_candidates(
        &self,
        selection: Selection<'_>,
    ) -> Result<Option<PinnedCandidates>, AnswerError>;

    /// Reopen the hunk together with its verified before/after file contents.
    ///
    /// # Errors
    /// Returns a storage error if the requested evidence cannot be read coherently.
    fn reopen_sources(
        &self,
        selection: Selection<'_>,
        parent: &str,
        key: HunkKey,
    ) -> Result<Option<Reopened>, AnswerError>;

    /// Reopen a candidate from independently verified immutable blobs.
    ///
    /// # Errors
    /// Returns a storage error if the requested evidence cannot be read coherently.
    fn reopen(
        &self,
        selection: Selection<'_>,
        parent: &str,
        key: HunkKey,
    ) -> Result<Option<Reopened>, AnswerError>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Side {
    Before,
    After,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComparisonCitation {
    side: Side,
    pub(super) child: String,
    parent: String,
    change_index: u32,
    hunk_index: u32,
}

impl Answers {
    /// # Errors
    /// Returns a typed failure if the local store or inference worker cannot complete.
    pub fn ask_history(
        &self,
        query: &SearchQuery,
        selection: Selection<'_>,
        metadata: &AnswerRequest<'_>,
    ) -> Result<Answer, AnswerError> {
        let request = self.begin_answer(metadata)?;
        let result = self.history_answer(query, selection, &request, metadata);
        request.finish()?;
        result
    }

    fn history_answer(
        &self,
        query: &SearchQuery,
        selection: Selection<'_>,
        request: &Request<'_>,
        metadata: &AnswerRequest<'_>,
    ) -> Result<Answer, AnswerError> {
        let history = self.history.as_deref().ok_or(AnswerError::Storage)?;
        let (observer, trace) = (metadata.observer, metadata.trace);
        let lookup = observer.map(|observer| observer.start(Stage::AnswerRetrieval, trace));
        let mut pinned = candidates::Pinned::default();
        if let Some((text, citations)) =
            self.structural_history(history, query, selection, &mut pinned)?
        {
            record_pairs(lookup, Some(citations.len().div_ceil(2)));
            let mut answer = Answer::withheld(request, AnswerMode::Bm25, None, Vec::new());
            publish_structural(&mut answer, text, citations, selection);
            return Ok(answer);
        }
        let declaration = candidates::ChildStrategy::for_query(query, false);
        let pairs = if declaration.is_some() {
            Ok(Vec::new())
        } else {
            history.pairs(query, selection)
        };
        let child = declaration.or_else(|| {
            candidates::ChildStrategy::for_query(query, pairs.as_ref().is_ok_and(Vec::is_empty))
        });
        if let Some(child) = child
            && let Some(candidates) = pinned.load(history, selection)?
            && let Some(entry) = child.select(history, selection, query, candidates)?
        {
            if let Some(mut lookup) = lookup {
                lookup.event(match child {
                    candidates::ChildStrategy::Declaration(_) => Event::AddedSymbolSelected,
                    candidates::ChildStrategy::Changelog => Event::AddedChangelogEntrySelected,
                    candidates::ChildStrategy::Text => Event::HistoryChildExcerptSelected,
                });
                lookup.retrieval_counts(RetrievalCounts {
                    passage_candidates: None,
                    history_pairs: Some(0),
                    workflow_attempts: None,
                    proposed_sources: 1,
                });
                lookup.finish(true);
            }
            return self.answer_added_entry(query, selection, &entry, request, metadata);
        }
        record_pairs(lookup, pairs.as_ref().ok().map(Vec::len));
        self.compare_history(query, selection, &pairs?, request, metadata)
    }

    fn history_language(&self) -> Result<AnswerLanguage, AnswerError> {
        Ok(self
            .repository
            .settings()
            .map_err(|_| AnswerError::Storage)?
            .preferred_answer_language())
    }

    fn structural_history(
        &self,
        history: &dyn HistoryStore,
        query: &SearchQuery,
        selection: Selection<'_>,
        pinned: &mut candidates::Pinned,
    ) -> Result<Option<(String, Vec<Citation>)>, AnswerError> {
        if structural::applies(query)
            && structural::supports_language(query, self.history_language()?)
            && let Some(candidates) = pinned.load(history, selection)?
        {
            return structural::answer(history, selection, query, candidates);
        }
        Ok(None)
    }

    pub(super) fn compare_discovered_history(
        &self,
        query: &SearchQuery,
        selection: Selection<'_>,
        pairs: &[Pair],
        request: &Request<'_>,
        metadata: &AnswerRequest<'_>,
    ) -> Result<Answer, AnswerError> {
        let history = self.history.as_deref().ok_or(AnswerError::Storage)?;
        if let Some((text, citations)) = self.structural_history(
            history,
            query,
            selection,
            &mut candidates::Pinned::default(),
        )? {
            let mut answer = Answer::withheld(request, AnswerMode::Bm25, None, Vec::new());
            publish_structural(&mut answer, text, citations, selection);
            return Ok(answer);
        }
        self.compare_history(query, selection, pairs, request, metadata)
    }

    fn compare_history(
        &self,
        query: &SearchQuery,
        selection: Selection<'_>,
        pairs: &[Pair],
        request: &Request<'_>,
        metadata: &AnswerRequest<'_>,
    ) -> Result<Answer, AnswerError> {
        let history = self.history.as_deref().ok_or(AnswerError::Storage)?;
        let mut answer = Answer::withheld(
            request,
            AnswerMode::Bm25,
            request
                .captures_context()
                .then(|| review_history(query, selection.child, pairs)),
            Vec::new(),
        );
        if pairs.is_empty() {
            return Ok(answer);
        }

        let adjacent = prepare_windows(history, selection, pairs, query, request)?;
        let language = self.history_language()?;
        let (observer, trace) = (metadata.observer, metadata.trace);
        (metadata.report_phase)(AnswerPhase::Generating);
        let generated = observe_generation(
            observer,
            trace,
            GenerationEvidence::HistoryPairs,
            |record| {
                let render = |count: usize, optional: bool| {
                    prompt(
                        query,
                        selection,
                        &pairs[..count],
                        optional.then_some(&adjacent[..count]),
                        language,
                    )
                };
                if query.scope().is_none() {
                    request.compare_remaining(pairs.len(), record, render)
                } else {
                    request.compare(pairs.len(), record, render)
                }
            },
        )?;
        let result = match generated {
            GenerationAttempt::Completed(result) => result,
            GenerationAttempt::WithoutDraft(stop) => return Ok(answer.stopped(stop)),
        };
        let admitted = &pairs[..result.evidence_count];
        let draft = result.draft;
        (metadata.report_phase)(AnswerPhase::Verifying);
        let verification = observer.map(|observer| observer.start(Stage::AnswerValidation, trace));
        let citations = verify(
            history,
            selection,
            admitted,
            result
                .optional_context
                .then_some(&adjacent[..result.evidence_count]),
            &draft,
        );
        if let Some(mut verification) = verification {
            if let Ok(citations) = &citations {
                verification.event(match citations {
                    Verified::Cited { .. } => Event::CitationsVerified,
                    Verified::MissingPair => Event::HistoryPairNotCited,
                    Verified::ScopeChanged => Event::HistoryPairChanged,
                    Verified::QuoteMismatch => Event::HistoryQuoteRejected,
                });
            }
            verification.finish(matches!(citations, Ok(Verified::Cited { .. })));
        }
        let citations = citations?;
        update_history_review(&mut answer, &citations, admitted.len(), &draft);
        if let Verified::Cited { citations, kind } = citations {
            answer.outcome = "answered";
            answer.text = Some(if kind == ComparisonEvidence::Unchanged {
                unchanged_answer(&citations[0].quote, language, query)
            } else {
                draft.answer.trim().to_owned()
            });
            answer.citations = citations;
            if kind == ComparisonEvidence::Changed {
                changed_calls::cite(
                    history,
                    selection,
                    &admitted[draft.pair - 1],
                    query,
                    &mut answer.citations,
                )?;
                structural::explain_lines(
                    history,
                    selection,
                    admitted,
                    &draft.answer,
                    &mut answer.citations,
                )?;
            }
            extraction::apply(&mut answer, admitted, &draft, selection, language, query);
            answer.evidence_review = None;
            answer.model_context =
                ModelContext::from_completion(result.completion_prompt.as_deref());
            answer
                .evidence_repository_ids
                .push(selection.scope.repository_id);
        }
        Ok(answer)
    }
}

fn record_pairs(lookup: Option<Box<dyn Observation>>, count: Option<usize>) {
    if let Some(mut lookup) = lookup {
        lookup.event(Event::HistoryPairsSelected);
        if let Some(count) = count {
            let count = u16::try_from(count).unwrap_or(u16::MAX);
            lookup.retrieval_counts(RetrievalCounts {
                passage_candidates: None,
                history_pairs: Some(count),
                workflow_attempts: None,
                proposed_sources: count,
            });
            if count == 0 {
                lookup.event(Event::NoEvidence);
            }
        }
        lookup.finish(count.is_some());
    }
}

fn update_history_review(
    answer: &mut Answer,
    citations: &Verified,
    count: usize,
    draft: &ComparisonDraft,
) {
    if let Some(review) = &mut answer.evidence_review {
        if matches!(citations, Verified::ScopeChanged) {
            review.invalidated();
        } else {
            review.unverified(count, &draft.supported.then_some(draft.pair).into_iter());
        }
    }
}

fn publish_structural(
    answer: &mut Answer,
    text: String,
    citations: Vec<Citation>,
    selection: Selection<'_>,
) {
    answer.text = Some(text);
    answer.citations = citations;
    answer.outcome = "answered";
    answer.evidence_review = None;
    answer
        .evidence_repository_ids
        .push(selection.scope.repository_id);
}

fn review_history(query: &SearchQuery, child: &str, pairs: &[Pair]) -> EvidenceReview {
    let mut review = EvidenceReview::new(query);
    review.search(Source::GitHubHistory, pairs.len(), Some(child.to_owned()));
    for (index, pair) in pairs.iter().enumerate() {
        let mut candidate = pair.review_candidate(child);
        candidate.propose(index + 1);
        review.add(candidate);
    }
    review
}

fn prompt(
    query: &SearchQuery,
    selection: Selection<'_>,
    pairs: &[Pair],
    adjacent: Option<&[Option<Window>]>,
    language: AnswerLanguage,
) -> Option<String> {
    if adjacent.is_some_and(|windows| windows.iter().all(Option::is_none)) {
        return None;
    }
    let changes: Vec<_> = pairs
        .iter()
        .enumerate()
        .map(|(index, pair)| {
            let window = adjacent.and_then(|windows| windows[index].as_ref());
            json!({
                "pair": index + 1,
                "before": prompt_side(Side::Before, &pair.parent, &pair.before, window),
                "after": prompt_side(Side::After, selection.child, &pair.after, window),
            })
        })
        .collect();
    let input = json!({"question":query.original(),"language":super::answer_language(language),"changes":changes});
    Some(
        input
            .to_string()
            .replace('<', "\\u003c")
            .replace('>', "\\u003e"),
    )
}

fn prompt_side(
    side: Side,
    commit: &str,
    anchor: &Anchor,
    adjacent: Option<&Window>,
) -> serde_json::Value {
    let mut lines: Vec<_> = anchor
        .text
        .split_inclusive('\n')
        .enumerate()
        .map(|(offset, line)| {
            let index = anchor.start_line + offset;
            (
                index,
                json!({"line": index, "text": line.trim_end_matches(['\r', '\n'])}),
            )
        })
        .collect();
    lines.extend(
        adjacent
            .into_iter()
            .flat_map(|window| {
                window
                    .lines
                    .iter()
                    .enumerate()
                    .map(|(group, line)| (group == window.witness, line))
            })
            .map(|(witness, aligned)| {
                let line = match side {
                    Side::Before => &aligned.before,
                    Side::After => &aligned.after,
                };
                let mut value = json!({
                    "line": line.start_line,
                    "text": line.text.trim_end_matches(['\r', '\n']),
                    "context": true,
                });
                if witness {
                    value["unchangedGroup"] = json!(1);
                }
                (line.start_line, value)
            }),
    );
    lines.sort_unstable_by_key(|(line, _)| *line);
    let lines = lines
        .into_iter()
        .map(|(_, value)| value)
        .collect::<Vec<_>>();
    json!({"role": side, "revision": commit, "path": anchor.path, "lines": lines})
}

fn unchanged_answer(quote: &str, configured: AnswerLanguage, query: &SearchQuery) -> String {
    let language = configured.resolve(Some(whichlang::detect_language(query.original())));
    let label = match language {
        AnswerLanguage::Fr => "La ligne citée est identique dans les deux révisions.",
        AnswerLanguage::De => "Die zitierte Zeile ist in beiden Revisionen identisch.",
        AnswerLanguage::Es => "La línea citada es idéntica en ambas revisiones.",
        AnswerLanguage::It => "La riga citata è identica in entrambe le revisioni.",
        AnswerLanguage::Pt => "A linha citada é idêntica nas duas revisões.",
        AnswerLanguage::Ja => "引用した行は両方のリビジョンで同一です。",
        AnswerLanguage::Zh => "引用的这一行在两个修订版本中完全相同。",
        AnswerLanguage::Auto | AnswerLanguage::En => {
            "The cited line is identical in both revisions."
        }
    };
    format!("{label}\n\n{}", quote.trim())
}
