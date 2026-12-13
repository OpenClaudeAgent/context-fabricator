use super::{DownloadError, DownloadJobStore, ModelManagement, Phase, RemovalIntent};

#[derive(Clone, serde::Serialize)]
pub struct RemovalPlan {
    pub profile: String,
    pub bytes: u64,
    pub identity: String,
}

impl ModelManagement {
    /// Removes a catalog artifact after checking that installation and inference are idle.
    /// # Errors
    /// Returns a typed error for an unknown, busy, or inaccessible artifact.
    pub fn removal_plan(&self, profile: &str) -> Result<RemovalPlan, DownloadError> {
        let jobs = self.jobs.lock().map_err(|_| DownloadError::Unavailable)?;
        let job = jobs
            .entries
            .iter()
            .find(|job| job.artifact.profile == profile)
            .ok_or(DownloadError::UnknownProfile)?;
        if job.selecting || matches!(job.phase, Phase::Active(_)) || job.phase.can_discard() {
            return Err(DownloadError::InUse);
        }
        if let Some(usage) = &self.usage
            && usage.deletion_block(profile)?.is_some()
        {
            return Err(DownloadError::InUse);
        }
        let (bytes, identity) = self
            .artifacts
            .removal_identity(&job.artifact)?
            .ok_or(DownloadError::StaleRemoval)?;
        Ok(RemovalPlan {
            profile: profile.to_owned(),
            bytes,
            identity,
        })
    }

    /// # Errors
    /// Rejects managed files without an identity or any busy or inaccessible model.
    pub fn remove(&self, profile: &str) -> Result<(), DownloadError> {
        if self.artifacts.requires_guarded_removal() {
            return Err(DownloadError::StaleRemoval);
        }
        self.remove_guarded(profile, None)
    }

    /// # Errors
    /// Rejects stale identities, busy models, or storage failures.
    pub fn remove_guarded(
        &self,
        profile: &str,
        identity: Option<&str>,
    ) -> Result<(), DownloadError> {
        let mut jobs = self.jobs.lock().map_err(|_| DownloadError::Unavailable)?;
        if !jobs.accepting {
            return Err(DownloadError::Unavailable);
        }
        let job = jobs
            .entries
            .iter_mut()
            .find(|job| job.artifact.profile == profile)
            .ok_or(DownloadError::UnknownProfile)?;
        if job.selecting || matches!(job.phase, Phase::Active(_)) || job.phase.can_discard() {
            return Err(DownloadError::InUse);
        }
        let remove = || {
            if self.artifacts.requires_guarded_removal() || identity.is_some() {
                let identity = identity.ok_or(DownloadError::StaleRemoval)?;
                let current = self.artifacts.removal_identity(&job.artifact)?;
                if let Some((_, current)) = current {
                    if current != identity {
                        return Err(DownloadError::StaleRemoval);
                    }
                    if self.artifacts.requires_guarded_removal() {
                        let store = self.job_store.as_ref().ok_or(DownloadError::Unavailable)?;
                        store.save_removal(&RemovalIntent {
                            profile: profile.to_owned(),
                            fingerprint: job.artifact.sha256.to_string(),
                            identity: identity.to_owned(),
                        })?;
                    }
                    self.artifacts.remove_if_identity(&job.artifact, identity)?;
                }
                self.mark_verified(&job.artifact, false)?;
            } else {
                self.artifacts.remove(&job.artifact)?;
                self.mark_verified(&job.artifact, false)?;
            }
            Ok(())
        };
        if let Some(usage) = &self.usage {
            usage.with_removal(profile, &remove)?;
        } else {
            remove()?;
        }
        self.clear_job(profile)?;
        if self.artifacts.requires_guarded_removal() {
            self.job_store
                .as_ref()
                .ok_or(DownloadError::Unavailable)?
                .clear_removal(profile)?;
        }
        job.verified = job.artifact.remote_file.is_none();
        job.clear();
        Ok(())
    }

    pub(super) fn reconcile_removal(
        &self,
        store: &dyn DownloadJobStore,
        intent: &RemovalIntent,
    ) -> Result<(), DownloadError> {
        let artifact = self
            .jobs
            .lock()
            .map_err(|_| DownloadError::Unavailable)?
            .entries
            .iter()
            .find(|job| {
                job.artifact.profile == intent.profile && job.artifact.sha256 == intent.fingerprint
            })
            .map(|job| job.artifact.clone());
        if let Some(artifact) = artifact {
            let current = self.artifacts.removal_identity(&artifact)?;
            if current
                .as_ref()
                .is_none_or(|(_, identity)| *identity == intent.identity)
            {
                let finish = || {
                    if current.is_some() {
                        self.artifacts
                            .remove_if_identity(&artifact, &intent.identity)?;
                    }
                    self.mark_verified(&artifact, false)?;
                    store.remove_download_job(&intent.profile)
                };
                if current.is_some() {
                    if let Some(usage) = &self.usage {
                        usage.with_removal(&intent.profile, &finish)?;
                    } else {
                        finish()?;
                    }
                } else {
                    finish()?;
                }
                if let Some(job) = self
                    .jobs
                    .lock()
                    .map_err(|_| DownloadError::Unavailable)?
                    .entries
                    .iter_mut()
                    .find(|job| job.artifact.profile == intent.profile)
                {
                    job.verified = job.artifact.remote_file.is_none();
                    job.clear();
                }
            }
        }
        store.clear_removal(&intent.profile)
    }
}
