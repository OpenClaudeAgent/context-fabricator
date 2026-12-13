//! Catalog, discovery, and installation jobs for the running app session.

use std::sync::{Arc, Mutex};

use crate::application::inference_setup::SetupLease;
use crate::domain::model::{
    Artifact, ArtifactKind, DownloadError, InstallationStage,
    discovery::{DiscoveryError, Repository, Variant, hex},
};

mod durable;
mod job;
mod ports;
mod removal;
mod setup;
mod snapshot;
pub use durable::{DownloadJobStore, RemovalIntent, StoredDownload};
use job::{Job, Phase, SavedPhase, Transfer};

pub use ports::{
    ArtifactResult, ArtifactStore, Discovery, DiscoveryResult, LocalArtifactState, ModelInventory,
    ModelUsage, RetainedModel,
};
pub use removal::RemovalPlan;

struct Jobs {
    accepting: bool,
    entries: Vec<Job>,
}

struct Hub {
    discovery: Arc<dyn Discovery>,
    inventory: Arc<dyn ModelInventory>,
}

pub struct ModelManagement {
    artifacts: Arc<dyn ArtifactStore>,
    usage: Option<Arc<dyn ModelUsage>>,
    hub: Option<Hub>,
    job_store: Option<Arc<dyn DownloadJobStore>>,
    jobs: Arc<Mutex<Jobs>>,
}

impl ModelManagement {
    #[must_use]
    pub fn new(catalog: Vec<Artifact>, artifacts: Arc<dyn ArtifactStore>) -> Self {
        Self {
            artifacts,
            usage: None,
            hub: None,
            job_store: None,
            jobs: Arc::new(Mutex::new(Jobs {
                accepting: true,
                entries: catalog
                    .into_iter()
                    .map(|model| Job::new(model, true))
                    .collect(),
            })),
        }
    }

    #[must_use]
    pub fn with_usage(mut self, usage: Arc<dyn ModelUsage>) -> Self {
        self.usage = Some(usage);
        self
    }

    /// # Errors
    /// Returns an error if retained model jobs cannot be registered.
    pub fn with_discovery(
        mut self,
        discovery: Arc<dyn Discovery>,
        inventory: Arc<dyn ModelInventory>,
        retained: Vec<RetainedModel>,
    ) -> Result<Self, DownloadError> {
        self.jobs
            .lock()
            .map_err(|_| DownloadError::Unavailable)?
            .entries
            .extend(
                retained
                    .into_iter()
                    .map(|model| Job::new(model.artifact, model.verified)),
            );
        self.hub = Some(Hub {
            discovery,
            inventory,
        });
        Ok(self)
    }

    /// Restores paused/interrupted intent after catalog and inventory are loaded.
    /// Running work is made interrupted; no transfer starts without a new command.
    /// # Errors
    /// Returns an error if durable job state cannot be loaded or reconciled.
    pub fn with_jobs(mut self, store: Arc<dyn DownloadJobStore>) -> Result<Self, DownloadError> {
        let mut jobs = self.jobs.lock().map_err(|_| DownloadError::Unavailable)?;
        for mut saved in store.load_download_jobs()? {
            let Some(job) = jobs.entries.iter_mut().find(|job| {
                job.artifact.profile == saved.profile && job.artifact.sha256 == saved.fingerprint
            }) else {
                continue;
            };
            if uuid::Uuid::parse_str(&saved.operation_id).is_err() {
                continue;
            }
            let Some(phase) = SavedPhase::parse(&saved) else {
                continue;
            };
            if matches!(phase, SavedPhase::Running) {
                saved.phase = SavedPhase::Interrupted.code().into();
                store.save_download_job(&saved)?;
            }
            job.phase = phase.restore();
            job.operation_id = Some(saved.operation_id);
        }
        drop(jobs);
        for intent in store.load_removals()? {
            if let Err(error) = self.reconcile_removal(store.as_ref(), &intent) {
                tracing::warn!(code = "model_removal_reconciliation_deferred", profile = %intent.profile, error = %error, "Model removal reconciliation deferred");
            }
        }
        self.job_store = Some(store);
        Ok(self)
    }

    fn persist(
        &self,
        artifact: &Artifact,
        operation_id: Option<&str>,
        phase: SavedPhase,
    ) -> Result<(), DownloadError> {
        Self::persist_job(self.job_store.as_deref(), artifact, operation_id, phase)
    }

    fn persist_job(
        store: Option<&dyn DownloadJobStore>,
        artifact: &Artifact,
        operation_id: Option<&str>,
        phase: SavedPhase,
    ) -> Result<(), DownloadError> {
        if let Some(store) = store {
            let operation_id = operation_id.ok_or(DownloadError::Unavailable)?;
            store.save_download_job(&phase.record(artifact, operation_id))?;
        }
        Ok(())
    }

