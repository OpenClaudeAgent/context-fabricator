use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use sha2::{Digest, Sha256};

use super::{
    super::benchmark_files::{ActionFiles, hex},
    SqliteStore,
};
use crate::{
    application::{
        answers::benchmark::{BenchmarkCorpus, storage::BenchmarkStorage},
        ports::SnapshotStore,
    },
    domain::corpus::snapshot::{File, Plan, SnapshotError},
};

mod cache;
mod reference;

#[must_use]
pub fn benchmark_storage(root: Option<PathBuf>) -> BenchmarkStorage {
    let actions = root.as_ref().map(|root| root.join("actions"));
    let storage = BenchmarkStorage::new(cache::Cache::new(root), temporary_corpus);
    match actions {
        Some(root) => storage.with_action_downloads(ActionFiles { root }),
        None => storage,
    }
}

const COLLECTION: &str = "benchmark";
const REF: &str = "refs/heads/benchmark";

pub(in crate::adapters) fn temporary_corpus(
    documents: &[(&str, &str)],
) -> Result<Arc<dyn BenchmarkCorpus>, SnapshotError> {
    let store = SqliteStore::open(Path::new(":memory:")).map_err(|_| SnapshotError::Storage)?;
    let hashes: Vec<_> = documents
        .iter()
        .map(|d| hex(&Sha256::digest(d.1.as_bytes())))
        .collect();
    let mut digest = Sha256::new();
    for (document, hash) in documents.iter().zip(&hashes) {
        digest.update(document.0.as_bytes());
        digest.update([0]);
        digest.update(hash.as_bytes());
    }
    let revision = hex(&digest.finalize());
    let snapshot = store.begin_snapshot(&Plan {
        collection: COLLECTION,
        generation: 0,
        predecessor: None,
        revision: &revision,
        tracked_ref: REF,
    })?;
    let identities: Vec<_> = documents
        .iter()
        .map(|document| format!("benchmark:{}", document.0))
        .collect();
    let files: Vec<_> = documents
        .iter()
        .zip(hashes.iter().zip(&identities))
        .map(|(document, (blob, source))| File {
            source,
            path: document.0,
            blob,
            file_url: "https://benchmark.invalid/",
            text: Some(document.1),
        })
        .collect();
    store.append_snapshot(snapshot.id, 0, None, &files)?;
    store.publish_snapshot(snapshot.id)?;
    Ok(Arc::new(store))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::{
        SearchQuery,
        retrieval::{Mode, Retrieval, RetrievalError},
    };
    use ctxfab_inference::{DIMENSIONS, Embedder, Embedding, EmbeddingError, Input};

    struct FixtureEmbedder;

    impl Embedder for FixtureEmbedder {
        fn embed(&self, _: Input<'_>) -> Result<Embedding, EmbeddingError> {
            let mut vector = vec![0.0; DIMENSIONS];
            vector[0] = 1.0;
            Embedding::new(vector)
        }
    }

    #[test]
    fn benchmark_hybrid_uses_an_isolated_vector_index() -> Result<(), Box<dyn std::error::Error>> {
        let storage = benchmark_storage(None);
        let make_corpus = |path: &str, text: &str| storage.temporary(&[(path, text)]);
        let main = make_corpus("connected.rs", "Connected repository cache implementation.")?;
        let test = make_corpus("pinned.rs", "Pinned repository cache implementation.")?;
        let primary = Retrieval::new(main.clone(), main, Arc::new(FixtureEmbedder), "fixture");
        let scratch = primary.for_corpus(test.clone(), test.clone())?;
        assert!(matches!(
            scratch.ready_for_benchmark(),
            Err(RetrievalError::Incomplete)
        ));
        let rebuilt = primary
            .for_corpus(test.clone(), test.clone())?
            .rebuild_benchmark_batch()?;
        assert_eq!((rebuilt.indexed, rebuilt.total), (1, 1));
        let scratch = primary
            .for_corpus(test.clone(), test.clone())?
            .ready_for_benchmark()?;
        let query = SearchQuery::parse("cache implementation")?;
        let ranking = scratch.search_ranked(&query, Mode::Hybrid, true, true, || None)?;
        let capture = serde_json::to_value(ranking.embedding.ok_or("query vector")?)?;
        assert_eq!(
            capture["vector"].as_array().ok_or("vector")?.len(),
            DIMENSIONS
        );
        assert_eq!(
            capture["nearest"][0]["evidence"]["source"],
            "benchmark:pinned.rs"
        );
        assert_eq!(primary.progress()?.indexed, 0);
        primary.set_index_enabled(false)?;
        assert!(matches!(
            primary.for_corpus(test.clone(), test),
            Err(RetrievalError::Disabled)
        ));
        Ok(())
    }
}
