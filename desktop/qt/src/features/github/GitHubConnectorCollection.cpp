#include "GitHubConnector.h"

#include "BackendSupervisor.h"
#include "GitHubConnectorRequest.h"

#include <QDateTime>

namespace ctxfab {

void GitHubConnector::setCollectionVisible(bool visible) {
    if (collectionVisible_ == visible) {
        return;
    }
    collectionVisible_ = visible;
    if (visible) {
        reload();
    } else {
        stopCollectionPoll();
    }
}

void GitHubConnector::scheduleCollectionPoll() {
    if (!collectionVisible_ || busy_ || !state_ || !collectionFeedback_.isEmpty()) {
        return;
    }
    const auto now = QDateTime::currentMSecsSinceEpoch();
    int delay = -1;
    const auto repositories = state_->getRepositories();
    for (const auto &repository : repositories) {
        const int candidate = GitHubCollection(repository.getCodeCollection()).pollDelay(now);
        if (candidate >= 0 && (delay < 0 || candidate < delay)) {
            delay = candidate;
        }
    }
    if (delay >= 0) {
        collectionTimer_.start(delay);
    }
}

void GitHubConnector::stopCollectionPoll() {
    collectionTimer_.stop();
    if (polling_) {
        request_.cancel();
        polling_ = false;
    }
}

void GitHubConnector::pollCollection() {
    const auto session = backend_.session();
    if (!session) {
        finishCollectionPoll(QT_TR_NOOP("Backend session unavailable"));
        return;
    }
    auto *api = request_.begin(*session);
    polling_ = true;
    connect(api, &Api::readGitHubStateSignalFull, this,
            [this](const Worker *worker, const openapi::GitHubState &state) {
                if (worker->getHttpResponseCode() == 200 && validState(state)) {
                    updateState(state, DraftResult::Preserve);
                    finishCollectionPoll();
                } else {
                    finishCollectionPoll(QT_TR_NOOP("Invalid response from the backend"));
                }
            });
    connect(api, &Api::readGitHubStateSignalErrorFull, this, [this](const Worker *worker) {
        finishCollectionPoll(
            LocalApiRequest::rejection(*worker, QT_TR_NOOP("Backend request failed")));
    });
    api->readGitHubState();
}

void GitHubConnector::finishCollectionPoll(const QString &feedback) {
    stopCollectionPoll();
    collectionFeedback_ = feedback;
    scheduleCollectionPoll();
    emit changed();
}

GitHubCollection GitHubConnector::draftCollection() const {
    const auto repo = configuredDraft();
    if (!repo) {
        return {};
    }
    const auto features = repo->getFeatures();
    return GitHubCollection(repo->getCodeCollection(),
                            features.isCodeGraph() && !features.isCurrentCode());
}

bool GitHubConnector::canRefreshBranch() const {
    if (credential() != Connected || review_ || !editing()) {
        return false;
    }
    const auto repo = configured(draft_->getExpectedId());
    if (!repo) {
        return false;
    }
    if (repo->getCodeCollection().isCanRefresh()) {
        return true;
    }
    const auto features = repo->getFeatures();
    return draftDataPaused() && (features.isCurrentCode() || features.isCodeGraph()) &&
           repo->getContents().getValue() == openapi::GitHubAccess::eGitHubAccess::AVAILABLE;
}

void GitHubConnector::refreshBranch() {
    if (!canRefreshBranch()) {
        return;
    }
    const auto id = draft_->getExpectedId();
    if (auto *api = beginCommand(&Api::refreshGitHubCurrentCodeSignalErrorFull,
                                 ConflictHandling::ReviewDraft)) {
        draftDataRequest_.cancel();
        connect(
            api, &Api::refreshGitHubCurrentCodeSignalFull, this,
            [this](const Worker *worker, const openapi::RefreshGitHubCurrentCode_200_response &) {
                const openapi::GitHubState state(QString::fromUtf8(worker->response));
                if (worker->getHttpResponseCode() != 202 || !validState(state)) {
                    finish(QT_TR_NOOP("Invalid response from the backend"));
                    return;
                }
                draftDataPaused_ = false;
                draftDataFeedback_.clear();
                updateState(state, DraftResult::Preserve);
                finish();
            });
        api->refreshGitHubCurrentCode(id, true);
    }
}

std::optional<openapi::GitHubConfiguredRepository> GitHubConnector::graphRepository() const {
    const auto repo = configuredDraft();
    return repo && repo->getFeatures().isCodeGraph() ? repo : std::nullopt;
}

bool GitHubConnector::hasCommitHistory() const {
    const auto repo = configuredDraft();
    return repo && repo->getFeatures().isHistory();
}

bool GitHubConnector::canRefreshHistory() const {
    const auto repo = configuredDraft();
    return repo && repo->getFeatures().isHistory() && credential() == Connected &&
           repo->isVerified() &&
           repo->getContents().getValue() == openapi::GitHubAccess::eGitHubAccess::AVAILABLE;
}

QList<GitHubCollectionTraceLink> GitHubConnector::historyTraces() const {
    const auto repo = configuredDraft();
    return repo ? GitHubCollectionTraceLink::links(repo->getHistoryActivity())
                : QList<GitHubCollectionTraceLink>{};
}

QList<GitHubCollectionTraceLink> GitHubConnector::actionsTraces() const {
    const auto repo = configuredDraft();
    return repo ? GitHubCollectionTraceLink::links(repo->getActionsActivity())
                : QList<GitHubCollectionTraceLink>{};
}

void GitHubConnector::refreshHistory() {
    if (!canRefreshHistory()) {
        return;
    }
    const auto repo = *configuredDraft();
    if (auto *api = startCommand(90000)) {
        connect(api, &Api::refreshGitHubHistorySignalFull, this,
                [this, api, branch = repo.getBranch()](const Worker *worker,
                                                       const openapi::GitHubHistory &history) {
                    const bool published = worker->getHttpResponseCode() == 200 &&
                                           history.isValid() && history.getBranch() == branch;
                    loadDraftData();
                    readCollectionState(
                        *api, published ? QT_TR_NOOP("Code history refreshed.")
                                        : QT_TR_NOOP("Invalid response from the backend"));
                });
        connect(api, &Api::refreshGitHubHistorySignalErrorFull, this,
                [this, api](const Worker *worker) {
                    loadDraftData();
                    readCollectionState(*api, LocalApiRequest::rejection(
                                                  *worker, QT_TR_NOOP("Backend request failed")));
                });
        api->refreshGitHubHistory(repo.getRepository().getId());
    }
}

bool GitHubConnector::canBrowseGraph() const { return graphRepository().has_value(); }

void GitHubConnector::browseGraph() {
    if (const auto repo = graphRepository(); repo && !busy_) {
        const auto identity = repo->getRepository();
        emit graphRequested(identity.getId(), identity.getFullName(), repo->getBranch());
    }
}

void GitHubConnector::refreshGraphSource(const QString &branch) {
    if (const auto repo = graphRepository(); repo && repo->getBranch() == branch) {
        refreshBranch();
    }
}

} // namespace ctxfab
