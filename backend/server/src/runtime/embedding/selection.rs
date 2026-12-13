use std::sync::{Arc, atomic::Ordering};

use ctxfab_inference::EmbeddingError;

use super::EmbeddingController;

pub(in crate::runtime) struct EmbeddingSelection(Arc<EmbeddingController>);

impl Drop for EmbeddingSelection {
    fn drop(&mut self) {
        self.0.selecting.store(false, Ordering::Release);
    }
}

impl EmbeddingController {
    pub(in crate::runtime) fn warm_for_selection(
        self: &Arc<Self>,
    ) -> Result<EmbeddingSelection, EmbeddingError> {
        self.selecting
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| EmbeddingError::Busy)?;
        let lease = EmbeddingSelection(self.clone());
        self.stage()?;
        self.warm_candidate(true)?;
        if self
            .candidate
            .lock()
            .map_err(|_| EmbeddingError::Runtime)?
            .as_ref()
            .is_some_and(|candidate| candidate.ready)
        {
            return Ok(lease);
        }
        Err(EmbeddingError::Runtime)
    }

    #[must_use]
    pub fn in_use(&self) -> bool {
        self.selecting.load(Ordering::Acquire)
            || (self.enabled.load(Ordering::Acquire)
                && self
                    .candidate
                    .lock()
                    .is_ok_and(|state| state.as_ref().is_some_and(|candidate| candidate.ready)))
    }

    /// Remove only an idle candidate, fencing warmup and any later registration.
    /// # Errors
    /// Returns busy if warmup or a ready worker owns the embedding weights.
    pub fn with_inactive_removal<T, E>(
        &self,
        remove: impl FnOnce() -> Result<T, E>,
    ) -> Result<Result<T, E>, EmbeddingError> {
        let _permit = self
            .admission
            .try_lock()
            .map_err(|_| EmbeddingError::Busy)?;
        let mut state = self.candidate.lock().map_err(|_| EmbeddingError::Runtime)?;
        if self.selecting.load(Ordering::Acquire)
            || (self.enabled.load(Ordering::Acquire)
                && state.as_ref().is_some_and(|candidate| candidate.ready))
        {
            return Err(EmbeddingError::Busy);
        }
        let result = remove();
        if state.as_ref().is_some_and(|candidate| {
            result.is_ok()
                || candidate
                    .managed
                    .as_ref()
                    .is_some_and(|worker| !worker.weights_exist())
        }) && let Some(candidate) = state.take()
            && let Some(worker) = candidate.managed
        {
            worker.shutdown();
        }
        Ok(result)
    }
}
