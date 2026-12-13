use std::collections::BTreeSet;

// Version 1 is the serialized public answer. Decode its nested fields instead of
// trusting an arbitrary JSON object read from the database. Unknown fields are
// tolerated for forward compatibility, while required fields and types are not.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredAnswer {
    outcome: StoredOutcome,
    model: String,
    mode: StoredMode,
    text: Option<String>,
    citations: Vec<StoredCitation>,
    evidence_repository_ids: Vec<i64>,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
enum StoredOutcome {
    Answered,
    InsufficientEvidence,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum StoredMode {
    Bm25,
    Semantic,
    Hybrid,
    Selected,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredCitation {
    evidence: StoredEvidence,
    quote: String,
    line_url: Option<String>,
    comparison: Option<StoredComparison>,
    workflow_run: Option<StoredWorkflowRun>,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredEvidence {
    source: String,
    revision: String,
    kind: StoredKind,
    tracked_ref: Option<String>,
    title: String,
    access: StoredAccess,
    location: Option<crate::domain::corpus::snapshot::Location>,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum StoredKind {
    Current,
    History,
    Workflow,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum StoredAccess {
    Available,
    Retained,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredComparison {
    side: StoredSide,
    child: String,
    parent: String,
    change_index: u32,
    hunk_index: u32,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum StoredSide {
    Before,
    After,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredWorkflowRun {
    repository_id: i64,
    workflow_id: i64,
    run_id: i64,
    attempt: u32,
    run_url: String,
    reported_head: String,
    commit_provenance: String,
}
pub(super) fn valid_answer(value: &serde_json::Value) -> bool {
    let Ok(answer) = serde_json::from_value::<StoredAnswer>(value.clone()) else {
        return false;
    };
    // These fields are read to validate their types; empty values are not ruled
    // out by the serialized format and may occur in older valid answers.
    let _ = (&answer.outcome, &answer.model, &answer.mode, &answer.text);
    let unique_owners: BTreeSet<_> = answer.evidence_repository_ids.iter().copied().collect();
    answer.citations.len() <= 5
        && unique_owners.len() == answer.evidence_repository_ids.len()
        && unique_owners.iter().all(|id| *id > 0)
        && answer.citations.iter().all(|citation| {
            let evidence = &citation.evidence;
            let _ = (
                &evidence.source,
                &evidence.revision,
                &evidence.kind,
                &evidence.tracked_ref,
                &evidence.title,
                &evidence.access,
                &citation.line_url,
            );
            let comparison_valid = citation.comparison.as_ref().is_none_or(|comparison| {
                let _ = (
                    &comparison.side,
                    &comparison.child,
                    &comparison.parent,
                    comparison.change_index,
                    comparison.hunk_index,
                );
                true
            });
            let workflow_valid = citation.workflow_run.as_ref().is_none_or(|run| {
                let _ = (&run.run_url, &run.reported_head, &run.commit_provenance);
                run.repository_id > 0 && run.workflow_id > 0 && run.run_id > 0 && run.attempt > 0
            });
            let location_valid = evidence.location.as_ref().is_none_or(|location| {
                location.start_byte < location.end_byte
                    && location.start_line > 0
                    && location.start_line <= location.end_line
            });
            !citation.quote.is_empty() && comparison_valid && workflow_valid && location_valid
        })
}
