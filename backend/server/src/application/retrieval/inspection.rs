use ctxfab_inference::{Embedding, EmbeddingError, Input};
use serde::Serialize;

use super::{Progress, VectorMatch};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EmbeddingCapture {
    profile: String,
    indexed: i64,
    total: i64,
    #[serde(flatten)]
    query: EmbeddingQuery,
    #[serde(skip_serializing_if = "Option::is_none")]
    reformulation: Option<EmbeddingQuery>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct EmbeddingQuery {
    input: String,
    vector: Vec<f32>,
    nearest: Vec<VectorMatch>,
}

impl EmbeddingCapture {
    pub(super) fn new(
        profile: String,
        progress: &Progress,
        query: EmbeddingQuery,
        reformulation: Option<EmbeddingQuery>,
    ) -> Self {
        Self {
            profile,
            indexed: progress.indexed,
            total: progress.total,
            query,
            reformulation,
        }
    }
}

impl EmbeddingQuery {
    pub(super) fn capture(
        query: &str,
        vector: &Embedding,
        nearest: Vec<VectorMatch>,
    ) -> Result<Self, EmbeddingError> {
        Ok(Self {
            input: Input::Query(query).qwen_text()?,
            vector: vector.values().to_vec(),
            nearest,
        })
    }
}
