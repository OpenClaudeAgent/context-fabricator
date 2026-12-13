use std::sync::{Arc, Mutex};

use ctxfab_inference::Embedder;

use super::{Repository, Retrieval, RetrievalError, VectorIndex};

pub(super) type EmbeddingPreparation =
    dyn Fn(&str) -> Result<Box<dyn Send>, RetrievalError> + Send + Sync;
pub(super) type EmbeddingResolver = dyn Fn(&str) -> Option<EmbeddingProfile> + Send + Sync;

#[derive(Clone)]
pub(crate) struct EmbeddingProfile {
    pub id: String,
    pub worker: Arc<dyn Embedder>,
    pub state_changed: Option<Arc<dyn Fn(bool) + Send + Sync>>,
}

impl EmbeddingProfile {
    pub(super) fn notify(&self, enabled: bool) {
        if let Some(listener) = &self.state_changed {
            listener(enabled);
        }
    }
}

impl Retrieval {
    #[must_use]
    pub fn with_state_listener(mut self, listener: impl Fn(bool) + Send + Sync + 'static) -> Self {
        if let Ok(active) = self.active.get_mut() {
            active.state_changed = Some(Arc::new(listener));
        }
        self
    }

    #[must_use]
    pub(crate) fn with_profiles(
        mut self,
        resolve: impl Fn(&str) -> Option<EmbeddingProfile> + Send + Sync + 'static,
        prepare: impl Fn(&str) -> Result<Box<dyn Send>, RetrievalError> + Send + Sync + 'static,
        active: &str,
    ) -> Self {
        if let Some(selected) = resolve(active) {
            self.active = Mutex::new(selected);
        }
        self.resolve = Some(Arc::new(resolve));
        self.prepare = Some(Arc::new(prepare));
        self
    }

    pub(super) fn active_embedding(&self) -> Result<EmbeddingProfile, RetrievalError> {
        self.active
            .lock()
            .map(|active| active.clone())
            .map_err(|_| RetrievalError::Storage)
    }

    pub(super) fn ensure_embedding_available(
        &self,
        profile: &EmbeddingProfile,
    ) -> Result<(), RetrievalError> {
        if !self.index.state(&profile.id)?.enabled {
            return Err(RetrievalError::Disabled);
        }
        if !profile.worker.is_ready() {
            return Err(RetrievalError::Runtime);
        }
        Ok(())
    }

    pub(crate) fn for_corpus(
        &self,
        lexical: Arc<dyn Repository>,
        index: Arc<dyn VectorIndex>,
    ) -> Result<Self, RetrievalError> {
        let mut profile = self.active_embedding()?;
        self.ensure_embedding_available(&profile)?;
        profile.state_changed = None;
        Ok(Self {
            lexical,
            index,
            active: Mutex::new(profile),
            resolve: None,
            rebuilding: Mutex::new(()),
            index_transition: Mutex::new(()),
            prepare: None,
        })
    }

    // Keep the preparation lease alive until the selection transaction publishes the target.
    pub(in crate::application) fn prepare_embedding(
        &self,
        id: &str,
    ) -> Result<Option<Box<dyn Send>>, RetrievalError> {
        if self.active_embedding()?.id == id {
            return Ok(None);
        }
        self.prepare.as_ref().ok_or(RetrievalError::NotConfigured)?(id).map(Some)
    }
}
