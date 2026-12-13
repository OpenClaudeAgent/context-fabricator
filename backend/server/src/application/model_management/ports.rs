//! Ports for model discovery, storage, inventory, and inference usage.

use std::{future::Future, pin::Pin};

use crate::domain::model::{
    Artifact, ArtifactKind, DownloadError, InstallationStage,
    discovery::{DiscoveryError, Repository, Variant},
};

pub type ArtifactResult<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, DownloadError>> + Send + 'a>>;
pub type DiscoveryResult<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, DiscoveryError>> + Send + 'a>>;

pub struct LocalArtifactState {
    pub installed: bool,
    pub staged_bytes: u64,
}

/// Storage and installation of a catalog entry.
pub trait ArtifactStore: Send + Sync {
    fn install<'a>(&'a self, artifact: &'a Artifact) -> ArtifactResult<'a, ()>;
    fn install_controlled<'a>(
        &'a self,
        artifact: &'a Artifact,
        pause: tokio::sync::watch::Receiver<bool>,
    ) -> ArtifactResult<'a, ()>;
    fn install_tracked<'a>(
        &'a self,
        artifact: &'a Artifact,
        pause: tokio::sync::watch::Receiver<bool>,
        _stage: tokio::sync::watch::Sender<InstallationStage>,
    ) -> ArtifactResult<'a, ()> {
        self.install_controlled(artifact, pause)
    }
    fn local_state<'a>(&'a self, artifact: &'a Artifact) -> ArtifactResult<'a, LocalArtifactState>;
    /// # Errors
    /// Returns an error if the managed artifact cannot safely be removed.
    fn remove(&self, artifact: &Artifact) -> Result<(), DownloadError>;
    fn requires_guarded_removal(&self) -> bool {
        false
    }
    /// # Errors
    /// Returns an error if file identity cannot be read safely.
    fn removal_identity(
        &self,
        _artifact: &Artifact,
    ) -> Result<Option<(u64, String)>, DownloadError> {
        Err(DownloadError::Unavailable)
    }
    /// # Errors
    /// Returns an error if identity differs or deletion fails.
    fn remove_if_identity(
        &self,
        _artifact: &Artifact,
        _identity: &str,
    ) -> Result<(), DownloadError> {
        Err(DownloadError::Unavailable)
    }
    /// # Errors
    /// Returns an error if the managed partial cannot safely be removed.
    fn discard_partial(&self, artifact: &Artifact) -> Result<(), DownloadError>;
}

/// Looks up compatible artifacts and pins their transfer metadata.
pub trait Discovery: Send + Sync {
    fn search<'a>(
        &'a self,
        query: &'a str,
        kind: ArtifactKind,
    ) -> DiscoveryResult<'a, Vec<Repository>>;
    fn variants<'a>(
        &'a self,
        repository: &'a str,
        revision: &'a str,
        kind: ArtifactKind,
    ) -> DiscoveryResult<'a, Vec<Variant>>;
    fn resolve<'a>(
        &'a self,
        repository: &'a str,
        revision: &'a str,
        file: &'a str,
        kind: ArtifactKind,
    ) -> DiscoveryResult<'a, Artifact>;
}

pub struct RetainedModel {
    pub artifact: Artifact,
    pub verified: bool,
}

/// Retains installation choices and their last verified state across app sessions.
pub trait ModelInventory: Send + Sync {
    /// # Errors
    /// Returns a storage error if the catalog cannot be loaded.
    fn load_models(&self) -> Result<Vec<RetainedModel>, DownloadError>;

    /// # Errors
    /// Returns a storage error if the choice cannot be persisted.
    fn retain_model(&self, model: &Artifact) -> Result<(), DownloadError>;

    /// # Errors
    /// Returns a storage error if the selected model cannot be updated.
    fn mark_verified(&self, profile: &str, verified: bool) -> Result<(), DownloadError>;
}

pub trait ModelUsage: Send + Sync {
    /// Make a successfully verified installation eligible for activation.
    ///
    /// # Errors
    /// Returns an error if the model cannot be registered with inference.
    fn installed(&self, _artifact: &Artifact) -> Result<(), DownloadError> {
        Ok(())
    }

    /// # Errors
    /// Returns an error if the current inference selection cannot be read.
    fn deletion_block(&self, profile: &str) -> Result<Option<&'static str>, DownloadError>;

    /// # Errors
    /// Rejects a profile in use or returns the artifact removal error.
    fn with_removal(
        &self,
        profile: &str,
        remove: &dyn Fn() -> Result<(), DownloadError>,
    ) -> Result<(), DownloadError>;
}
