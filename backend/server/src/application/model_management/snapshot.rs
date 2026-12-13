//! Projects the model catalog from job state, verified files, and inference usage.

use super::ModelManagement;
use crate::domain::model::{
    Artifact, DownloadError, InstallationStage, SetupRole, Snapshot, State,
};

impl ModelManagement {
    /// # Errors
    /// Returns an error if the session state or model directory is unreadable.
    pub async fn snapshot(&self) -> Result<Vec<Snapshot>, DownloadError> {
        let entries = self
            .jobs
            .lock()
            .map_err(|_| DownloadError::Unavailable)?
            .entries
            .iter()
            .map(|job| {
                (
                    job.artifact.clone(),
                    job.phase.status(),
                    job.phase.installation_stage(),
                    job.phase.failure(),
                    job.verified,
                    job.operation_id.clone(),
                )
            })
            .collect::<Vec<_>>();
        let mut catalog = Vec::with_capacity(entries.len());
        for (model, phase, stage, failure, verified, operation_id) in entries {
            catalog.push(
                self.snapshot_model(model, phase, stage, failure, verified, operation_id)
                    .await?,
            );
        }
        if let Some(preferred) = catalog
            .iter_mut()
            .filter(|model| {
                matches!(
                    model.setup_role,
                    Some(SetupRole::RecommendedAnswer | SetupRole::AlternativeAnswer)
                )
            })
            .min_by_key(|model| {
                (
                    model.state != State::Installed,
                    !matches!(model.setup_role, Some(SetupRole::RecommendedAnswer)),
                )
            })
        {
            preferred.preferred_for_setup = Some(true);
        }
        Ok(catalog)
    }

    async fn snapshot_model(
        &self,
        model: Artifact,
        phase: State,
        installation_stage: Option<InstallationStage>,
        failure: Option<DownloadError>,
        verified: bool,
        operation_id: Option<String>,
    ) -> Result<Snapshot, DownloadError> {
        let disk = self.artifacts.local_state(&model).await?;
        let state = if phase == State::NotInstalled && verified && disk.installed {
            State::Installed
        } else {
            phase
        };
        let deletion_block = self
            .usage
            .as_ref()
            .map(|usage| usage.deletion_block(&model.profile))
            .transpose()?
            .flatten();
        let setup_role = if Self::setup_embedding_allowed(&model) {
            Some(SetupRole::OptionalEmbedding)
        } else {
            Self::setup_answer_role(&model)
        };
        Ok(Snapshot {
            profile: model.profile,
            label: model.label,
            kind: model.kind,
            source: model.source,
            setup_role,
            preferred_for_setup: None,
            deletion_block,
            state,
            installation_stage,
            operation_id,
            downloaded_bytes: if state == State::Installed {
                model.bytes
            } else {
                disk.staged_bytes
            },
            total_bytes: model.bytes,
            error: failure.map(DownloadError::code),
        })
    }
}
