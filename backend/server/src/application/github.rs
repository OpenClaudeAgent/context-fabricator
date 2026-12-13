//! GitHub onboarding and repository configuration, independent of HTTP and Keychain.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use crate::domain::github::{
    Access, ConfiguredRepository, Discovery, Error, MAX_REQUESTS_PER_MINUTE, Repository,
    RepositoryName, Selection, Snapshot, TokenSetup, TrafficStatus,
};

use super::credentials::{CredentialError, CredentialStore};
use super::telemetry::{Observation, TraceContext};
use current::Collector;

pub mod actions;
pub mod branches;
mod credentials;
pub mod current;
pub mod graph;
pub mod history;

pub type GitHubFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, Error>> + Send + 'a>>;

#[derive(Clone, Copy)]
pub struct MetadataRequest<'a> {
    pub secret: &'a [u8],
    pub guard: &'a (dyn Fn() -> Result<(), Error> + Send + Sync),
    pub trace: Option<TraceContext<'a>>,
}

fn finish_collection<T>(span: Option<Box<dyn Observation>>, result: &Result<T, Error>) {
    if let Some(mut span) = span {
        if let Err(error) = result {
            span.problem_code(error.schedule_code());
        }
        span.finish(result.is_ok());
    }
}

#[derive(Clone, Copy)]
pub enum AccessProbe<'a> {
    Contents(&'a str),
    WorkflowRuns,
}

pub trait Provider: Send + Sync {
    fn public_actions<'a>(
        &'a self,
        _repository: &'a str,
        _revision: &'a str,
    ) -> GitHubFuture<'a, Vec<crate::domain::github::actions::Snapshot>> {
        Box::pin(async { Err(Error::Upstream) })
    }

    fn public_snapshot<'a>(
        &'a self,
        _name: RepositoryName<'a>,
        _revision: &'a str,
    ) -> GitHubFuture<'a, Arc<dyn current::Objects>> {
        Box::pin(async { Err(Error::Upstream) })
    }

    /// # Errors
    /// Returns an error if the outbound accounting store is unavailable.
    fn traffic(&self) -> Result<Option<TrafficStatus>, Error> {
        Ok(None)
    }
    fn verify<'a>(&'a self, secret: &'a [u8]) -> GitHubFuture<'a, String>;
    fn discover<'a>(&'a self, secret: &'a [u8], page: u16) -> GitHubFuture<'a, Discovery>;
    fn branches<'a>(
        &'a self,
        source: MetadataRequest<'a>,
        name: RepositoryName<'a>,
        page: u16,
    ) -> GitHubFuture<'a, crate::domain::github::branches::Page>;
    fn repository<'a>(
        &'a self,
        secret: &'a [u8],
        name: RepositoryName<'a>,
    ) -> GitHubFuture<'a, Repository>;
    fn probe_access<'a>(
        &'a self,
        secret: &'a [u8],
        repository: &'a Repository,
        probe: AccessProbe<'a>,
    ) -> GitHubFuture<'a, bool>;
}

pub struct Binding {
    pub revision: u32,
    pub reference: Option<String>,
    pub reconnect: bool,
}

pub trait Store: graph::Store + Send + Sync {
    /// Journal a new reference before writing to the credential store.
    /// # Errors
    /// Returns an error if the reference cannot be staged safely.
    fn stage_credential(&self, reference: &str) -> Result<(), Error>;
    /// List pending references that are not currently bound.
    /// # Errors
    /// Returns an error if the cleanup journal cannot be read.
    fn pending_credentials(&self) -> Result<Vec<String>, Error>;
    /// Forget a successfully deleted (or already missing) reference.
    /// # Errors
    /// Returns an error if the cleanup journal cannot be updated.
    fn forget_credential(&self, reference: &str) -> Result<(), Error>;
    /// # Errors
    /// Returns an error if GitHub state cannot be read.
    fn snapshot(&self) -> Result<Snapshot, Error>;
    /// # Errors
    /// Returns an error if the binding cannot be read.
    fn binding(&self) -> Result<Binding, Error>;
    /// # Errors
    /// Returns a conflict for a stale revision or an error if persistence fails.
    fn bind(&self, revision: u32, credential: Option<(&str, &str)>) -> Result<(), Error>;
    /// # Errors
    /// Returns an error if expiry cannot be recorded.
    fn expire(&self, reference: &str) -> Result<(), Error>;
    /// # Errors
    /// Returns a conflict for a stale revision or an error if persistence fails.
    fn save(&self, revision: u32, config: &ConfiguredRepository) -> Result<(), Error>;
    /// Persist verified permissions if the captured configuration is still current.
    /// # Errors
    /// Rejects stale revisions and unavailable storage.
    fn record_access(&self, revision: u32, config: &ConfiguredRepository) -> Result<bool, Error>;
    /// # Errors
    /// Returns a conflict for a stale revision or an error if persistence fails.
    fn remove(&self, revision: u32, id: i64) -> Result<(), Error>;
    /// # Errors
    /// Rejects an unknown repository or an unavailable store.
    fn purge_data(&self, id: i64) -> Result<crate::domain::github::StorageBudget, Error>;
    /// # Errors
    /// Returns an error if repository state is unavailable.
    fn data_state(&self, id: i64) -> Result<crate::domain::github::DataState, Error>;
    /// # Errors
    /// Returns an error if the pause cannot be cleared.
    fn resume_data(&self, id: i64, stream: &str) -> Result<(), Error>;
    /// # Errors
    /// Returns an error if logical storage accounting is unavailable.
    fn storage_budget(&self) -> Result<crate::domain::github::StorageBudget, Error>;
    /// # Errors
    /// Rejects invalid limits or a stale settings revision.
    fn set_storage_budget(
        &self,
        revision: u32,
        limit_gb: u16,
    ) -> Result<crate::domain::github::StorageBudget, Error>;
    /// # Errors
    /// Returns a conflict for a stale revision or an error if persistence fails.
    fn set_rate(&self, revision: u32, requests_per_minute: u16) -> Result<(), Error>;
}

