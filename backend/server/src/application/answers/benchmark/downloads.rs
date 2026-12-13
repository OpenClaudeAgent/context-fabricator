use serde::{Deserialize, Serialize};

use super::{BenchmarkReference, storage::BenchmarkStorage};
use crate::{
    application::github::GitHub,
    domain::github::{Error, actions::Snapshot},
};

#[derive(Serialize, Deserialize)]
pub struct ActionDownload {
    pub reference: BenchmarkReference,
    pub snapshots: Vec<Snapshot>,
}

pub trait ActionDownloadStore: Send + Sync {
    /// # Errors
    /// Returns a storage error if the downloaded observations cannot be read.
    fn list(&self) -> Result<Vec<ActionDownload>, Error>;

    /// # Errors
    /// Returns a storage error if the download cannot be persisted.
    fn save(&self, download: &ActionDownload) -> Result<(), Error>;
}

impl BenchmarkStorage {
    pub(crate) async fn action_downloads(&self) -> Result<Vec<ActionDownload>, Error> {
        let Some(store) = self.actions.clone() else {
            return Ok(Vec::new());
        };
        tokio::task::spawn_blocking(move || store.list())
            .await
            .map_err(|_| Error::Storage)?
    }

    pub(crate) async fn download_actions(
        &self,
        reference: BenchmarkReference,
        github: Option<&GitHub>,
    ) -> Result<ActionDownload, Error> {
        let store = self.actions.clone().ok_or(Error::Storage)?;
        let github = github.ok_or(Error::Storage)?;
        let (repository, revision) = reference.sort_key();
        let snapshots = github.public_actions(repository, revision).await?;
        let download = ActionDownload {
            reference,
            snapshots,
        };
        tokio::task::spawn_blocking(move || {
            store.save(&download)?;
            Ok(download)
        })
        .await
        .map_err(|_| Error::Storage)?
    }
}
