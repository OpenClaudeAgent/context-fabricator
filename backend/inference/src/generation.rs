//! Bounded local generation with schema-constrained output.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, atomic::AtomicBool};
use std::time::Instant;

use serde::Serialize;
use uuid::Uuid;

use crate::supervisor::{ManagedWorker, Profile, Runtime, WorkerError};

mod budget;
mod catalog;
mod completion;
mod line_citations;
mod policy;
mod request;
mod timing;
pub use budget::ContextBudget;
use catalog::MODELS;
pub use catalog::{
    ALTERNATE_FILE, ALTERNATE_LABEL, ALTERNATE_PROFILE, ALTERNATE_SHA256, GENERATION_FILE,
    GENERATION_LABEL, GENERATION_PROFILE, GENERATION_SHA256, Model, valid_generation_alias,
};
pub use policy::{ComparisonDraft, ComparisonEvidence, Draft, MAX_PASSAGE_CITATIONS, Reference};

pub use request::{
    CitationResolution, CompletionInput, LineCitationOptions, LineCitationPolicy, ReviewPrompt,
};
pub use timing::GenerationTiming;

/// Persistence for an explicitly confirmed model identity and its weight fingerprint.
pub trait SelectionStore: Send + Sync {
    /// # Errors
    /// Returns an error if selection state cannot be read.
    fn load(&self) -> Result<Option<(String, String)>, SelectionStoreError>;
    /// # Errors
    /// Returns an error if the selection cannot be committed.
    fn save(&self, profile: &str, fingerprint: &str) -> Result<(), SelectionStoreError>;
}

#[derive(Debug)]
pub struct SelectionStoreError;

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum GenerationError {
    #[error("The local generation worker is unavailable.")]
    Runtime,
    #[error("The local generation worker is busy.")]
    Busy,
    #[error("The local generation deadline expired.")]
    Deadline,
    #[error("The local generation worker returned invalid output.")]
    Output,
    #[error("The answer request was cancelled.")]
    Cancelled,
    #[error("There is no active answer with this request ID.")]
    UnknownRequest,
    #[error("This generation profile is not provisioned locally.")]
    UnknownProfile,
    #[error("The requested generation profile could not start. The previous selection was kept.")]
    ProfileUnavailable,
}

impl From<WorkerError> for GenerationError {
    fn from(error: WorkerError) -> Self {
        match error {
            WorkerError::Busy => Self::Busy,
            WorkerError::Deadline => Self::Deadline,
            WorkerError::Unavailable => Self::Runtime,
        }
    }
}

/// Choose the source layouts that may be measured for an ordinary answer.
#[derive(Clone, Copy)]
pub enum PassagePacking {
    Compact(usize),
    RankPrefixFirst(usize),
}

/// A model-proposed source range before attempting to reopen it against the prompt.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposedLineCitation {
    pub passage: usize,
    pub start_line: i64,
    pub end_line: i64,
}

/// The candidate and decision from an optional second model completion.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FindingReviewCapture {
    pub candidate: Draft,
    pub supported: bool,
    pub complete: bool,
    pub facts: serde_json::Value,
    pub extra_error: Option<bool>,
}

pub struct GenerationResult<T> {
    pub draft: T,
    pub timing: Option<GenerationTiming>,
    pub evidence_count: usize,
    /// Whether the selected payload used the preferred layout (rank prefix or optional context).
    pub optional_context: bool,
    /// User message actually selected for completion, when requested by the local client.
    pub completion_prompt: Option<String>,
    pub proposed_line_citations: Vec<ProposedLineCitation>,
    pub finding_review: Option<FindingReviewCapture>,
}

pub enum GenerationAttempt<T> {
    Completed(GenerationResult<T>),
    WithoutDraft(GenerationStop),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum GenerationStop {
    ContextLimit,
    Deadline,
    WorkerUnavailable,
    InvalidOutput,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Models {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_profile: Option<Cow<'static, str>>,
    pub profiles: Vec<Model>,
}

pub struct Generation {
    assets: PathBuf,
    runtime: Arc<Runtime>,
    selection_store: Option<Arc<dyn SelectionStore>>,
    state: Mutex<State>,
    operation: Mutex<()>,
}

#[derive(Default)]
struct State {
    models: Vec<(Model, Arc<ManagedWorker>)>,
    selected: Option<usize>,
    request: Option<Arc<Active>>,
}

struct Active {
    id: Option<Uuid>,
    cancelled: AtomicBool,
    model: Model,
    worker: Arc<ManagedWorker>,
}

pub struct Request<'a> {
    started: Instant,
    generation: &'a Generation,
    active: Arc<Active>,
    capture_context: bool,
    line_citation_policy: Option<&'static dyn LineCitationPolicy>,
    _operation: MutexGuard<'a, ()>,
}

impl Generation {
    #[must_use]
    pub fn configured(assets: &Path) -> Option<Self> {
        Self::configured_with_models(assets, Vec::new())
    }