pub struct GitHub {
    provider: Arc<dyn Provider>,
    store: Arc<dyn Store>,
    credentials: Option<Arc<dyn CredentialStore + Send + Sync>>,
    create_reference: fn() -> Result<String, Error>,
    current_code: Option<Collector>,
    history: Option<history::Collector>,
    actions: Option<actions::Collector>,
}

// Credential operations are synchronous. Serialize them across GitHub instances so a
// sweep cannot delete a staged reference while another authorization is saving it.
impl GitHub {
    /// # Errors
    /// Returns an error when GitHub cannot supply the public runs for this revision.
    pub async fn public_actions(
        &self,
        repository: &str,
        revision: &str,
    ) -> Result<Vec<crate::domain::github::actions::Snapshot>, Error> {
        self.provider.public_actions(repository, revision).await
    }

    /// # Errors
    /// Rejects unavailable public Git objects.
    pub async fn public_snapshot(
        &self,
        name: RepositoryName<'_>,
        revision: &str,
    ) -> Result<Arc<dyn current::Objects>, Error> {
        self.provider.public_snapshot(name, revision).await
    }

    #[must_use]
    pub fn new(
        provider: Arc<dyn Provider>,
        store: Arc<dyn Store>,
        credentials: Option<Arc<dyn CredentialStore + Send + Sync>>,
        create_reference: fn() -> Result<String, Error>,
    ) -> Self {
        let github = Self {
            provider,
            store,
            credentials,
            create_reference,
            current_code: None,
            history: None,
            actions: None,
        };
        github.retry_credential_cleanup();
        github
    }

    /// Read whether collection is paused after explicit data deletion.
    /// # Errors
    /// Rejects invalid IDs and storage failures.
    pub fn data_state(&self, id: i64) -> Result<crate::domain::github::DataState, Error> {
        if id <= 0 {
            return Err(Error::InvalidSelection);
        }
        self.store.data_state(id)
    }

    /// Purge only the selected GitHub repository's retained data and pause collection.
    /// # Errors
    /// Rejects invalid IDs and storage failures.
    pub fn purge_data(&self, id: i64) -> Result<crate::domain::github::StorageBudget, Error> {
        if id <= 0 {
            return Err(Error::InvalidSelection);
        }
        let budget = self.store.purge_data(id)?;
        if let Some(current) = &self.current_code {
            current.changed();
        }
        Ok(budget)
    }

    /// Resume collection after an explicit user refresh.
    /// # Errors
    /// Rejects invalid IDs and storage failures.
    pub fn resume_data(&self, id: i64, stream: &str) -> Result<(), Error> {
        if id <= 0 {
            return Err(Error::InvalidSelection);
        }
        self.store.resume_data(id, stream)?;
        if let Some(current) = &self.current_code {
            current.changed();
        }
        Ok(())
    }

    /// # Errors
    /// Returns an error if logical GitHub accounting is unavailable.
    pub fn storage_budget(&self) -> Result<crate::domain::github::StorageBudget, Error> {
        self.store.storage_budget()
    }

    /// # Errors
    /// Rejects invalid limits or a stale revision.
    pub fn set_storage_budget(
        &self,
        revision: u32,
        limit_gb: u16,
    ) -> Result<crate::domain::github::StorageBudget, Error> {
        self.store.set_storage_budget(revision, limit_gb)
    }

    /// Reads an already published graph without contacting GitHub.
    /// # Errors
    /// Rejects invalid selectors, unknown repositories and unavailable storage.
    pub fn graph(&self, id: i64, query: &graph::Query) -> Result<graph::State, Error> {
        if id <= 0 || !query.valid() {
            return Err(Error::InvalidSelection);
        }
        self.store.graph(id, query)
    }

    /// # Errors
    /// Returns an error if local GitHub state is unavailable.
    pub fn snapshot(&self) -> Result<Snapshot, Error> {
        let mut state = self.local_snapshot()?;
        state.traffic = self.provider.traffic()?;
        Ok(state)
    }

    pub(crate) fn local_snapshot(&self) -> Result<Snapshot, Error> {
        self.store.snapshot()
    }

