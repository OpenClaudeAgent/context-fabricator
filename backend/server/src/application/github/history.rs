//! Collection of history lineage, isolated from current-code indexing.

use std::sync::Arc;
use tokio::sync::Mutex;

use super::{CredentialError, CredentialStore, GitHub, GitHubFuture};
use crate::application::telemetry::{TraceContext, TraceLink, TraceOrigin};
use crate::domain::github::{
    Error,
    history::{Boundary, Commit, MAX_COMMITS, Pin, Scope, Snapshot, State},
};

mod comparison;
mod preparation;
pub use preparation::Attempts;
pub mod schedule;

pub use super::MetadataRequest as SourceRequest;

pub enum TreeEntry {
    Tree { path: String, id: String },
    File(crate::domain::github::history::comparison::File),
}

pub trait ComparisonSource: Send + Sync {
    fn tree<'a>(
        &'a self,
        repository: &'a str,
        id: &'a str,
        request: SourceRequest<'a>,
    ) -> GitHubFuture<'a, Vec<TreeEntry>>;
    fn blob<'a>(
        &'a self,
        repository: &'a str,
        id: &'a str,
        request: SourceRequest<'a>,
    ) -> GitHubFuture<'a, Vec<u8>>;
}

pub trait Source: ComparisonSource + Send + Sync {
    fn verify_repository<'a>(
        &'a self,
        scope: &'a Scope,
        request: SourceRequest<'a>,
    ) -> GitHubFuture<'a, String>;
    fn pin<'a>(
        &'a self,
        scope: &'a Scope,
        repository: &'a str,
        request: SourceRequest<'a>,
    ) -> GitHubFuture<'a, Pin>;
    fn commit<'a>(
        &'a self,
        repository: &'a str,
        id: &'a str,
        request: SourceRequest<'a>,
    ) -> GitHubFuture<'a, Commit>;
}

pub struct Refresh {
    pub snapshot: Snapshot,
    pub origin: Option<TraceLink>,
}

pub struct Reopen<'a> {
    pub repository_id: i64,
    pub branch: &'a str,
    pub child: &'a str,
    pub parent: Option<&'a str>,
    pub change: usize,
    pub hunk: usize,
    pub include_sources: bool,
}

pub struct Reopened {
    pub hunk: crate::domain::github::history::hunks::Hunk,
    pub retained: bool,
    pub adjacent: Vec<crate::domain::github::history::hunks::AlignedLine>,
    pub sources: Option<ReopenedSources>,
}

pub struct ReopenedSources {
    pub before: Option<String>,
    pub after: String,
}

pub trait Store: schedule::ScheduleStore + Send + Sync {
    /// # Errors
    /// Rejects unavailable storage or a repository ineligible for history refresh.
    fn history_scope(&self, id: i64) -> Result<Scope, Error>;

    /// # Errors
    /// Returns a storage error or rejects a repository no longer configured.
    fn history_state(&self, id: i64) -> Result<State, Error>;

    /// # Errors
    /// Rejects any change to the authority or active lineage in one read.
    fn check_comparison_scope(&self, scope: &Scope, snapshot: &str) -> Result<(), Error>;

    /// # Errors
    /// Rejects a stale authority or lineage and immutable identity collisions.
    fn publish_comparison(
        &self,
        scope: &Scope,
        snapshot: &str,
        child: &str,
        parent: Option<&str>,
        document: &crate::domain::github::history::HistoryEvidence,
        blobs: &[(String, Vec<u8>)],
    ) -> Result<(), Error>;
    /// # Errors
    /// Rejects ineligible repositories or unavailable storage.
    fn read_comparison_evidence(
        &self,
        id: i64,
        child: &str,
    ) -> Result<Option<crate::domain::github::history::HistoryEvidence>, Error>;

    /// # Errors
    /// Rejects corrupt retained bytes or unavailable storage.
    fn reopen_hunk(&self, selection: &Reopen<'_>) -> Result<Option<Reopened>, Error>;

    /// # Errors
    /// Returns a storage error or rejects publication by a stale scope.
    fn publish_history(
        &self,
        scope: &Scope,
        snapshot: &Snapshot,
        expected_due_ms: i64,
        checked: i64,
        producer: Option<TraceLink>,
    ) -> Result<(), Error>;
}

pub(super) struct Collector {
    source: Arc<dyn Source>,
    store: Arc<dyn Store>,
    active: Mutex<()>,
    now: Arc<dyn Fn() -> i64 + Send + Sync>,
}

impl Collector {
    pub(super) fn new(
        source: Arc<dyn Source>,
        store: Arc<dyn Store>,
        now: impl Fn() -> i64 + Send + Sync + 'static,
    ) -> Self {
        Self {
            source,
            store,
            active: Mutex::new(()),
            now: Arc::new(now),
        }
    }

    pub(super) fn state(&self, id: i64) -> Result<State, Error> {
        self.store.history_state(id)
    }

