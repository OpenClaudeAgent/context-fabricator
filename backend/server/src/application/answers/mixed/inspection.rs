use crate::application::telemetry::RetrievalCounts;

use super::{ContextScope, SearchQuery, Source, Sources};
use crate::application::answers::evidence_review::{
    self, Candidate, EvidenceReview, RankedCandidate,
};

impl Sources {
    pub(in crate::application::answers) fn review(
        &self,
        query: &SearchQuery,
        mut ranked: Vec<RankedCandidate>,
        inspect: bool,
    ) -> EvidenceReview {
        use evidence_review::Source as Searched;
        let mut review = EvidenceReview::new(query);
        review.search(
            Searched::LocalPassages,
            if self.context_scope == ContextScope::RootReadme {
                self.code.len()
            } else {
                ranked.len()
            },
            (self.context_scope == ContextScope::RootReadme)
                .then(|| "published root README".to_owned()),
        );
        if self.searched_history {
            review.search(Searched::GitHubHistory, self.changes.len(), None);
        }
        if self.searched_actions {
            review.search(Searched::GitHubActions, self.runs.len(), None);
        }
        for (index, excerpt) in self.code.iter().enumerate() {
            if let Some(existing) = ranked
                .iter_mut()
                .find(|candidate| candidate.hit.same_evidence(&excerpt.evidence))
            {
                existing.review.preview(&excerpt.text);
                if let Some(slot) = self.slot(Source::Code(index)) {
                    existing.review.propose(slot);
                }
            } else {
                let mut candidate = Candidate::passage(&excerpt.evidence, None);
                candidate.preview(&excerpt.text);
                if self.context_scope != ContextScope::RootReadme {
                    candidate.mark_context_added();
                }
                if inspect {
                    candidate.capture_source(&excerpt.evidence, excerpt.text.clone());
                }
                if let Some(slot) = self.slot(Source::Code(index)) {
                    candidate.propose(slot);
                }
                review.add(candidate);
            }
        }
        review.extend(ranked.into_iter().map(|candidate| candidate.review));
        for (index, change) in self.changes.iter().enumerate() {
            let mut candidate = change.pair.review_candidate(&change.child);
            if let Some(slot) = self.slot(Source::Change(index)) {
                candidate.propose(slot);
            }
            review.add(candidate);
        }
        for (index, run) in self.runs.iter().enumerate() {
            let mut candidate = run.observation.review_candidate();
            if let Some(slot) = self.slot(Source::Run(index)) {
                candidate.propose(slot);
            }
            review.add(candidate);
        }
        review
    }

    pub(in crate::application::answers) fn counts(
        &self,
        passage_candidates: usize,
    ) -> RetrievalCounts {
        let count = |value| u16::try_from(value).unwrap_or(u16::MAX);
        RetrievalCounts {
            passage_candidates: Some(count(passage_candidates)),
            history_pairs: self.searched_history.then(|| count(self.changes.len())),
            workflow_attempts: self.searched_actions.then(|| count(self.runs.len())),
            proposed_sources: count(self.order.len()),
        }
    }

    fn slot(&self, source: Source) -> Option<usize> {
        self.order
            .iter()
            .position(|entry| *entry == source)
            .map(|index| index + 1)
    }
}
