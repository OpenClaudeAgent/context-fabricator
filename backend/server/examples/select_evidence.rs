//! Replay frozen /v1/search results against an isolated, published SQLite snapshot.
//! Read JSON from stdin. No model worker, answers or relevance labels are involved.
use std::path::PathBuf;

use ctxfab_server::{
    adapters::outbound::sqlite::SqliteStore,
    application::{
        SearchHit, SearchQuery,
        answers::{EvidenceStore, select_code_passages},
    },
    domain::corpus::snapshot::Location,
};
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    id: String,
    database: PathBuf,
    repository: i64,
    branch: String,
    query: String,
    hits: Vec<Hit>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Hit {
    source: String,
    revision: String,
    tracked_ref: String,
    title: String,
    location: Location,
    kind: String,
    access: String,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cases: Vec<Case> = serde_json::from_reader(std::io::stdin().lock())?;
    let mut output = Vec::new();
    for case in cases {
        let query =
            SearchQuery::parse_scoped(&case.query, Some(case.repository), Some(case.branch))?;
        if !case.database.is_file()
            || case
                .hits
                .iter()
                .any(|h| h.access != "available" || h.kind != "current")
        {
            return Err("Expected a local database and available current-code hits".into());
        }
        let store = SqliteStore::open(&case.database)?;
        let hits: Vec<_> = case
            .hits
            .into_iter()
            .map(|h| SearchHit {
                source: h.source,
                revision: h.revision,
                kind: h.kind,
                tracked_ref: Some(h.tracked_ref),
                title: h.title,
                access: "available",
                location: Some(h.location),
            })
            .collect();
        let fetched = store.excerpts(&hits, query.scope())?;
        if fetched.len() != hits.len()
            || !fetched.iter().zip(&hits).all(|(p, h)| {
                p.repository_id == Some(case.repository) && p.evidence.same_evidence(h)
            })
        {
            return Err("Frozen search results do not match the published snapshot".into());
        }
        let selected = select_code_passages(&store, &query, &hits)?;
        let passages: Vec<_> = selected
            .iter()
            .map(|p| {
                json!({
                    "hit": p.evidence, "text": p.text,
                })
            })
            .collect();
        output.push(json!({"id": case.id, "passages": passages}));
    }
    serde_json::to_writer(std::io::stdout().lock(), &output)?;
    Ok(())
}