    /// # Errors
    /// Returns an error if the limit, revision or configuration store is invalid.
    pub fn set_rate(&self, revision: u32, requests_per_minute: u16) -> Result<Snapshot, Error> {
        if !(1..=MAX_REQUESTS_PER_MINUTE).contains(&requests_per_minute) {
            return Err(Error::InvalidRate);
        }
        self.store.set_rate(revision, requests_per_minute)?;
        self.collection_changed();
        self.snapshot()
    }

    /// # Errors
    /// Returns an error if the requested page or current credential is invalid.
    pub async fn discover(&self, page: u16) -> Result<Discovery, Error> {
        if !(1..=1_000).contains(&page) {
            return Err(Error::InvalidSelection);
        }
        let (reference, secret) = self.secret(self.store.binding()?)?;
        let result = self.provider.discover(&secret, page).await;
        let mut result = self.observe(&reference, result)?;
        let active = self.store.binding()?;
        if active.reference.as_deref() != Some(reference.as_str()) {
            return Err(Error::Conflict);
        }
        if active.reconnect {
            return Err(Error::Reconnect);
        }
        result.traffic = self.provider.traffic()?;
        Ok(result)
    }

    /// # Errors
    /// Returns an error if selection, authorization, or revision cannot be verified.
    pub async fn save(&self, selection: &Selection) -> Result<Snapshot, Error> {
        let name = selection.validate()?;
        let (reference, secret) = self.secret(self.at_revision(selection.revision)?)?;
        let result = self.inspect(&secret, name, selection).await;
        let config = self.observe(&reference, result)?;
        self.store.save(selection.revision, &config)?;
        self.collection_changed();
        self.snapshot()
    }

    async fn inspect(
        &self,
        secret: &[u8],
        name: RepositoryName<'_>,
        selection: &Selection,
    ) -> Result<ConfiguredRepository, Error> {
        let repository = self.provider.repository(secret, name).await?;
        if selection.expected_id.is_some_and(|id| id != repository.id) {
            return Err(Error::Conflict);
        }

        let branch = selection
            .branch
            .clone()
            .unwrap_or_else(|| repository.default_branch.clone());
        let mut contents = Access::Unchecked;
        let mut actions = Access::Unchecked;
        if selection.features.needs_contents() {
            let available = self
                .provider
                .probe_access(secret, &repository, AccessProbe::Contents(&branch))
                .await?;
            contents = Access::from_available(available);
        }
        if selection.features.actions {
            let available = self
                .provider
                .probe_access(secret, &repository, AccessProbe::WorkflowRuns)
                .await?;
            actions = Access::from_available(available && contents == Access::Available);
        }

        Ok(ConfiguredRepository {
            token_setup: TokenSetup::for_repository(&repository.full_name),
            repository,
            branch,
            interval_minutes: selection.interval_minutes,
            features: selection.features,
            contents,
            actions,
            verified: true,
            code_collection: None,
            history_activity: None,
            actions_activity: None,
        })
    }

    /// Recheck the configured repository and branch using the current credential.
    /// # Errors
    /// Rejects unknown repositories, stale revisions and failed provider requests.
    pub async fn check_access(&self, revision: u32, id: i64) -> Result<Snapshot, Error> {
        if id <= 0 {
            return Err(Error::InvalidSelection);
        }
        let saved = self.store.snapshot()?;
        if saved.revision != revision {
            return Err(Error::Conflict);
        }
        let mut config = saved
            .repositories
            .into_iter()
            .find(|entry| entry.repository.id == id)
            .ok_or(Error::Access)?;
        let (reference, secret) = self.secret(self.at_revision(revision)?)?;
        let selection = Selection {
            revision,
            repository: config.repository.full_name.clone(),
            expected_id: Some(id),
            branch: Some(config.branch.clone()),
            interval_minutes: config.interval_minutes,
            features: config.features,
        };
        let name = RepositoryName::parse(&selection.repository)?;
        let result = self.inspect(&secret, name, &selection).await;
        let sso_required = match self.observe(&reference, result) {
            Ok(checked) => {
                config.contents = checked.contents;
                config.actions = checked.actions;
                config.verified = checked.verified;
                false
            }
            Err(error @ (Error::Access | Error::SsoRequired)) => {
                config.contents = if config.features.needs_contents() {
                    Access::Unavailable
                } else {
                    Access::Unchecked
                };
                config.actions = if config.features.actions {
                    Access::Unavailable
                } else {
                    Access::Unchecked
                };
                config.verified = false;
                error == Error::SsoRequired
            }
            Err(Error::Reconnect) => {
                self.collection_changed();
                return Err(Error::Reconnect);
            }
            Err(error) => return Err(error),
        };
        if self.store.record_access(revision, &config)? {
            self.collection_changed();
        }
        if sso_required {
            return Err(Error::SsoRequired);
        }
        self.snapshot()
    }

    /// # Errors
    /// Returns an error if the repository cannot be removed or the revision is stale.
    pub fn remove(&self, revision: u32, id: i64) -> Result<Snapshot, Error> {
        if id <= 0 {
            return Err(Error::InvalidSelection);
        }
        self.store.remove(revision, id)?;
        self.collection_changed();
        self.snapshot()
    }
}
