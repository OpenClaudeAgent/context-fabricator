use std::sync::Arc;

use serde::Deserialize;

use crate::domain::corpus::snapshot::SnapshotError;

use super::{BenchmarkCorpus, storage::BenchmarkStorage};

const MAX_FILES: usize = 64;
const MAX_TOTAL_TEXT_BYTES: usize = 512 * 1024;
const MAX_FILE_BYTES: usize = 256 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Document {
    path: String,
    text: String,
}

pub(crate) struct Documents(Vec<Document>);

impl Documents {
    pub(crate) fn validate(mut documents: Vec<Document>) -> Option<Self> {
        valid(&mut documents).then_some(Self(documents))
    }

    pub(crate) fn open(
        &self,
        storage: &BenchmarkStorage,
    ) -> Result<Arc<dyn BenchmarkCorpus>, SnapshotError> {
        let input: Vec<_> = self
            .0
            .iter()
            .map(|d| (d.path.as_str(), d.text.as_str()))
            .collect();
        storage.temporary(&input)
    }
}

fn valid(documents: &mut [Document]) -> bool {
    if documents.is_empty() || documents.len() > MAX_FILES {
        return false;
    }
    documents.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    documents
        .windows(2)
        .all(|pair| pair[0].path != pair[1].path)
        && documents.iter().all(|d| {
            d.path.len() <= 1024
                && !d
                    .path
                    .split('/')
                    .any(|part| matches!(part, "" | "." | ".."))
                && !d.path.chars().any(char::is_control)
                && d.text.len() <= MAX_FILE_BYTES
                && !d.text.trim().is_empty()
                && !d.text.contains('\0')
        })
        && documents.iter().map(|d| d.text.len()).sum::<usize>() <= MAX_TOTAL_TEXT_BYTES
}
