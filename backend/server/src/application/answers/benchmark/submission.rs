use std::sync::Arc;

use serde::Deserialize;

use crate::{application::SearchQuery, domain::github::Error};

use super::{
    Answer, AnswerRequest, Answers, BenchmarkCorpus, BenchmarkError, BenchmarkReference,
    BenchmarkSearch, Retrieval,
    actions::{Key, Recorded},
    documents::{Document, Documents},
    storage::BenchmarkStorage,
};

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum SearchMode {
    #[default]
    Bm25,
    Hybrid,
}

pub(crate) enum SourceError {
    Invalid,
    NotLoaded,
    Load(Error),
    ActionNotFound,
    ActionStorage,
}

pub(crate) enum Corpus {
    Documents(Documents),
    Loaded(Arc<dyn BenchmarkCorpus>, SearchMode),
    Action(Box<Recorded>),
}

impl Corpus {
    pub(crate) async fn resolve(
        storage: &BenchmarkStorage,
        documents: Option<Vec<Document>>,
        reference: Option<BenchmarkReference>,
        action: Option<Key>,
        mode: SearchMode,
    ) -> Result<Self, SourceError> {
        match (documents, reference, action) {
            (Some(documents), None, None) if mode == SearchMode::Bm25 => {
                Documents::validate(documents)
                    .map(Self::Documents)
                    .ok_or(SourceError::Invalid)
            }
            (None, Some(reference), None) if reference.name().is_some() => storage
                .active(reference)
                .await
                .map_err(SourceError::Load)?
                .map(|store| Self::Loaded(store, mode))
                .ok_or(SourceError::NotLoaded),
            (None, None, Some(key)) if mode == SearchMode::Bm25 => key
                .resolve(storage)
                .await
                .map_err(|_| SourceError::ActionStorage)?
                .map(|recorded| Self::Action(Box::new(recorded)))
                .ok_or(SourceError::ActionNotFound),
            _ => Err(SourceError::Invalid),
        }
    }

    pub(crate) fn answer(
        self,
        answers: &Answers,
        storage: &BenchmarkStorage,
        retrieval: Option<&Retrieval>,
        query: SearchQuery,
        metadata: &AnswerRequest<'_>,
    ) -> Result<Answer, BenchmarkError> {
        let (store, mode, query) = match self {
            Self::Action(action) => {
                return action
                    .answer(answers, &query, metadata)
                    .map_err(BenchmarkError::Answer);
            }
            Self::Loaded(store, mode) => (store, mode, query.for_pinned_corpus()),
            Self::Documents(documents) => (
                documents.open(storage).map_err(BenchmarkError::Snapshot)?,
                SearchMode::Bm25,
                query,
            ),
        };
        let search = match mode {
            SearchMode::Bm25 => BenchmarkSearch::Bm25,
            SearchMode::Hybrid => BenchmarkSearch::Hybrid(retrieval),
        };
        answers.ask_benchmark_corpus(store, search, &query, metadata)
    }
}
