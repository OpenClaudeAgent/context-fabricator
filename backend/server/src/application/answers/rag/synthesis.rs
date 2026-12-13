//! Synthesize an answer from the admitted sources. Source-specific proofs may
//! abstain, in which case the original ranked evidence remains available.
use super::{Evidence, retrieve, verification::answer_from_citations};
use crate::application::answers::{
    Answer, AnswerError, AnswerLanguage, AnswerPhase, AnswerRequest, Answers, GenerationEvidence,
    SearchQuery, actions, mixed, observe_generation, proof,
};
use ctxfab_inference::generation::{GenerationAttempt, Request};
use whichlang::Lang;

pub(super) struct PassageAnswer {
    pub(super) answer: Answer,
    pub(super) sources: mixed::Sources,
    pub(super) language: AnswerLanguage,
}

impl Answers {
    pub(in crate::application::answers) fn answer_passages(
        &self,
        query: &SearchQuery,
        request: &Request<'_>,
        metadata: &AnswerRequest<'_>,
        detected: Option<Lang>,
        selected: Option<&actions::Selection<'_>>,
    ) -> Result<Answer, AnswerError> {
        let (observer, trace) = (metadata.observer, metadata.trace);
        let reformulate = detected.is_some_and(|language| language != Lang::Eng);
        let Evidence {
            mode,
            sources,
            review: evidence_review,
            link_declaration,
        } = retrieve(self, query, request, metadata, reformulate, selected)?;
        let mut empty = Answer::withheld(
            request,
            mode.into(),
            evidence_review,
            sources.repository_ids(sources.order.len()),
        );
        if sources.order.is_empty() || sources.missing_required_attempt() {
            return Ok(empty);
        }

        let (language, language_instruction) = self.response_language(detected)?;
        let attempted_pair = if link_declaration && let Some(head) = sources.current_code_head() {
            match self.prove_linked(query, request, head, language_instruction, metadata)? {
                proof::Outcome::Verified(proof) => {
                    empty.model_context = proof.model_context;
                    return Ok(answer_from_citations(
                        empty,
                        &proof.draft,
                        language,
                        proof.citations,
                        vec![proof.repository_id],
                    ));
                }
                proof::Outcome::Invalidated => {
                    if let Some(review) = &mut empty.evidence_review {
                        review.invalidated();
                    }
                    return Ok(empty);
                }
                proof::Outcome::Skipped => false,
                proof::Outcome::Unsupported => true,
            }
        } else {
            false
        };
        (metadata.report_phase)(AnswerPhase::Generating);
        let generated =
            observe_generation(observer, trace, GenerationEvidence::Passages, |record| {
                request.generate_with_packing(
                    sources.passage_packing(),
                    attempted_pair,
                    record,
                    |count, prefix| {
                        sources.prompt(
                            query,
                            language_instruction,
                            count,
                            prefix,
                            metadata.review_evidence,
                        )
                    },
                )
            })?;
        let result = match generated {
            GenerationAttempt::Completed(result) => result,
            GenerationAttempt::WithoutDraft(stop) => return Ok(empty.passage_stopped(stop)),
        };
        self.finish_passage_answer(
            query,
            request,
            metadata,
            result,
            PassageAnswer {
                answer: empty,
                sources,
                language,
            },
        )
    }
}