    fn clear_job(&self, profile: &str) -> Result<(), DownloadError> {
        self.job_store
            .as_ref()
            .map_or(Ok(()), |store| store.remove_download_job(profile))
    }

    /// # Errors
    /// Rejects unsupported queries or reports a Hub failure.
    pub async fn search(
        &self,
        query: &str,
        kind: ArtifactKind,
    ) -> Result<Vec<Repository>, DiscoveryError> {
        self.hub
            .as_ref()
            .ok_or(DiscoveryError::Unavailable)?
            .discovery
            .search(query, kind)
            .await
    }

    /// # Errors
    /// Rejects unsupported repositories or reports a Hub failure.
    pub async fn variants(
        &self,
        repository: &str,
        revision: &str,
        kind: ArtifactKind,
    ) -> Result<Vec<Variant>, DiscoveryError> {
        self.hub
            .as_ref()
            .ok_or(DiscoveryError::Unavailable)?
            .discovery
            .variants(repository, revision, kind)
            .await
    }

    /// Resolves a chosen file on the Hub, retains its pinned metadata, and starts the transfer.
    ///
    /// # Errors
    /// Rejects unsupported files or reports that discovery or installation is unavailable.
    pub async fn discover_and_request(
        self: &Arc<Self>,
        repository: &str,
        revision: &str,
        file: &str,
        kind: ArtifactKind,
        sha256: Option<&str>,
    ) -> Result<String, DiscoveryError> {
        if (kind == ArtifactKind::Embedding && sha256.is_none())
            || sha256.is_some_and(|pin| !hex(pin, 64))
        {
            return Err(DiscoveryError::Invalid);
        }
        let hub = self.hub.as_ref().ok_or(DiscoveryError::Unavailable)?;
        let model = hub
            .discovery
            .resolve(repository, revision, file, kind)
            .await?;
        if sha256.is_some_and(|pin| pin != model.sha256) {
            return Err(DiscoveryError::StaleApproval);
        }
        let downloads = Arc::clone(self);
        tokio::task::spawn_blocking(move || downloads.request_resolved(model))
            .await
            .map_err(|_| DiscoveryError::Unavailable)?
            .map_err(|_| DiscoveryError::Unavailable)
    }

    fn request_resolved(self: &Arc<Self>, model: Artifact) -> Result<String, DownloadError> {
        let mut jobs = self.jobs.lock().map_err(|_| DownloadError::Unavailable)?;
        if !jobs.accepting {
            return Err(DownloadError::Unavailable);
        }
        let existing = jobs
            .entries
            .iter()
            .position(|job| job.artifact.profile == model.profile);
        let index = if let Some(index) = existing {
            if jobs.entries[index].artifact.sha256 != model.sha256 {
                return Err(DownloadError::Integrity);
            }
            index
        } else {
            let hub = self.hub.as_ref().ok_or(DownloadError::Unavailable)?;
            hub.inventory.retain_model(&model)?;
            let index = jobs.entries.len();
            jobs.entries.push(Job::new(model, false));
            index
        };
        let profile = jobs.entries[index].artifact.profile.to_string();
        self.start(&mut jobs.entries[index], index, None, None)?;
        Ok(profile)
    }

    /// Starts one supervised installation for a catalog profile.
    /// # Errors
    /// Returns an error for an unknown profile or unavailable session.
    pub fn request(self: &Arc<Self>, profile: &str) -> Result<(), DownloadError> {
        self.request_install(profile, None, None)
    }

    pub(super) fn request_for_setup(
        self: &Arc<Self>,
        profile: &str,
        additional_bytes: u64,
        lease: SetupLease,
        approved_previous_job: Option<&str>,
    ) -> Result<(), DownloadError> {
        self.request_install(
            profile,
            Some(additional_bytes),
            Some((lease, approved_previous_job)),
        )
    }

    fn request_install(
        self: &Arc<Self>,
        profile: &str,
        setup_allowance: Option<u64>,
        setup_claim: Option<(SetupLease, Option<&str>)>,
    ) -> Result<(), DownloadError> {
        let mut jobs = self.jobs.lock().map_err(|_| DownloadError::Unavailable)?;
        if !jobs.accepting {
            return Err(DownloadError::Unavailable);
        }
        let (index, job) = jobs
            .entries
            .iter_mut()
            .enumerate()
            .find(|(_, job)| job.artifact.profile == profile)
            .ok_or(DownloadError::UnknownProfile)?;
        if setup_allowance.is_some() && job.phase.is_paused() {
            return Err(DownloadError::Paused);
        }
        self.start(job, index, setup_allowance, setup_claim)
    }

