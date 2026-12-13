//! Shared retrieval and context construction for ordinary and isolated corpora.
//! Inspection observes the same read as generation and never issues a second search.
use std::time::Duration;

use super::{
    AnswerError, AnswerRequest, Answers, EvidenceReview, EvidenceStore, Excerpt, Mode, Request,
    SearchHit, SearchQuery, actions,
    evidence_review::{Disposition, Pipeline, RankedCandidate},
    mixed, structure,
};
use crate::application::{
    retrieval::{RankedSearch, RetrievalError},
    telemetry::{Event, Observation, Stage},
};

mod anchors;
mod context;
mod ranking;
mod selection;
mod synthesis;
#[cfg(test)]
mod tests;
mod verification;

struct Evidence {
    mode: Mode,
    sources: mixed::Sources,
    review: Option<EvidenceReview>,
    link_declaration: bool,
}

struct Candidates {
    mode: Mode,
    search: RankedSearch,
    fallback: Option<Event>,
}

fn retrieve(
    answers: &Answers,
    query: &SearchQuery,
    request: &Request<'_>,
    metadata: &AnswerRequest<'_>,
    reformulate: bool,
    selected: Option<&actions::Selection<'_>>,
) -> Result<Evidence, AnswerError> {
    let mut span = metadata
        .observer
        .map(|observer| observer.start(Stage::AnswerRetrieval, metadata.trace));
    let result = (|| {
        // An explicit authority is a scope restriction. Never widen it on a miss.
        if query.readme_authority_reference().is_some()
            && let Some(sources) =
                mixed::Sources::from_authoritative_readme(answers.evidence.as_ref(), query)?
        {
            if let Some(span) = &mut span {
                span.event(Event::RootReadmeAuthoritySelected);
                span.retrieval_counts(sources.counts(sources.order.len()));
            }
            return Ok(Evidence::new(
                query,
                metadata,
                sources,
                Mode::Bm25,
                Vec::new(),
                Pipeline::default(),
            ));
        }
        let candidates = search(answers, query, request, metadata, reformulate)?;
        request.check_cancelled()?;
        candidates.assemble(answers, query, selected, metadata, span.as_deref_mut())
    })();
    if let Some(span) = span {
        span.finish(result.is_ok());
    }
    result
}

fn search(
    answers: &Answers,
    query: &SearchQuery,
    request: &Request<'_>,
    metadata: &AnswerRequest<'_>,
    reformulate: bool,
) -> Result<Candidates, AnswerError> {
    let mut fallback = None;
    if let Some(retrieval) = &answers.retrieval {
        let inspect = metadata.inspect_pipeline;
        let result = retrieval.search_ranked(
            query,
            Mode::Hybrid,
            metadata.observer.is_some() || inspect,
            inspect,
            || {
                if !reformulate {
                    return None;
                }
                request
                    .search_formulation(query.original(), Duration::from_secs(3))
                    .ok()
                    .flatten()
            },
        );
        request.check_cancelled()?;
        match result {
            Ok(search) => {
                return Ok(Candidates {
                    mode: Mode::Hybrid,
                    search,
                    fallback: None,
                });
            }
            Err(error) => {
                fallback = Some(match error {
                    RetrievalError::Disabled => Event::EmbeddingIndexDisabled,
                    RetrievalError::Incomplete => Event::EmbeddingIndexIncomplete,
                    RetrievalError::Runtime => Event::EmbeddingWorkerUnavailable,
                    RetrievalError::Busy => Event::EmbeddingWorkerBusy,
                    _ => return Err(AnswerError::Storage),
                });
            }
        }
    }
    let original = answers
        .repository
        .search(query)
        .map_err(|_| AnswerError::Storage)?;
    Ok(Candidates {
        mode: Mode::Bm25,
        search: RankedSearch {
            original,
            auxiliary: Vec::new(),
            fusion: None,
            embedding: None,
        },
        fallback,
    })
}

