use super::{IndexDeletion, IndexState, Retrieval, RetrievalError};

impl Retrieval {
    /// # Errors
    /// Returns an error if the index state is unavailable.
    pub fn index_state(&self) -> Result<IndexState, RetrievalError> {
        self.index.state(&self.active_embedding()?.id)
    }
    /// # Errors
    /// Returns an error if the state transition cannot be committed.
    pub fn set_index_enabled(&self, enabled: bool) -> Result<IndexState, RetrievalError> {
        let _transition = self
            .index_transition
            .lock()
            .map_err(|_| RetrievalError::Storage)?;
        self.set_index_policy(enabled)
    }

    pub(in crate::application) fn complete_setup_index(
        &self,
        target: &str,
        commit: impl FnOnce(&str, &str) -> Result<Option<IndexState>, RetrievalError>,
    ) -> Result<bool, RetrievalError> {
        let _transition = self
            .index_transition
            .lock()
            .map_err(|_| RetrievalError::Storage)?;
        let mut active = self.active.lock().map_err(|_| RetrievalError::Storage)?;
        let next = if active.id == target {
            None
        } else {
            Some(
                self.resolve
                    .as_ref()
                    .and_then(|resolve| resolve(target))
                    .ok_or(RetrievalError::NotConfigured)?,
            )
        };
        let Some(state) = commit(&active.id, target)? else {
            return Ok(false);
        };
        if let Some(next) = next {
            active.notify(false);
            *active = next;
        }
        active.notify(state.enabled);
        Ok(true)
    }

    fn set_index_policy(&self, enabled: bool) -> Result<IndexState, RetrievalError> {
        let profile = self.active_embedding()?;
        let state = self.index.set_enabled(&profile.id, enabled)?;
        profile.notify(enabled);
        Ok(state)
    }
    /// # Errors
    /// Returns an error if the index deletion cannot be committed.
    pub fn delete_index(&self) -> Result<IndexDeletion, RetrievalError> {
        let _transition = self
            .index_transition
            .lock()
            .map_err(|_| RetrievalError::Storage)?;
        let profile = self.active_embedding()?;
        let result = self.index.delete_index(&profile.id)?;
        profile.notify(false);
        Ok(result)
    }
}