    /// Discard only the partial bytes of a stopped operation.
    ///
    /// # Errors
    /// Rejects active, committing, unavailable, or unknown operations.
    pub fn discard_partial(&self, profile: &str) -> Result<(), DownloadError> {
        let mut jobs = self.jobs.lock().map_err(|_| DownloadError::Unavailable)?;
        if !jobs.accepting {
            return Err(DownloadError::Unavailable);
        }
        let job = jobs
            .entries
            .iter_mut()
            .find(|job| job.artifact.profile == profile)
            .ok_or(DownloadError::UnknownProfile)?;
        if !job.phase.can_discard() {
            return Err(DownloadError::InUse);
        }
        self.artifacts.discard_partial(&job.artifact)?;
        self.clear_job(profile)?;
        job.clear();
        Ok(())
    }

    /// Persist explicit pause before signalling the cooperative transfer.
    /// # Errors
    /// Returns an error for an unknown, inactive, or unavailable operation.
    pub fn pause(&self, profile: &str) -> Result<(), DownloadError> {
        let mut jobs = self.jobs.lock().map_err(|_| DownloadError::Unavailable)?;
        if !jobs.accepting {
            return Err(DownloadError::Unavailable);
        }
        let job = jobs
            .entries
            .iter_mut()
            .find(|job| job.artifact.profile == profile)
            .ok_or(DownloadError::UnknownProfile)?;
        if job.phase.is_paused() {
            return Ok(());
        }
        let Phase::Active(transfer) = &job.phase else {
            return Err(DownloadError::InUse);
        };
        self.persist(
            &job.artifact,
            job.operation_id.as_deref(),
            SavedPhase::Paused,
        )?;
        transfer.pause.send_replace(true);
        Ok(())
    }

    /// Resume a paused, interrupted, or failed operation after explicit user intent.
    /// # Errors
    /// Rejects a profile without an eligible stopped operation.
    pub fn resume(self: &Arc<Self>, profile: &str) -> Result<(), DownloadError> {
        let mut jobs = self.jobs.lock().map_err(|_| DownloadError::Unavailable)?;
        if !jobs.accepting {
            return Err(DownloadError::Unavailable);
        }
        let (index, job) = jobs
            .entries
            .iter_mut()
            .enumerate()
            .find(|(_, job)| job.artifact.profile == profile)
            .ok_or(DownloadError::UnknownProfile)?;
        if !job.phase.can_resume() {
            return Err(DownloadError::InUse);
        }
        self.start(job, index, None, None)
    }

    fn start(
        self: &Arc<Self>,
        job: &mut Job,
        index: usize,
        setup_allowance: Option<u64>,
        setup_claim: Option<(SetupLease, Option<&str>)>,
    ) -> Result<(), DownloadError> {
        if job.selecting {
            return Err(DownloadError::InUse);
        }
        if let Some((lease, approved_previous_job)) = setup_claim {
            self.claim_setup_job(job, lease, approved_previous_job)?;
        }
        if let Phase::Active(transfer) = &job.phase {
            return if transfer.is_pausing() {
                Err(DownloadError::InUse)
            } else {
                Ok(())
            };
        }
        let operation_id = match &job.operation_id {
            Some(id) => id.clone(),
            None => crate::entropy::random_uuid()
                .map_err(|_| DownloadError::Unavailable)?
                .to_string(),
        };
        if setup_claim.is_none() {
            self.persist(&job.artifact, Some(&operation_id), SavedPhase::Running)?;
        }
        job.operation_id = Some(operation_id.clone());
        let (pause, receiver) = tokio::sync::watch::channel(false);
        let (stage_sender, stage) = tokio::sync::watch::channel(InstallationStage::Preparing);
        let downloads = self.clone();
        let artifact = job.artifact.clone();
        let task = tokio::spawn(async move {
            let outcome = downloads
                .install(&artifact, receiver, stage_sender, setup_allowance)
                .await;
            // Publication writes the artifact and job journals under the same state lock.
            let _ = tokio::task::spawn_blocking(move || {
                if let Ok(mut jobs) = downloads.jobs.lock() {
                    downloads.finish(&mut jobs.entries[index], &operation_id, outcome);
                }
            })
            .await;
        });
        job.phase = Phase::Active(Transfer { task, pause, stage });
        Ok(())
    }