impl Candidates {
    fn assemble(
        self,
        answers: &Answers,
        query: &SearchQuery,
        selected: Option<&actions::Selection<'_>>,
        metadata: &AnswerRequest<'_>,
        span: Option<&mut (dyn Observation + 'static)>,
    ) -> Result<Evidence, AnswerError> {
        let RankedSearch {
            original,
            auxiliary,
            fusion,
            embedding,
        } = self.search;
        let formulated = !auxiliary.is_empty();
        let total = ranking::distinct_ranked_passages(&original, &auxiliary);
        let fusion_order =
            (metadata.inspect_pipeline && self.mode == Mode::Hybrid).then(|| original.clone());
        let mut excluded = metadata.include_model_context.then(Vec::new);
        let hits = ranking::merge_formulation(query, original, auxiliary, excluded.as_mut());
        let mut audit = Vec::new();
        if excluded.is_some() {
            audit.extend(
                hits.iter()
                    .enumerate()
                    .map(|(index, hit)| RankedCandidate::new(hit, index + 1)),
            );
        }

        let (code, extra) = prepare_context(
            answers.evidence.as_ref(),
            query,
            &hits,
            formulated,
            &mut audit,
            fusion_order.as_deref(),
            metadata.inspect_pipeline,
        )?;
        if let Some(excluded) = excluded {
            audit.extend(excluded);
        }
        let sources =
            mixed::Sources::discover(answers, query, code, selected, extra.implementation_lines)?;
        if let Some(span) = span {
            if let Some(event) = extra.event {
                span.event(event);
            }
            if let Some(fusion) = &fusion {
                span.fusion_ranking(fusion);
            }
            if let Some(reason) = self.fallback {
                span.event(reason);
            }
            span.retrieval_counts(sources.counts(total));
            span.event(match self.mode {
                Mode::Hybrid => Event::HybridSelected,
                Mode::Bm25 if self.fallback.is_some() => Event::Bm25Fallback,
                Mode::Bm25 => Event::Bm25Selected,
                Mode::Semantic => Event::SemanticSelected,
            });
            if formulated {
                span.event(Event::SearchFormulationRanked);
            }
            if sources.order.is_empty() {
                span.event(Event::NoEvidence);
            }
        }
        let pipeline = Pipeline {
            fusion,
            embedding,
            fallback: self.fallback.map(Event::name),
            ..Pipeline::default()
        };
        let mut evidence = Evidence::new(query, metadata, sources, self.mode, audit, pipeline);
        evidence.link_declaration = formulated && !ranking::asks_for_fixtures(query);
        Ok(evidence)
    }
}

impl Evidence {
    fn new(
        query: &SearchQuery,
        metadata: &AnswerRequest<'_>,
        sources: mixed::Sources,
        mode: Mode,
        audit: Vec<RankedCandidate>,
        pipeline: Pipeline,
    ) -> Self {
        let review = metadata.include_model_context.then(|| {
            let mut review = sources.review(query, audit, metadata.inspect_pipeline);
            review.pipeline = metadata.inspect_pipeline.then_some(pipeline);
            review
        });
        Self {
            mode,
            sources,
            review,
            link_declaration: false,
        }
    }
}

/// Select code evidence from a single ranked search, before mixing in history
/// or workflow runs. Uses the same published excerpts and selection as Answers.
///
/// # Errors
/// Returns an error if the evidence store cannot read the scoped source.
pub fn select_code_passages(
    store: &dyn EvidenceStore,
    query: &SearchQuery,
    hits: &[SearchHit],
) -> Result<Vec<Excerpt>, AnswerError> {
    prepare_context(store, query, hits, false, &mut [], None, false).map(|(code, _)| code)
}

fn prepare_context(
    store: &dyn EvidenceStore,
    query: &SearchQuery,
    hits: &[SearchHit],
    formulated: bool,
    audit: &mut [RankedCandidate],
    fusion: Option<&[SearchHit]>,
    capture: bool,
) -> Result<(Vec<Excerpt>, structure::Enrichment), AnswerError> {
    let mut pool = store.excerpts(hits, query.scope())?;
    inspect(audit, &pool, fusion, capture);
    anchors::prioritize(store, query, &mut pool)?;
    let extra = structure::enrich(store, query, &mut pool)?;
    let mut selected = selection::assemble(store, query, &pool, formulated)?;
    context::complete(query, &pool, &mut selected);
    Ok((selected, extra))
}

fn inspect(
    candidates: &mut [RankedCandidate],
    pool: &[Excerpt],
    fusion: Option<&[SearchHit]>,
    capture: bool,
) {
    for candidate in candidates {
        if capture {
            candidate.set_fusion_rank(fusion.and_then(|hits| {
                hits.iter()
                    .position(|hit| hit.same_evidence(&candidate.hit))
                    .map(|rank| rank + 1)
            }));
        }
        if let Some(excerpt) = pool
            .iter()
            .find(|e| candidate.hit.same_evidence(&e.evidence))
        {
            if capture {
                candidate.set_text(excerpt.text.clone());
            }
        } else {
            candidate.review.mark(Disposition::PassageUnavailable);
        }
    }
}
