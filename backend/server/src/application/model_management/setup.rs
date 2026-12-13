use std::sync::Arc;

use ctxfab_inference::{
    ALTERNATE_EMBEDDING_PROFILE, ALTERNATE_EMBEDDING_SHA256, PROFILE,
    generation::{
        ALTERNATE_PROFILE, ALTERNATE_SHA256, GENERATION_PROFILE, GENERATION_SHA256, Model,
    },
};

use super::{ModelManagement, Phase};
use crate::domain::model::{
    Artifact, ArtifactKind, DownloadError, SetupRole, discovery::approved_imported_embedding,
};

impl ModelManagement {
    pub(in crate::application) fn reserve_embedding(
        self: &Arc<Self>,
        profile: &str,
    ) -> Result<EmbeddingSelectionLease, DownloadError> {
        let mut jobs = self.jobs.lock().map_err(|_| DownloadError::Unavailable)?;
        if !jobs.accepting {
            return Err(DownloadError::Unavailable);
        }
        let job = jobs
            .entries
            .iter_mut()
            .find(|job| {
                job.artifact.profile == profile && Self::setup_embedding_allowed(&job.artifact)
            })
            .ok_or(DownloadError::UnknownProfile)?;
        if job.selecting || matches!(job.phase, Phase::Active(_)) {
            return Err(DownloadError::InUse);
        }
        if !job.verified || !matches!(job.phase, Phase::Idle) {
            return Err(DownloadError::UnknownProfile);
        }
        job.selecting = true;
        Ok(EmbeddingSelectionLease {
            downloads: self.clone(),
            artifact: job.artifact.clone(),
        })
    }

    pub(in crate::application) fn setup_embedding(
        &self,
        profile: &str,
    ) -> Result<Artifact, DownloadError> {
        let artifact = self.artifact(profile)?;
        if !Self::setup_embedding_allowed(&artifact) {
            return Err(DownloadError::UnknownProfile);
        }
        Ok(artifact)
    }

    pub(super) fn setup_embedding_allowed(artifact: &Artifact) -> bool {
        artifact.profile == PROFILE
            || (artifact.profile == ALTERNATE_EMBEDDING_PROFILE
                && artifact.sha256 == ALTERNATE_EMBEDDING_SHA256)
            || approved_imported_embedding(artifact)
    }

    pub(in crate::application) fn setup_answer(
        &self,
        profile: &str,
    ) -> Result<Artifact, DownloadError> {
        let artifact = self.artifact(profile)?;
        if Self::setup_answer_role(&artifact).is_none() {
            return if matches!(profile, GENERATION_PROFILE | ALTERNATE_PROFILE) {
                Err(DownloadError::Unavailable)
            } else {
                Err(DownloadError::UnknownProfile)
            };
        }
        Ok(artifact)
    }

    pub(super) fn setup_answer_role(artifact: &Artifact) -> Option<SetupRole> {
        match artifact.profile.as_ref() {
            GENERATION_PROFILE if artifact.sha256 == GENERATION_SHA256 => {
                Some(SetupRole::RecommendedAnswer)
            }
            ALTERNATE_PROFILE if artifact.sha256 == ALTERNATE_SHA256 => {
                Some(SetupRole::AlternativeAnswer)
            }
            profile
                if matches!(artifact.kind, Some(ArtifactKind::Generation))
                    && artifact.remote_file.is_some()
                    && Model::managed(
                        profile,
                        artifact.label.as_deref().unwrap_or_default(),
                        &artifact.sha256,
                    )
                    .is_some() =>
            {
                Some(SetupRole::AlternativeAnswer)
            }
            _ => None,
        }
    }
}

pub(in crate::application) struct EmbeddingSelectionLease {
    downloads: Arc<ModelManagement>,
    artifact: Artifact,
}

impl EmbeddingSelectionLease {
    pub(in crate::application) async fn is_installed(&self) -> Result<bool, DownloadError> {
        Ok(self
            .downloads
            .artifacts
            .local_state(&self.artifact)
            .await?
            .installed)
    }
}

impl Drop for EmbeddingSelectionLease {
    fn drop(&mut self) {
        if let Ok(mut jobs) = self.downloads.jobs.lock()
            && let Some(job) = jobs
                .entries
                .iter_mut()
                .find(|job| job.artifact.profile == self.artifact.profile)
        {
            job.selecting = false;
        }
    }
}
