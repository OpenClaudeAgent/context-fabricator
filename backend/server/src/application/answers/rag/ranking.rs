//! Combine an optional search reformulation with the original search.
use super::{Disposition, RankedCandidate, SearchHit, SearchQuery};
use crate::application::answers::{MAX_SOURCES, evidence_review::Candidate};

pub(super) fn merge_formulation(
    query: &SearchQuery,
    original: Vec<SearchHit>,
    mut auxiliary: Vec<SearchHit>,
    mut excluded: Option<&mut Vec<RankedCandidate>>,
) -> Vec<SearchHit> {
    if auxiliary.is_empty() {
        return original;
    }
    if !asks_for_fixtures(query) {
        // An auxiliary search may contribute new evidence but must never
        // remove a passage retrieved for the user's original question.
        auxiliary.retain(|hit| {
            let fixture = is_fixture(hit) && !original.iter().any(|item| item.same_evidence(hit));
            if fixture
                && let Some(excluded) = &mut excluded
                && !excluded
                    .iter()
                    .any(|candidate| candidate.hit.same_evidence(hit))
            {
                let mut review = Candidate::passage(hit, None);
                review.mark(Disposition::FixtureExcluded);
                excluded.push(RankedCandidate {
                    hit: hit.clone(),
                    review,
                });
            }
            !fixture
        });
        if auxiliary.is_empty() {
            return original;
        }
    }
    let mut merged: Vec<SearchHit> = Vec::new();
    // Alternate the two retrievals, skipping files already represented. The
    // unmodified rankings remain available to backfill further distinct spans.
    for ranking in [auxiliary.as_slice(), original.as_slice()]
        .into_iter()
        .cycle()
        .take(MAX_SOURCES)
    {
        if let Some(hit) = ranking.iter().find(|hit| {
            !merged.iter().any(|seen| {
                seen.source == hit.source
                    && seen.revision == hit.revision
                    && seen.tracked_ref == hit.tracked_ref
            })
        }) {
            merged.push(hit.clone());
        }
    }
    for hit in original.into_iter().chain(auxiliary) {
        if !merged.iter().any(|previous| previous.same_evidence(&hit)) {
            merged.push(hit);
        }
    }
    merged
}

pub(super) fn distinct_ranked_passages(original: &[SearchHit], auxiliary: &[SearchHit]) -> usize {
    let mut distinct: Vec<&SearchHit> = Vec::new();
    for hit in original.iter().chain(auxiliary) {
        if !distinct
            .iter()
            .any(|candidate| candidate.same_evidence(hit))
        {
            distinct.push(hit);
        }
    }
    distinct.len()
}

pub(super) fn asks_for_fixtures(query: &SearchQuery) -> bool {
    query.terms().iter().any(|word| {
        [
            "test",
            "tests",
            "fixture",
            "fixtures",
            "mock",
            "mocks",
            "benchmark",
            "benchmarks",
        ]
        .iter()
        .any(|term| word.eq_ignore_ascii_case(term))
    })
}

pub(super) fn is_fixture(hit: &SearchHit) -> bool {
    hit.location.as_ref().is_some_and(|location| {
        let mut parts = location.path.split('/');
        parts.next_back();
        parts.any(|part| {
            [
                "test",
                "tests",
                "__tests__",
                "fixtures",
                "testdata",
                "benchmarks",
            ]
            .iter()
            .any(|name| part.eq_ignore_ascii_case(name))
        })
    })
}