    #[must_use]
    pub fn configured_with_models(assets: &Path, imported: Vec<Model>) -> Option<Self> {
        Self::configured_with_store(assets, imported, None)
    }

    #[must_use]
    pub fn configured_persistent(
        assets: &Path,
        imported: Vec<Model>,
        store: Arc<dyn SelectionStore>,
    ) -> Option<Self> {
        Self::configured_with_store(assets, imported, Some(store))
    }

    fn configured_with_store(
        assets: &Path,
        imported: Vec<Model>,
        selection_store: Option<Arc<dyn SelectionStore>>,
    ) -> Option<Self> {
        let runtime = Arc::new(Runtime::preview(assets));
        if !runtime.is_available() {
            return None;
        }
        Some(Self::with_runtime(
            assets,
            imported,
            selection_store,
            runtime,
        ))
    }

    #[must_use]
    pub fn with_runtime(
        assets: &Path,
        imported: Vec<Model>,
        selection_store: Option<Arc<dyn SelectionStore>>,
        runtime: Arc<Runtime>,
    ) -> Self {
        let models: Vec<_> = MODELS
            .into_iter()
            .chain(imported)
            .filter_map(|model| {
                let worker = ManagedWorker::with_runtime(
                    assets,
                    Profile::Generation(model.clone()),
                    runtime.clone(),
                )?;
                Some((model, Arc::new(worker)))
            })
            .collect();
        let selected = match selection_store
            .as_deref()
            .map_or(Ok(None), SelectionStore::load)
        {
            Ok(saved) => saved
                .and_then(|(id, fingerprint)| {
                    models
                        .iter()
                        .position(|(model, _)| model.id == id && model.fingerprint == fingerprint)
                })
                .or_else(|| (!models.is_empty()).then_some(0)),
            // Keep the available profiles visible for explicit selection when storage cannot be read.
            Err(SelectionStoreError) => None,
        };
        Self {
            assets: assets.to_path_buf(),
            runtime,
            selection_store,
            state: Mutex::new(State {
                models,
                selected,
                request: None,
            }),
            operation: Mutex::default(),
        }
    }

    #[must_use]
    pub fn has_runtime(&self) -> bool {
        self.runtime.is_available()
    }

    /// # Errors
    /// Returns an error if the runtime state cannot be read.
    pub fn models(&self) -> Result<Models, GenerationError> {
        if !self.has_runtime() {
            return Ok(Models::default());
        }
        let state = self.state.lock().map_err(|_| GenerationError::Runtime)?;
        Ok(Self::catalog(&state))
    }

    /// # Errors
    /// Returns an error if the current generation selection cannot be read.
    pub fn active_profile(&self) -> Result<Option<Cow<'static, str>>, GenerationError> {
        let state = self.state.lock().map_err(|_| GenerationError::Runtime)?;
        Ok(state.selected.map(|index| state.models[index].0.id.clone()))
    }

    fn catalog(state: &State) -> Models {
        let profiles: Vec<_> = state
            .models
            .iter()
            .filter(|(_, worker)| worker.weights_exist())
            .map(|(model, _)| model.clone())
            .collect();
        Models {
            active_profile: state
                .selected
                .map(|index| &state.models[index].0.id)
                .filter(|id| profiles.iter().any(|model| &model.id == *id))
                .cloned(),
            profiles,
        }
    }

    /// Runs a local maintenance operation while the requested profile is inactive.
    ///
    /// # Errors
    /// Rejects maintenance on the selected profile or during generation or activation.
    pub fn with_inactive_model<T, E>(
        &self,
        profile: &str,
        maintenance: impl FnOnce() -> Result<T, E>,
    ) -> Result<Result<T, E>, GenerationError> {
        let _operation = self
            .operation
            .try_lock()
            .map_err(|_| GenerationError::Busy)?;
        let mut state = self.state.lock().map_err(|_| GenerationError::Runtime)?;
        if state
            .selected
            .is_some_and(|index| state.models[index].0.id == profile)
        {
            return Err(GenerationError::Busy);
        }
        let result = maintenance();
        if let Some(index) = state.models.iter().position(|(model, worker)| {
            model.id == profile && (result.is_ok() || !worker.weights_exist())
        }) {
            state.models.remove(index).1.shutdown();
            if let Some(selected) = &mut state.selected
                && *selected > index
            {
                *selected -= 1;
            }
        }
        Ok(result)
    }

