use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::domain::github::{RepositoryName, source::valid_object_id};

use super::{Answer, AnswerError, AnswerRequest, Answers, EvidenceStore};
use crate::application::{
    SearchQuery,
    ports::Repository,
    retrieval::{Retrieval, RetrievalError, VectorIndex},
};

pub(crate) mod actions;
pub(crate) mod corpora;
pub(crate) mod documents;
pub mod downloads;
pub(crate) mod preparation;
pub mod storage;
pub(crate) mod submission;

#[derive(Clone, Deserialize, PartialEq, Eq, Hash, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BenchmarkReference {
    repository: String,
    pub(crate) revision: String,
}

impl BenchmarkReference {
    #[must_use]
    pub fn sort_key(&self) -> (&str, &str) {
        (&self.repository, &self.revision)
    }

    pub(crate) fn name(&self) -> Option<RepositoryName<'_>> {
        let name = RepositoryName::parse(&self.repository).ok()?;
        (valid_object_id(&self.revision)
            && self.repository.split_once('/') == Some((name.owner, name.name)))
        .then_some(name)
    }
}

pub trait BenchmarkCorpus: Repository + EvidenceStore + VectorIndex {}

impl<T: Repository + EvidenceStore + VectorIndex> BenchmarkCorpus for T {}

#[derive(Clone, Copy)]
pub(crate) enum BenchmarkSearch<'a> {
    Bm25,
    Hybrid(Option<&'a Retrieval>),
}

pub(crate) enum BenchmarkError {
    Snapshot(crate::domain::corpus::snapshot::SnapshotError),
    Retrieval(RetrievalError),
    Answer(AnswerError),
}

impl Answers {
    pub(crate) fn ask_benchmark_corpus(
        &self,
        corpus: Arc<dyn BenchmarkCorpus>,
        search: BenchmarkSearch<'_>,
        query: &SearchQuery,
        metadata: &AnswerRequest<'_>,
    ) -> Result<Answer, BenchmarkError> {
        let retrieval = match search {
            BenchmarkSearch::Bm25 => None,
            BenchmarkSearch::Hybrid(retrieval) => Some(Arc::new(
                retrieval
                    .ok_or(RetrievalError::NotConfigured)
                    .and_then(|retrieval| retrieval.for_corpus(corpus.clone(), corpus.clone()))
                    .and_then(Retrieval::ready_for_benchmark)
                    .map_err(BenchmarkError::Retrieval)?,
            )),
        };
        Self::new(corpus.clone(), corpus, retrieval, self.generation.clone())
            .ask(query, metadata)
            .map_err(BenchmarkError::Answer)
    }
}