    fn finish(&self, job: &mut Job, operation_id: &str, outcome: Result<(), DownloadError>) {
        if !matches!(job.phase, Phase::Active(_))
            || job.operation_id.as_deref() != Some(operation_id)
        {
            return;
        }
        let outcome_code = if outcome == Err(DownloadError::Paused) {
            job.phase = Phase::Paused;
            "paused"
        } else {
            let result = outcome
                .and_then(|()| self.mark_verified(&job.artifact, true))
                .and_then(|()| {
                    self.usage
                        .as_ref()
                        .map_or(Ok(()), |usage| usage.installed(&job.artifact))
                })
                .and_then(|()| self.clear_job(&job.artifact.profile));
            match result {
                Ok(()) => {
                    job.verified = true;
                    job.clear();
                    "installed"
                }
                Err(error) => {
                    let visible_error = if self
                        .persist(&job.artifact, Some(operation_id), SavedPhase::Failed(error))
                        .is_ok()
                    {
                        error
                    } else {
                        DownloadError::Unavailable
                    };
                    job.phase = Phase::Failed(visible_error);
                    visible_error.code()
                }
            }
        };
        tracing::info!(
            code = "model_installation",
            profile = %job.artifact.profile,
            outcome = outcome_code,
            "Model installation finished"
        );
    }

    fn claim_setup_job(
        &self,
        job: &mut Job,
        lease: SetupLease,
        approved_previous_job: Option<&str>,
    ) -> Result<(), DownloadError> {
        let owner = lease.id.to_string();
        let current = job.operation_id.as_deref();
        if job.phase.is_paused() {
            return Err(DownloadError::Paused);
        }
        let permitted = if current == Some(owner.as_str()) {
            !matches!(job.phase, Phase::Failed(_))
        } else {
            !matches!(job.phase, Phase::Active(_))
                && current == approved_previous_job
                && (current.is_none() || matches!(job.phase, Phase::Interrupted | Phase::Failed(_)))
        };
        if !permitted {
            return Err(DownloadError::InUse);
        }
        let saved = SavedPhase::Running.record(&job.artifact, &owner);
        self.job_store
            .as_ref()
            .ok_or(DownloadError::Unavailable)?
            .save_setup_job(&saved, lease, approved_previous_job)?;
        job.operation_id = Some(owner);
        Ok(())
    }

    async fn install(
        &self,
        artifact: &Artifact,
        pause: tokio::sync::watch::Receiver<bool>,
        stage: tokio::sync::watch::Sender<InstallationStage>,
        setup_allowance: Option<u64>,
    ) -> Result<(), DownloadError> {
        if let Some(allowance) = setup_allowance {
            let observed = self.artifacts.local_state(artifact).await?;
            if !observed.installed
                && crate::domain::model::staged_weight_peak(artifact.bytes, observed.staged_bytes)
                    > allowance
            {
                return Err(DownloadError::StorageLimit);
            }
        }
        self.artifacts.install_tracked(artifact, pause, stage).await
    }

    fn mark_verified(&self, model: &Artifact, verified: bool) -> Result<(), DownloadError> {
        if let (Some(hub), Some(_)) = (&self.hub, &model.remote_file) {
            hub.inventory.mark_verified(&model.profile, verified)?;
        }
        Ok(())
    }

    pub(super) fn artifact(&self, profile: &str) -> Result<Artifact, DownloadError> {
        self.jobs
            .lock()
            .map_err(|_| DownloadError::Unavailable)?
            .entries
            .iter()
            .find(|job| job.artifact.profile == profile)
            .map(|job| job.artifact.clone())
            .ok_or(DownloadError::UnknownProfile)
    }

    pub async fn stop(&self) {
        let jobs = self.jobs.clone();
        let store = self.job_store.clone();
        // Once shutdown starts, finish aborting transfers even if the caller stops waiting.
        let _ = tokio::spawn(async move {
            let transfers = tokio::task::spawn_blocking(move || {
                if let Ok(mut jobs) = jobs.lock() {
                    jobs.accepting = false;
                    jobs.entries
                        .iter_mut()
                        .filter_map(|job| {
                            let (transfer, phase) = job.interrupt()?;
                            if let Some(phase) = phase
                                && Self::persist_job(
                                    store.as_deref(),
                                    &job.artifact,
                                    job.operation_id.as_deref(),
                                    phase,
                                )
                                .is_err()
                            {
                                tracing::warn!(
                                    code = "model_job_persistence_failed",
                                    "Could not save interrupted model download"
                                );
                            }
                            Some(transfer)
                        })
                        .collect::<Vec<_>>()
                } else {
                    Vec::new()
                }
            })
            .await
            .unwrap_or_default();
            for transfer in &transfers {
                transfer.task.abort();
            }
            // Keep transfer signals alive while the aborted tasks release their network reservations.
            for transfer in transfers {
                let _ = transfer.task.await;
            }
        })
        .await;
    }
}
