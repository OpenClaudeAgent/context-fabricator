//! Opt-in local journal of completed, verified answers.
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::github::GitHub;
use super::{Failure, answers::Answer};
use crate::domain::github::{ConfiguredRepository, Error, valid_branch};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Settings {
    pub revision: u32,
    pub enabled: bool,
    pub retention_days: u16,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            revision: 0,
            enabled: false,
            retention_days: 30,
        }
    }
}

impl Settings {
    /// # Errors
    /// Returns an error if retention is outside 1 to 365 days.
    pub fn validate(&self) -> Result<(), Failure> {
        if !(1..=365).contains(&self.retention_days) {
            return Err(Failure::InvalidAnswerHistoryRetention);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Scope {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repository_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub history_commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actions_run_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actions_run_attempt: Option<u32>,
}

#[derive(Serialize)]
pub struct ResumeRepository {
    id: i64,
    name: String,
    branch: String,
}

impl From<&ConfiguredRepository> for ResumeRepository {
    fn from(repo: &ConfiguredRepository) -> Self {
        Self {
            id: repo.repository.id,
            name: repo.repository.full_name.clone(),
            branch: repo.branch.clone(),
        }
    }
}

#[derive(Serialize)]
pub struct ResumeScope {
    available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    repository: Option<ResumeRepository>,
    alternatives: Vec<ResumeRepository>,
}

/// Resolve the exact original scope using local connector state.
///
/// # Errors
/// Rejects malformed scopes or unavailable local storage.
pub fn resume_scope(github: Option<&GitHub>, scope: &Scope) -> Result<ResumeScope, Failure> {
    let history = scope.history_commit.as_deref();
    let actions = match (scope.actions_run_id, scope.actions_run_attempt) {
        (None, None) => None,
        (Some(id), Some(attempt)) if id > 0 && attempt > 0 && history.is_none() => {
            Some((id, attempt))
        }
        _ => return Err(Failure::InvalidSearchScope),
    };
    let target = match (scope.repository_id, scope.branch.as_deref()) {
        (None, None) if history.is_none() && actions.is_none() => None,
        (Some(id), Some(branch)) if id > 0 && valid_branch(branch) => Some((id, branch)),
        _ => return Err(Failure::InvalidSearchScope),
    };
    if history.is_some_and(|commit| {
        commit.len() != 40 || !commit.bytes().all(|digit| digit.is_ascii_hexdigit())
    }) {
        return Err(Failure::InvalidSearchScope);
    }
    let snapshot = github
        .map(GitHub::local_snapshot)
        .transpose()
        .map_err(|_| Failure::Storage)?;
    let repos = snapshot
        .as_ref()
        .map_or(&[][..], |state| state.repositories.as_slice());
    let configured = target.and_then(|(id, branch)| {
        repos
            .iter()
            .find(|repo| repo.repository.id == id && repo.branch == branch)
    });
    let available = match (target, configured, github) {
        (None, _, _) => true,
        (Some((id, branch)), Some(repo), Some(github)) => match (history, actions) {
            (Some(child), _) if repo.features.history => match github.history_evidence(id, child) {
                Ok(evidence) => evidence.is_some_and(|item| item.branch == branch),
                Err(Error::Storage) => return Err(Failure::Storage),
                Err(_) => false,
            },
            (None, Some((run, attempt))) if repo.features.actions => {
                match github.actions_state(id) {
                    Ok(state) => state.snapshot.is_some_and(|snapshot| {
                        snapshot.branch == branch
                            && snapshot
                                .runs
                                .iter()
                                .any(|item| item.id == run && item.attempt == attempt)
                    }),
                    Err(Error::Storage) => return Err(Failure::Storage),
                    Err(_) => false,
                }
            }
            (None, None) => repo.features.current_code,
            _ => false,
        },
        _ => false,
    };
    Ok(ResumeScope {
        available,
        repository: configured.map(ResumeRepository::from),
        alternatives: if available {
            Vec::new()
        } else {
            repos
                .iter()
                .filter(|repo| repo.features.current_code)
                .map(ResumeRepository::from)
                .collect()
        },
    })
}

pub struct Capture {
    pub(crate) epoch: i64,
    pub(crate) purge_sequence: i64,
}
pub struct Record<'a> {
    pub question: &'a str,
    pub scope: &'a Scope,
    pub answer: &'a Answer,
    pub completed_at_ms: i64,
    pub trace_id: Option<Uuid>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: i64,
    pub question: String,
    pub scope: Scope,
    pub completed_at_ms: i64,
    pub expires_at_ms: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trace_id: Option<String>,
    pub answer: serde_json::Value,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub id: i64,
    pub question: String,
    pub completed_at_ms: i64,
    pub outcome: String,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub entries: Vec<Summary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_before_id: Option<i64>,
}

pub trait Journal: Send + Sync {
    /// # Errors
    /// Returns an error if settings cannot be read.
    fn settings(&self) -> Result<Settings, Failure>;
    /// # Errors
    /// Returns an error for invalid settings, a revision conflict, or unavailable storage.
    fn update(&self, input: Settings, now_ms: i64) -> Result<Settings, Failure>;
    /// # Errors
    /// Returns an error if the capture guard cannot be read.
    fn begin(&self) -> Result<Option<Capture>, Failure>;
    /// # Errors
    /// Returns an error if the completed answer cannot be stored.
    fn save(&self, capture: Capture, record: Record<'_>) -> Result<(), Failure>;
    /// # Errors
    /// Returns an error if a page cannot be read.
    fn list(&self, before_id: Option<i64>, now_ms: i64) -> Result<Page, Failure>;
    /// # Errors
    /// Returns an error if the entry cannot be read or decoded.
    fn get(&self, id: i64, now_ms: i64) -> Result<Option<Entry>, Failure>;
    /// # Errors
    /// Returns an error if the entry for the execution cannot be read or decoded.
    fn get_by_trace(&self, trace_id: Uuid, now_ms: i64) -> Result<Option<Entry>, Failure>;
    /// # Errors
    /// Returns an error if history cannot be cleared.
    fn clear(&self) -> Result<(), Failure>;
    /// # Errors
    /// Returns an error if expired history cannot be removed.
    fn prune(&self, now_ms: i64) -> Result<(), Failure>;
}
