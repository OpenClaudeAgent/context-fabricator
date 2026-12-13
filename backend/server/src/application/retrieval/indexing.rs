use ctxfab_inference::Input;

use super::{EmbeddingProfile, Progress, Retrieval, RetrievalError};

const MIN_REBUILD_LIMIT: u16 = 1;
const MAX_REBUILD_LIMIT: u16 = 32;

pub(crate) const fn valid_rebuild_limit(limit: u16) -> bool {
    limit >= MIN_REBUILD_LIMIT && limit <= MAX_REBUILD_LIMIT
}

impl Retrieval {
    /// # Errors
    /// Returns a typed error if the index is unavailable.
    pub fn progress(&self) -> Result<Progress, RetrievalError> {
        self.profile_progress(&self.active_embedding()?)
    }

    fn profile_progress(&self, profile: &EmbeddingProfile) -> Result<Progress, RetrievalError> {
        if !self.index.state(&profile.id)?.enabled {
            let mut progress = self.index.progress(&profile.id, None)?;
            progress.state = "disabled";
            return Ok(progress);
        }
        if !profile.worker.is_ready() {
            return Ok(Progress::not_configured());
        }
        self.index.progress(&profile.id, None)
    }

    /// Processes at most one bounded rebuild batch. Persisted rows are usable after restart.
    ///
    /// # Errors
    /// Returns a typed error if a rebuild or inference cannot proceed.
    pub fn rebuild(&self, limit: u16) -> Result<Progress, RetrievalError> {
        let profile = self.active_embedding()?;
        self.rebuild_batch(&profile, limit.clamp(MIN_REBUILD_LIMIT, MAX_REBUILD_LIMIT))?;
        self.profile_progress(&profile)
    }

    /// Processes at most one passage without a full progress count.
    ///
    /// # Errors
    /// Returns a typed error if the worker, index, or rebuild admission is unavailable.
    pub fn rebuild_one(&self) -> Result<bool, RetrievalError> {
        self.rebuild_batch(&self.active_embedding()?, 1)
    }

    fn rebuild_batch(
        &self,
        profile: &EmbeddingProfile,
        limit: u16,
    ) -> Result<bool, RetrievalError> {
        self.ensure_embedding_available(profile)?;
        let _owner = self
            .rebuilding
            .try_lock()
            .map_err(|_| RetrievalError::Busy)?;
        let passages = self.index.pending(&profile.id, limit)?;
        let found = !passages.is_empty();
        for passage in passages {
            let vector = profile.worker.embed(Input::Passage {
                title: &passage.evidence.title,
                content: &passage.content,
            })?;
            self.index.save_vector(&profile.id, &passage, &vector)?;
        }
        Ok(found)
    }
}
