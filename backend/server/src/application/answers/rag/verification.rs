//! A draft may be published only after its citations reopen against admitted sources.
use super::synthesis::PassageAnswer;
use crate::application::answers::{
    Answer, AnswerError, AnswerLanguage, AnswerPhase, AnswerRequest, Answers, Citation, Event,
    EvidenceReview, GenerationEvidence, ModelContext, SearchQuery, Stage, answer_language,
    evidence_review::{AttemptOutcome, ProofAttempt, ProofTrace, Publication},
    history, mixed, observe_generation, quantities,
};
use ctxfab_inference::generation::{
    Draft, GenerationAttempt, GenerationError, GenerationResult, Request,
};
use std::path::Path;

enum PassageRepair {
    Completed(Box<GenerationResult<Draft>>, Option<Vec<Citation>>),
    Stopped(AttemptOutcome),
}

impl Answers {
    pub(super) fn finish_passage_answer(
        &self,
        query: &SearchQuery,
        request: &Request<'_>,
        metadata: &AnswerRequest<'_>,
        mut result: GenerationResult<Draft>,
        passage: PassageAnswer,
    ) -> Result<Answer, AnswerError> {
        let PassageAnswer {
            mut answer,
            mut sources,
            language,
        } = passage;
        let admitted = sources.apply_packing(&result, answer.evidence_review.as_mut());
        let mut citations =
            self.verify_passage_draft(&sources, query, admitted, &result.draft, metadata)?;
        let mut proof = answer
            .evidence_review
            .as_ref()
            .filter(|review| review.capturing())
            .map(|_| ProofTrace {
                initial: ProofAttempt::completed(&mut result, citations.is_some()),
                repair: None,
                publication: Publication::Withheld,
            });
        if citations.is_none() {
            if let Some(located) = sources.comparison_candidate(admitted, &result.draft) {
                return self
                    .compare_discovered_history(
                        query,
                        history::Selection {
                            scope: &located.scope,
                            child: &located.child,
                        },
                        std::slice::from_ref(&located.pair),
                        request,
                        metadata,
                    )
                    .map(|mut comparison| {
                        comparison.journal_repository_ids = answer.journal_repository_ids;
                        comparison
                    });
            }
            let retry_abstention = metadata.review_evidence
                && sources.ordinary_current()
                && result.draft.answer.trim().is_empty();
            let retry_citations = !result.draft.answer.trim().is_empty()
                && !result.draft.citations.is_empty()
                && result
                    .draft
                    .citations
                    .iter()
                    .all(|citation| (1..=admitted).contains(&citation.passage));
            if retry_abstention || retry_citations {
                let repair = self
                    .repair_passage_draft(&sources, query, &result, language, request, metadata)?;
                let reached = match repair {
                    PassageRepair::Completed(mut repaired, verified) => {
                        let reached = proof
                            .as_ref()
                            .map(|_| ProofAttempt::completed(&mut repaired, verified.is_some()));
                        if verified.is_some() {
                            result = *repaired;
                            citations = verified;
                        }
                        reached
                    }
                    PassageRepair::Stopped(outcome) => {
                        proof.as_ref().map(|_| ProofAttempt::stopped(outcome))
                    }
                };
                if let Some(proof) = &mut proof {
                    proof.repair = reached;
                }
            }
        }
        Ok(publish_passage_answer(
            answer, &result, proof, admitted, language, citations, &sources,
        ))
    }