    async fn collect(
        &self,
        scope: &Scope,
        expected_due_ms: i64,
        credentials: &(dyn CredentialStore + Send + Sync),
        trace: Option<TraceContext<'_>>,
    ) -> Result<Snapshot, Error> {
        let guard = || match self.store.history_scope(scope.repository_id) {
            Ok(current) if current == *scope => Ok(()),
            Ok(_) | Err(Error::Access) => Err(Error::Conflict),
            Err(error) => Err(error),
        };
        let secret = credentials
            .read(&scope.credential)
            .map_err(|error| match error {
                CredentialError::Missing => Error::Reconnect,
                _ => Error::Credentials,
            })?;
        let previous = self
            .state(scope.repository_id)?
            .snapshot
            .filter(|data| data.branch == scope.branch);
        let request = SourceRequest {
            secret: &secret,
            guard: &guard,
            trace,
        };
        let repository = self.source.verify_repository(scope, request).await?;
        let pin = self.source.pin(scope, &repository, request).await?;
        let mut commits = Vec::<Commit>::new();
        let mut cursor = Some(pin.commit.clone());
        while commits.len() < MAX_COMMITS {
            let Some(id) = cursor.take() else { break };
            if commits.iter().any(|item| item.id == id) {
                return Err(Error::Upstream);
            }
            let cached = previous
                .as_ref()
                .and_then(|data| data.commits.iter().find(|item| item.id == id));
            let commit = match cached {
                Some(commit) => commit.clone(),
                None => self.source.commit(&repository, &id, request).await?,
            };
            if commit.id != id || (commits.is_empty() && commit.tree != pin.tree) {
                return Err(Error::Upstream);
            }
            cursor = commit.parents.first().cloned();
            commits.push(commit);
        }
        let snapshot = Snapshot {
            branch: scope.branch.clone(),
            tip: pin.commit,
            boundary: if cursor.is_some() {
                Boundary::CommitLimit
            } else {
                Boundary::Root
            },
            commits,
        };
        if self.source.verify_repository(scope, request).await? != repository {
            return Err(Error::Conflict);
        }
        self.store.publish_history(
            scope,
            &snapshot,
            expected_due_ms,
            (self.now)(),
            trace.map(|context| context.parent),
        )?;
        Ok(snapshot)
    }
}

impl GitHub {
    #[must_use]
    pub fn with_history(
        mut self,
        source: Arc<dyn Source>,
        store: Arc<dyn Store>,
        now: impl Fn() -> i64 + Send + Sync + 'static,
    ) -> Self {
        self.history = Some(Collector::new(source, store, now));
        self
    }

    /// # Errors
    /// Rejects invalid, unconfigured, or unavailable history.
    pub fn history_state(&self, id: i64) -> Result<crate::domain::github::history::State, Error> {
        if id <= 0 {
            return Err(Error::InvalidSelection);
        }
        self.history.as_ref().ok_or(Error::Storage)?.state(id)
    }

    /// # Errors
    /// Rejects invalid, unauthorized, stale, or unavailable history refreshes.
    pub async fn refresh_history(
        &self,
        id: i64,
        trace: Option<TraceOrigin<'_>>,
    ) -> Result<Refresh, Error> {
        if id <= 0 {
            return Err(Error::InvalidSelection);
        }
        self.history
            .as_ref()
            .ok_or(Error::Storage)?
            .refresh(
                id,
                None,
                self.credentials.as_deref().ok_or(Error::Credentials)?,
                trace,
                |reference| self.store.expire(reference),
            )
            .await
    }

    /// Read a bounded comparison selected from the active history lineage.
    /// # Errors
    /// Rejects invalid, stale, unauthorized, or unavailable comparisons.
    pub async fn history_comparison(
        &self,
        id: i64,
        child: &str,
        trace: Option<TraceContext<'_>>,
    ) -> Result<crate::domain::github::history::comparison::Comparison, Error> {
        if id <= 0 {
            return Err(Error::InvalidSelection);
        }
        self.history
            .as_ref()
            .ok_or(Error::Storage)?
            .comparison(
                id,
                child,
                self.credentials.as_deref().ok_or(Error::Credentials)?,
                trace,
                |reference| self.store.expire(reference),
            )
            .await
    }

    /// Read durable evidence only when its child and parent remain in the active lineage.
    /// # Errors
    /// Rejects invalid selections or unavailable storage.
    pub fn history_evidence(
        &self,
        id: i64,
        child: &str,
    ) -> Result<Option<crate::domain::github::history::HistoryEvidence>, Error> {
        if id <= 0 {
            return Err(Error::InvalidSelection);
        }
        self.history
            .as_ref()
            .ok_or(Error::Storage)?
            .evidence(id, child)
    }

    /// Materialize a selected comparison as immutable, versioned paired evidence.
    /// # Errors
    /// Rejects invalid, stale, unauthorized, unavailable, or conflicting publication.
    pub async fn materialize_history(
        &self,
        id: i64,
        child: &str,
        trace: Option<TraceContext<'_>>,
    ) -> Result<crate::domain::github::history::HistoryEvidence, Error> {
        if id <= 0 {
            return Err(Error::InvalidSelection);
        }
        self.history
            .as_ref()
            .ok_or(Error::Storage)?
            .materialize(
                id,
                child,
                self.credentials.as_deref().ok_or(Error::Credentials)?,
                trace,
                |reference| self.store.expire(reference),
            )
            .await
    }
}
