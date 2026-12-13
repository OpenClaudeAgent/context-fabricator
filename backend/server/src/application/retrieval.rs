use std::sync::{Arc, Mutex};

use ctxfab_inference::{Embedder, EmbeddingError};
use serde::{Deserialize, Serialize};

use super::{SearchHit, SearchQuery, ports::Repository, telemetry::FusionRanking};

mod benchmark;
pub(crate) mod declarations;
mod index;
mod index_control;
mod indexing;
mod inspection;
mod profiles;
mod ranking;
mod search;

pub use index::{
    IndexDeletion, IndexState, Passage, Progress, VectorIndex, VectorMatch, VectorRanking,
};

pub(crate) use indexing::valid_rebuild_limit;
pub(crate) use inspection::EmbeddingCapture;
pub(crate) use profiles::EmbeddingProfile;
use profiles::{EmbeddingPreparation, EmbeddingResolver};
pub(crate) use search::{SearchError, search_request};

/// Maximum candidates per retrieval channel and after fusion, before evidence selection.
pub const MAX_RESULTS: usize = 50;

pub(crate) struct RankedSearch {
    pub original: Vec<SearchHit>,
    pub auxiliary: Vec<SearchHit>,
    pub fusion: Option<FusionRanking>,
    pub embedding: Option<EmbeddingCapture>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Bm25,
    Semantic,
    Hybrid,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum RetrievalError {
    #[error("The local embedding runtime is not configured.")]
    NotConfigured,
    #[error("The local embedding runtime is unavailable.")]
    Runtime,
    #[error("The local embedding index is disabled.")]
    Disabled,
    #[error("The local embedding index is incomplete for the active profile.")]
    Incomplete,
    #[error("The local embedding runtime or rebuild is busy.")]
    Busy,
    #[error("The GitHub logical storage limit blocks this embedding write.")]
    StorageLimit,
    #[error("The local embedding index could not be read or saved.")]
    Storage,
    #[error("The embedding vector is incompatible with the active profile.")]
    Vector,
    #[error("A source passage exceeds the embedding profile input budget.")]
    PassageTooLarge,
}

impl From<EmbeddingError> for RetrievalError {
    fn from(error: EmbeddingError) -> Self {
        match error {
            EmbeddingError::Runtime => Self::Runtime,
            EmbeddingError::Busy => Self::Busy,
            EmbeddingError::Vector => Self::Vector,
            EmbeddingError::PassageTooLarge => Self::PassageTooLarge,
        }
    }
}

pub struct Retrieval {
    lexical: Arc<dyn Repository>,
    index: Arc<dyn VectorIndex>,
    active: Mutex<EmbeddingProfile>,
    resolve: Option<Arc<EmbeddingResolver>>,
    rebuilding: Mutex<()>,
    index_transition: Mutex<()>,
    prepare: Option<Arc<EmbeddingPreparation>>,
}

impl Retrieval {
    #[must_use]
    pub fn new(
        lexical: Arc<dyn Repository>,
        index: Arc<dyn VectorIndex>,
        embedder: Arc<dyn Embedder>,
        profile: &'static str,
    ) -> Self {
        Self {
            lexical,
            index,
            active: Mutex::new(EmbeddingProfile {
                id: profile.to_owned(),
                worker: embedder,
                state_changed: None,
            }),
            resolve: None,
            rebuilding: Mutex::new(()),
            index_transition: Mutex::new(()),
            prepare: None,
        }
    }
}