    fn repair_passage_draft(
        &self,
        sources: &mixed::Sources,
        query: &SearchQuery,
        initial: &GenerationResult<Draft>,
        language: AnswerLanguage,
        request: &Request<'_>,
        metadata: &AnswerRequest<'_>,
    ) -> Result<PassageRepair, AnswerError> {
        let admitted = initial.evidence_count;
        let Some(prompt) = sources.repair_input(
            query,
            answer_language(language),
            initial,
            metadata.review_evidence,
        ) else {
            return Ok(PassageRepair::Stopped(AttemptOutcome::NoUsablePrompt));
        };
        let attempt = observe_generation(
            metadata.observer,
            metadata.trace,
            GenerationEvidence::Passages,
            |record| request.repair_citations(admitted, prompt, record),
        );
        let result = match attempt {
            Ok(GenerationAttempt::Completed(result)) => result,
            Ok(GenerationAttempt::WithoutDraft(stop)) => {
                return Ok(PassageRepair::Stopped(stop.into()));
            }
            Err(AnswerError::Generation(error)) => {
                let outcome = match error {
                    GenerationError::Deadline => AttemptOutcome::Deadline,
                    GenerationError::Runtime => AttemptOutcome::WorkerUnavailable,
                    GenerationError::Busy => AttemptOutcome::WorkerBusy,
                    GenerationError::Output => AttemptOutcome::InvalidOutput,
                    error => return Err(error.into()),
                };
                return Ok(PassageRepair::Stopped(outcome));
            }
            Err(error) => return Err(error),
        };
        let citations =
            self.verify_passage_draft(sources, query, admitted, &result.draft, metadata)?;
        Ok(PassageRepair::Completed(Box::new(result), citations))
    }

    fn verify_passage_draft(
        &self,
        sources: &mixed::Sources,
        query: &SearchQuery,
        admitted: usize,
        draft: &Draft,
        metadata: &AnswerRequest<'_>,
    ) -> Result<Option<Vec<Citation>>, AnswerError> {
        (metadata.report_phase)(AnswerPhase::Verifying);
        let verification = metadata
            .observer
            .map(|observer| observer.start(Stage::AnswerValidation, metadata.trace));
        let citations = sources.validate(self, admitted, draft, query.scope());
        if let Some(mut verification) = verification {
            if let Ok(citations) = &citations {
                verification.event(if citations.is_some() {
                    Event::CitationsVerified
                } else {
                    Event::CitationsRejected
                });
            }
            verification.finish(matches!(citations, Ok(Some(_))));
        }
        citations
    }
}

fn publish_passage_answer(
    mut answer: Answer,
    result: &GenerationResult<Draft>,
    mut proof: Option<ProofTrace>,
    admitted: usize,
    language: AnswerLanguage,
    citations: Option<Vec<Citation>>,
    sources: &mixed::Sources,
) -> Answer {
    if let Some(capture) = answer
        .evidence_review
        .as_mut()
        .and_then(|review| review.pipeline.as_mut())
    {
        answer.model_context = ModelContext::from_completion(result.completion_prompt.as_deref());
        capture
            .completion_input
            .clone_from(&result.completion_prompt);
        capture.draft = Some(result.draft.clone());
        if let Some(proof) = &mut proof
            && citations.is_some()
        {
            proof.publication = Publication::Published;
        }
        capture.proof = proof;
        capture
            .proposed_line_citations
            .clone_from(&result.proposed_line_citations);
    }
    let Some(citations) = citations else {
        if let Some(review) = &mut answer.evidence_review {
            review.unverified(
                admitted,
                &result
                    .draft
                    .citations
                    .iter()
                    .map(|citation| citation.passage),
            );
        }
        return answer;
    };
    answer.model_context = ModelContext::from_completion(result.completion_prompt.as_deref());
    if let Some(review) = answer
        .evidence_review
        .as_mut()
        .filter(|review| review.capturing())
    {
        review.verified(admitted, &result.draft);
    }
    answer_from_citations(
        answer,
        &result.draft,
        language,
        citations,
        sources.repository_ids(admitted),
    )
}

pub(super) fn answer_from_citations(
    mut empty: Answer,
    draft: &Draft,
    language: AnswerLanguage,
    citations: Vec<Citation>,
    evidence_repository_ids: Vec<i64>,
) -> Answer {
    let rust_quotes = citations.iter().filter_map(|citation| {
        let location = citation.evidence.location.as_ref()?;
        let rust = Path::new(&location.path)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("rs"));
        (citation.evidence.kind == "current" && rust).then_some(citation.quote.as_str())
    });
    empty.evidence_review = empty
        .evidence_review
        .take()
        .filter(EvidenceReview::capturing);
    Answer {
        outcome: "answered",
        text: Some(quantities::with_verified_unit(
            &draft.answer,
            language,
            rust_quotes,
        )),
        citations,
        evidence_repository_ids,
        ..empty
    }
}
