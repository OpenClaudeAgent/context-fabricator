use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use super::{BenchmarkCorpus, BenchmarkReference, downloads::ActionDownloadStore};
use crate::{
    application::github::current::Objects,
    domain::{corpus::snapshot::SnapshotError, github::Error},
};

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CorpusInfo {
    #[serde(flatten)]
    pub reference: BenchmarkReference,
    pub files: usize,
    pub bytes: usize,
}

#[derive(Clone)]
pub struct LoadedCorpus {
    pub store: Arc<dyn BenchmarkCorpus>,
    pub info: CorpusInfo,
    pub embedding_admission: Arc<Mutex<()>>,
}

#[derive(Serialize)]
pub struct CorpusEntry {
    #[serde(flatten)]
    pub info: CorpusInfo,
    pub active: bool,
}

pub trait CorpusCache: Send + Sync {
    /// # Errors
    /// Returns an error when stored corpus metadata or its directory cannot be read.
    fn list(&self) -> Result<Vec<CorpusEntry>, Error>;

    /// # Errors
    /// Returns an error when a saved corpus cannot be opened or activated.
    fn get(
        &mut self,
        reference: &BenchmarkReference,
        activate: bool,
    ) -> Result<Option<&LoadedCorpus>, Error>;

    /// # Errors
    /// Returns an error when the pinned corpus cannot be imported.
    fn import(
        &mut self,
        reference: BenchmarkReference,
        objects: &dyn Objects,
    ) -> Result<CorpusInfo, Error>;

    /// # Errors
    /// Returns an error when the deactivation marker cannot be persisted.
    fn deactivate(&mut self, reference: &BenchmarkReference) -> Result<(), Error>;
}

type TemporaryCorpus = fn(&[(&str, &str)]) -> Result<Arc<dyn BenchmarkCorpus>, SnapshotError>;

#[derive(Clone)]
pub struct BenchmarkStorage {
    pub(super) cache: Arc<Mutex<Box<dyn CorpusCache>>>,
    temporary: TemporaryCorpus,
    pub(super) actions: Option<Arc<dyn ActionDownloadStore>>,
}

impl BenchmarkStorage {
    pub(crate) fn temporary(
        &self,
        documents: &[(&str, &str)],
    ) -> Result<Arc<dyn BenchmarkCorpus>, SnapshotError> {
        (self.temporary)(documents)
    }

    #[must_use]
    pub fn new(cache: impl CorpusCache + 'static, temporary: TemporaryCorpus) -> Self {
        Self {
            cache: Arc::new(Mutex::new(Box::new(cache))),
            temporary,
            actions: None,
        }
    }

    #[must_use]
    pub fn with_action_downloads(mut self, store: impl ActionDownloadStore + 'static) -> Self {
        self.actions = Some(Arc::new(store));
        self
    }
}
