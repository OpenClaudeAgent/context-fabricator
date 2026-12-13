use std::sync::Arc;

use ctxfab_inference::generation::Models;
use serde::Serialize;

use crate::application::{
    Failure, answers::Answers, github::GitHub, model_management::ModelManagement,
    ports::Repository as EvidenceRepository,
};
use crate::domain::{
    github::{Access, ConfiguredRepository, CredentialState, Snapshot},
    model::{ArtifactKind, Snapshot as Download, State as DownloadState},
};

pub(crate) struct ReadinessQuery {
    pub scope: Option<(i64, String)>,
    pub include_repositories: bool,
    pub include_freshness: bool,
}

enum ReadinessInputs {
    SourceBlocked(Readiness),
    CheckModel {
        query: ReadinessQuery,
        github: Option<Snapshot>,
        models: Models,
    },
}

impl ReadinessQuery {
    fn selected(&self) -> Option<(i64, &str)> {
        self.scope
            .as_ref()
            .map(|(id, branch)| (*id, branch.as_str()))
    }

    fn with_source_details(&self, readiness: Readiness, github: Option<&Snapshot>) -> Readiness {
        readiness.with_source_details(
            github,
            self.selected(),
            self.include_repositories,
            self.include_freshness,
        )
    }

    pub async fn execute(
        self,
        repository: Arc<dyn EvidenceRepository>,
        github: Option<Arc<GitHub>>,
        answers: Option<Arc<Answers>>,
        downloads: Option<Arc<ModelManagement>>,
    ) -> Result<Readiness, Failure> {
        let outcome = tokio::task::spawn_blocking(move || {
            let has_evidence = self.scope.is_none() && repository.has_answer_evidence()?;
            let github = github
                .filter(|_| self.include_repositories || self.include_freshness || !has_evidence)
                .map(|github| github.local_snapshot())
                .transpose()
                .map_err(|_| Failure::Storage)?;
            if let Some(blocker) =
                Readiness::sources(github.as_ref(), self.selected(), has_evidence)
            {
                return Ok(ReadinessInputs::SourceBlocked(
                    self.with_source_details(blocker, github.as_ref()),
                ));
            }
            let models = answers
                .map(|answers| answers.models())
                .transpose()
                .map_err(|_| Failure::Storage)?
                .unwrap_or_default();
            Ok::<_, Failure>(ReadinessInputs::CheckModel {
                query: self,
                github,
                models,
            })
        })
        .await
        .map_err(|_| Failure::Storage)??;
        let (query, github, models) = match outcome {
            ReadinessInputs::SourceBlocked(blocker) => return Ok(blocker),
            ReadinessInputs::CheckModel {
                query,
                github,
                models,
            } => (query, github, models),
        };
        let active = models.active_profile.is_some();
        let installed = !models.profiles.is_empty();
        let downloads = if let Some(downloads) = downloads.filter(|_| !active && !installed) {
            downloads.snapshot().await.map_err(|_| Failure::Storage)?
        } else {
            Vec::new()
        };
        Ok(query.with_source_details(
            Readiness::model(active, installed, &downloads),
            github.as_ref(),
        ))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Action {
    ConnectGitHub,
    AddRepository,
    OpenRepository,
    ChooseModel,
    ManageModels,
    ChooseSources,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Readiness {
    can_ask: bool,
    waiting: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    action: Option<Action>,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    repository: Option<Repository>,
    #[serde(skip_serializing_if = "Option::is_none")]
    searchable_repositories: Option<Vec<Repository>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_freshness: Option<SourceFreshness>,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    files_staged: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    download_progress: Option<f64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Repository {
    id: i64,
    name: String,
    branch: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SourceFreshness {
    sources: Vec<SourceStatus>,
    updating: usize,
    needs_attention: usize,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
enum SourceState {
    Preparing,
    Ready,
    Refreshing,
    Waiting,
    Failed,
    Unavailable,
    Empty,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SourceStatus {
    repository: Repository,
    state: SourceState,
    can_retry: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    published_at_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    staged_files: Option<u32>,
}

impl From<&ConfiguredRepository> for SourceStatus {
    fn from(configured: &ConfiguredRepository) -> Self {
        let collection = configured.code_collection.as_ref();
        let searchable = has_searchable_branch(configured);
        let state = match collection.map(|status| status.phase) {
            Some("retry" | "throttled") => SourceState::Waiting,
            Some("failed") => SourceState::Failed,
            Some("credentials" | "disabled") => SourceState::Unavailable,
            Some("succeeded") if searchable => SourceState::Ready,
            Some("succeeded") => SourceState::Empty,
            _ if searchable => SourceState::Refreshing,
            _ => SourceState::Preparing,
        };
        Self {
            repository: Repository::from(configured),
            state,
            can_retry: matches!(state, SourceState::Failed)
                && collection.is_some_and(|status| status.can_refresh),
            commit: collection
                .filter(|_| searchable)
                .and_then(|status| status.commit.clone()),
            published_at_ms: collection
                .filter(|_| searchable)
                .and_then(|status| status.published_at_ms),
            staged_files: collection
                .and_then(|status| status.pending.as_ref())
                .map(|pending| pending.staged_files),
        }
    }
}

impl Readiness {
    fn ready() -> Self {
        Self {
            can_ask: true,
            waiting: false,
            action: None,
            message: None,
            repository: None,
            searchable_repositories: None,
            source_freshness: None,
            detail: None,
            files_staged: None,
            download_progress: None,
        }
    }

    fn blocked(message: &'static str, action: Action) -> Self {
        Self {
            can_ask: false,
            action: Some(action),
            message: Some(message),
            ..Self::ready()
        }
    }

    fn for_repository(mut self, configured: &ConfiguredRepository) -> Self {
        self.repository = Some(Repository::from(configured));
        self
    }

    pub(crate) fn with_searchable_repositories(
        mut self,
        repositories: &[ConfiguredRepository],
        scope: Option<(i64, &str)>,
    ) -> Self {
        self.searchable_repositories = Some(
            repositories
                .iter()
                .filter(|repository| {
                    in_code_scope(repository, scope) && has_searchable_branch(repository)
                })
                .map(Repository::from)
                .collect(),
        );
        self
    }

    fn with_source_details(
        mut self,
        github: Option<&Snapshot>,
        scope: Option<(i64, &str)>,
        include_repositories: bool,
        include_freshness: bool,
    ) -> Self {
        let repositories = github.map_or(&[][..], |state| state.repositories.as_slice());
        if include_repositories {
            self = self.with_searchable_repositories(repositories, scope);
        }
        if include_freshness {
            let sources: Vec<_> = repositories
                .iter()
                .filter(|repository| in_code_scope(repository, scope))
                .map(SourceStatus::from)
                .collect();
            let updating = sources
                .iter()
                .filter(|source| {
                    matches!(
                        source.state,
                        SourceState::Preparing | SourceState::Refreshing | SourceState::Waiting
                    )
                })
                .count();
            let needs_attention = sources
                .iter()
                .filter(|source| {
                    matches!(
                        source.state,
                        SourceState::Failed | SourceState::Unavailable | SourceState::Empty
                    )
                })
                .count();
            self.source_freshness = Some(SourceFreshness {
                sources,
                updating,
                needs_attention,
            });
        }
        self
    }

    fn sources(
        github: Option<&Snapshot>,
        scope: Option<(i64, &str)>,
        has_evidence: bool,
    ) -> Option<Self> {
        if scope.is_none() && (has_evidence || github.is_none()) {
            return None;
        }
        let github = github?;
        let repository = if let Some((id, branch)) = scope {
            let repository = github
                .repositories
                .iter()
                .find(|repo| in_code_scope(repo, Some((id, branch))));
            if repository.is_none() {
                return Some(Self::blocked(
                    "The selected branch is no longer configured.",
                    Action::ChooseSources,
                ));
            }
            repository
        } else {
            github
                .repositories
                .iter()
                .find(|repo| repo.features.current_code)
        };
        let Some(repository) = repository else {
            return Some(if github.credential != CredentialState::Connected {
                Self::blocked(
                    "Connect GitHub to search a repository.",
                    Action::ConnectGitHub,
                )
            } else if github.repositories.is_empty() {
                Self::blocked(
                    "Add a repository to start syncing its branch.",
                    Action::AddRepository,
                )
            } else {
                Self::blocked(
                    "Enable branch sync for a repository.",
                    Action::ChooseSources,
                )
            });
        };
        Self::branch(github.credential, repository)
    }

    fn branch(credential: CredentialState, repository: &ConfiguredRepository) -> Option<Self> {
        let collection = repository.code_collection.as_ref();
        if has_searchable_branch(repository) {
            return None;
        }
        let mut readiness = if credential != CredentialState::Connected {
            Self::blocked(
                "Reconnect GitHub to sync this branch.",
                Action::ConnectGitHub,
            )
        } else if repository.contents == Access::Unavailable
            || collection.is_some_and(|status| status.phase == "credentials")
        {
            Self::blocked(
                "GitHub branch access needs attention.",
                Action::OpenRepository,
            )
        } else {
            match collection.map(|status| status.phase) {
                Some("failed") => Self::blocked("Branch sync failed.", Action::OpenRepository),
                Some("succeeded") => Self::blocked(
                    "This branch has no searchable files.",
                    Action::OpenRepository,
                ),
                Some("retry" | "throttled") => Self {
                    waiting: true,
                    ..Self::blocked("Branch sync will retry.", Action::OpenRepository)
                },
                _ => Self {
                    waiting: true,
                    ..Self::blocked(
                        "Syncing the branch for the first time…",
                        Action::OpenRepository,
                    )
                },
            }
        };
        if let Some(status) = collection {
            readiness.detail.clone_from(&status.error);
            readiness.files_staged = status.pending.as_ref().map(|pending| pending.staged_files);
        }
        Some(readiness.for_repository(repository))
    }

    fn model(has_active: bool, has_installed: bool, downloads: &[Download]) -> Self {
        if has_active {
            return Self::ready();
        }
        if has_installed {
            return Self {
                can_ask: false,
                message: Some("Select an installed answer model."),
                ..Self::ready()
            };
        }
        let mut candidates = downloads
            .iter()
            .filter(|download| download.kind == Some(ArtifactKind::Generation));
        if let Some(download) = candidates.clone().find(|download| {
            matches!(
                download.state,
                DownloadState::Installing | DownloadState::Pausing
            )
        }) {
            let mut readiness = Self::blocked("Preparing the answer model…", Action::ManageModels);
            readiness.waiting = true;
            if download.total_bytes > 0 && download.downloaded_bytes > 0 {
                readiness.download_progress = Some(
                    f64::from(
                        u32::try_from(
                            (u128::from(download.downloaded_bytes) * 1000
                                / u128::from(download.total_bytes))
                            .min(1000),
                        )
                        .unwrap_or(1000),
                    ) / 1000.0,
                );
            }
            return readiness;
        }
        if let Some(download) = candidates.find(|download| {
            matches!(
                download.state,
                DownloadState::Paused | DownloadState::Interrupted | DownloadState::Failed
            )
        }) {
            let mut readiness = Self::blocked(
                match download.state {
                    DownloadState::Paused => "Answer model download is paused.",
                    DownloadState::Failed => "Answer model download failed.",
                    _ => "Answer model download was interrupted.",
                },
                Action::ManageModels,
            );
            readiness.detail = match download.error {
                Some("model_transfer_failed") => Some("Retry to resume the download."),
                Some("model_integrity_failed") => Some("The download did not pass verification."),
                Some("model_storage_limit") => {
                    Some("Free disk space or raise the inference artifact limit in Settings.")
                }
                Some("model_installation_unavailable") => {
                    Some("Model installation is currently unavailable.")
                }
                _ => None,
            }
            .map(str::to_owned);
            return readiness;
        }
        Self::blocked(
            "Set up a local model to start asking questions.",
            Action::ChooseModel,
        )
    }
}

impl From<&ConfiguredRepository> for Repository {
    fn from(configured: &ConfiguredRepository) -> Self {
        Self {
            id: configured.repository.id,
            name: configured.repository.full_name.clone(),
            branch: configured.branch.clone(),
        }
    }
}

fn has_searchable_branch(repository: &ConfiguredRepository) -> bool {
    repository
        .code_collection
        .as_ref()
        .and_then(|status| status.published_files)
        .is_some_and(|count| count > 0)
}

fn in_code_scope(repository: &ConfiguredRepository, scope: Option<(i64, &str)>) -> bool {
    repository.features.current_code
        && scope.is_none_or(|(id, branch)| {
            repository.repository.id == id && repository.branch == branch
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::github::{
        Features, Repository as GitHubRepository, current::CollectionStatus,
    };

    fn configured(phase: &'static str, files: Option<u32>) -> ConfiguredRepository {
        ConfiguredRepository {
            repository: GitHubRepository {
                id: 42,
                full_name: "fixture/alpha".into(),
                default_branch: "main".into(),
                private: false,
            },
            branch: "main".into(),
            interval_minutes: 60,
            features: Features {
                current_code: true,
                history: false,
                actions: false,
                code_graph: false,
            },
            contents: Access::Available,
            actions: Access::Unchecked,
            verified: true,
            token_setup: None,
            code_collection: Some(CollectionStatus {
                phase,
                can_refresh: false,
                next_at_ms: None,
                last_checked_at_ms: None,
                published_at_ms: None,
                commit: None,
                published_files: files,
                pending: None,
                error: None,
            }),
            history_activity: None,
            actions_activity: None,
        }
    }

    #[test]
    fn first_sync_recovers_in_repository_without_blocking_retained_code()
    -> Result<(), Box<dyn std::error::Error>> {
        for (phase, waiting, expected) in [
            (
                "credentials",
                false,
                "GitHub branch access needs attention.",
            ),
            ("queued", true, "Syncing the branch for the first time…"),
            ("failed", false, "Branch sync failed."),
            ("succeeded", false, "This branch has no searchable files."),
            ("retry", true, "Branch sync will retry."),
        ] {
            let repo = configured(phase, None);
            let readiness = Readiness::branch(CredentialState::Connected, &repo)
                .ok_or("first sync must remain visible")?;
            assert_eq!(readiness.message, Some(expected));
            assert_eq!(readiness.action, Some(Action::OpenRepository));
            assert_eq!(readiness.waiting, waiting);
        }
        let retained = configured("failed", Some(2));
        assert!(Readiness::branch(CredentialState::ReconnectRequired, &retained).is_none());
        Ok(())
    }

    #[test]
    fn overview_lists_only_searchable_current_branches_in_the_requested_scope()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut disabled = configured("disabled", Some(2));
        disabled.repository.id = 40;
        disabled.features.current_code = false;
        let mut queued = configured("queued", None);
        queued.repository.id = 41;
        let retained = configured("failed", Some(2));
        let mut other = configured("succeeded", Some(1));
        other.repository.id = 43;
        other.branch = "trunk".into();
        let repos = [disabled, queued, retained, other];

        let summary = Readiness::model(true, true, &[]).with_searchable_repositories(&repos, None);
        let data = serde_json::to_value(summary)?;
        assert_eq!(
            data["searchableRepositories"].as_array().map(Vec::len),
            Some(2)
        );
        assert_eq!(data["searchableRepositories"][0]["id"], 42);

        let summary = Readiness::model(false, false, &[])
            .with_searchable_repositories(&repos, Some((43, "trunk")));
        let data = serde_json::to_value(summary)?;
        assert_eq!(data["canAsk"], false);
        assert_eq!(
            data["searchableRepositories"].as_array().map(Vec::len),
            Some(1)
        );
        assert_eq!(data["searchableRepositories"][0]["branch"], "trunk");
        Ok(())
    }

    #[test]
    fn installed_active_model_wins_over_other_downloads() {
        let download = Download {
            profile: "fixture".into(),
            label: None,
            kind: Some(ArtifactKind::Generation),
            source: None,
            setup_role: None,
            preferred_for_setup: None,
            deletion_block: None,
            state: DownloadState::Failed,
            installation_stage: None,
            operation_id: None,
            downloaded_bytes: 0,
            total_bytes: 100,
            error: Some("model_transfer_failed"),
        };
        let downloads = [download];
        let blocked = Readiness::model(false, false, &downloads);
        assert_eq!(blocked.action, Some(Action::ManageModels));
        assert_eq!(
            blocked.detail.as_deref(),
            Some("Retry to resume the download.")
        );
        assert!(Readiness::model(true, true, &downloads).can_ask);
        let installed = Readiness::model(false, true, &downloads);
        assert_eq!(installed.message, Some("Select an installed answer model."));
        assert!(installed.action.is_none());
    }
}