    /// # Errors
    /// Rejects an unavailable selection or concurrent generation or activation.
    pub fn begin(&self, id: Option<Uuid>) -> Result<Request<'_>, GenerationError> {
        if !self.has_runtime() {
            return Err(GenerationError::Runtime);
        }
        let operation = self
            .operation
            .try_lock()
            .map_err(|_| GenerationError::Busy)?;
        let mut state = self.state.lock().map_err(|_| GenerationError::Runtime)?;
        let selected = state.selected.ok_or(GenerationError::Runtime)?;
        let (model, worker) = &state.models[selected];
        if !worker.weights_exist() {
            return Err(GenerationError::Runtime);
        }
        let active = Arc::new(Active {
            id,
            cancelled: AtomicBool::new(false),
            model: model.clone(),
            worker: worker.clone(),
        });
        state.request = Some(active.clone());
        Ok(Request {
            started: Instant::now(),
            generation: self,
            active,
            capture_context: false,
            line_citation_policy: None,
            _operation: operation,
        })
    }

    /// # Errors
    /// Returns a typed error for an unknown or already completed request.
    pub fn cancel(&self, id: Uuid) -> Result<(), GenerationError> {
        let state = self.state.lock().map_err(|_| GenerationError::Runtime)?;
        let active = state
            .request
            .as_ref()
            .filter(|request| request.id == Some(id))
            .ok_or(GenerationError::UnknownRequest)?;
        active.worker.interrupt(&active.cancelled);
        Ok(())
    }

    /// Warms a provisioned worker before committing the active selection.
    ///
    /// # Errors
    /// Returns an error if another operation is in progress or the target cannot start.
    pub fn select(&self, profile: &str) -> Result<Models, GenerationError> {
        self.select_with_commit(profile, |profile, fingerprint| {
            match &self.selection_store {
                Some(store) => store.save(profile, fingerprint),
                None => Ok(()),
            }
        })
    }

    /// Warm the target and let the caller commit its checked selection atomically.
    ///
    /// # Errors
    /// Returns an error if the profile cannot warm or the commit rejects the selection.
    pub fn select_with_commit(
        &self,
        profile: &str,
        commit: impl FnOnce(&str, &str) -> Result<(), SelectionStoreError>,
    ) -> Result<Models, GenerationError> {
        if !self.has_runtime() {
            return Err(GenerationError::Runtime);
        }
        let _operation = self
            .operation
            .try_lock()
            .map_err(|_| GenerationError::Busy)?;
        let (target, previous, worker, fingerprint) = {
            let state = self.state.lock().map_err(|_| GenerationError::Runtime)?;
            let target = state
                .models
                .iter()
                .position(|(model, worker)| model.id == profile && worker.weights_exist())
                .ok_or(GenerationError::UnknownProfile)?;
            (
                target,
                state.selected,
                state.models[target].1.clone(),
                state.models[target].0.fingerprint.clone(),
            )
        };
        worker
            .warm()
            .map_err(|_| GenerationError::ProfileUnavailable)?;
        if commit(profile, &fingerprint).is_err() {
            if previous != Some(target) {
                worker.unload();
            }
            return Err(GenerationError::Runtime);
        }
        let mut state = self.state.lock().map_err(|_| GenerationError::Runtime)?;
        state.selected = Some(target);
        let models = Self::catalog(&state);
        let previous_worker = previous.map(|index| state.models[index].1.clone());
        drop(state);
        if previous != Some(target)
            && let Some(worker) = previous_worker
        {
            worker.unload();
        }
        Ok(models)
    }

    /// Register an installed, verified profile for explicit activation.
    ///
    /// # Errors
    /// Returns an error if the verified model file is unavailable.
    pub fn register(&self, model: Model) -> Result<(), GenerationError> {
        let worker = ManagedWorker::with_runtime(
            &self.assets,
            Profile::Generation(model.clone()),
            self.runtime.clone(),
        )
        .ok_or(GenerationError::Runtime)?;
        let mut state = self.state.lock().map_err(|_| GenerationError::Runtime)?;
        if !state
            .models
            .iter()
            .any(|(existing, _)| existing.id == model.id)
        {
            state.models.push((model, Arc::new(worker)));
        }
        Ok(())
    }

    pub fn shutdown(&self) {
        if let Ok(state) = self.state.lock() {
            for (_, worker) in &state.models {
                worker.shutdown();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    struct UnreadableSelection;

    impl SelectionStore for UnreadableSelection {
        fn load(&self) -> Result<Option<(String, String)>, SelectionStoreError> {
            Err(SelectionStoreError)
        }

        fn save(&self, _: &str, _: &str) -> Result<(), SelectionStoreError> {
            Err(SelectionStoreError)
        }
    }

    #[test]
    fn unreadable_preference_does_not_select_a_different_model()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        for file in ["llama-server", ALTERNATE_FILE] {
            std::fs::write(directory.path().join(file), b"fixture")?;
        }
        let generation = Generation::configured_persistent(
            directory.path(),
            Vec::new(),
            Arc::new(UnreadableSelection),
        )
        .ok_or("missing generation")?;

        let models = generation.models()?;
        assert_eq!(models.profiles.len(), 1);
        assert_eq!(models.profiles[0].id, ALTERNATE_PROFILE);
        assert_eq!(models.active_profile, None);
        assert!(matches!(
            generation.begin(None),
            Err(GenerationError::Runtime)
        ));
        Ok(())
    }

    #[test]
    fn missing_selected_weights_prevent_a_new_request() -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        for file in ["llama-server", GENERATION_FILE, ALTERNATE_FILE] {
            std::fs::write(directory.path().join(file), b"fixture")?;
        }
        let generation = Generation::configured(directory.path()).ok_or("missing generation")?;
        assert_eq!(generation.begin(None)?.model(), GENERATION_PROFILE);
        std::fs::remove_file(directory.path().join(GENERATION_FILE))?;
        let models = generation.models()?;
        assert_eq!(models.profiles.len(), 1);
        assert_eq!(models.profiles[0].id, ALTERNATE_PROFILE);
        assert_eq!(models.active_profile, None);
        assert!(matches!(
            generation.begin(None),
            Err(GenerationError::Runtime)
        ));
        Ok(())
    }

    #[test]
    fn optional_attempts_distinguish_expired_request_budget_from_context_limit()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        for file in ["llama-server", GENERATION_FILE] {
            std::fs::write(directory.path().join(file), b"fixture")?;
        }
        let generation = Generation::configured(directory.path()).ok_or("missing generation")?;
        let id = Uuid::from_u128(1);
        let mut request = generation.begin(Some(id))?;
        request.started = Instant::now()
            .checked_sub(Duration::from_secs(46))
            .ok_or("clock")?;
        assert!(matches!(
            request.generate_linked(|_| unreachable!(), || unreachable!()),
            Ok(GenerationAttempt::WithoutDraft(GenerationStop::Deadline))
        ));
        assert!(matches!(
            request.compare_remaining(1, |_| unreachable!(), |_, _| unreachable!()),
            Ok(GenerationAttempt::WithoutDraft(GenerationStop::Deadline))
        ));
        assert!(matches!(
            request.generate(1, true, |_| unreachable!(), |_| unreachable!()),
            Err(GenerationError::Deadline)
        ));
        generation.cancel(id)?;
        assert!(matches!(
            request.generate_linked(|_| unreachable!(), || unreachable!()),
            Err(GenerationError::Cancelled)
        ));
        assert!(matches!(
            request.compare_remaining(1, |_| unreachable!(), |_, _| unreachable!()),
            Err(GenerationError::Cancelled)
        ));
        assert_eq!(request.finish(), Err(GenerationError::Cancelled));
        Ok(())
    }

    #[test]
    fn failed_removal_keeps_intact_model_and_forgets_a_missing_file()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        for file in ["llama-server", GENERATION_FILE, ALTERNATE_FILE] {
            std::fs::write(directory.path().join(file), b"fixture")?;
        }
        let generation = Generation::configured(directory.path()).ok_or("missing generation")?;
        let failed =
            generation.with_inactive_model(ALTERNATE_PROFILE, || Err::<(), _>("denied"))?;
        assert_eq!(failed, Err("denied"));
        assert!(
            generation
                .models()?
                .profiles
                .iter()
                .any(|model| model.id == ALTERNATE_PROFILE)
        );
        let failed = generation.with_inactive_model(ALTERNATE_PROFILE, || {
            std::fs::remove_file(directory.path().join(ALTERNATE_FILE))?;
            Err::<(), _>(std::io::Error::other("registry unavailable"))
        })?;
        assert!(failed.is_err());
        std::fs::write(directory.path().join(ALTERNATE_FILE), b"unverified")?;
        assert!(
            !generation
                .models()?
                .profiles
                .iter()
                .any(|model| model.id == ALTERNATE_PROFILE)
        );
        Ok(())
    }
}
