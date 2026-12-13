#include "GitHubConnectorRequest.h"

#include <QSet>

#include <algorithm>

namespace ctxfab {

void GitHubConnector::clearDiscovery() {
    discovered_.clear();
    candidateList_.replace({});
    candidatePage_ = 0;
}

void GitHubConnector::discover() {
    if (credential() == Connected && !busy_) {
        clearDiscovery();
        loadCandidates(1);
    }
}

void GitHubConnector::loadMoreCandidates() {
    if (moreCandidates()) {
        loadCandidates(candidatePage_);
    }
}

void GitHubConnector::buildCandidateRows() {
    QSet<qint64> configuredIds;
    if (state_) {
        for (const auto &item : state_->getRepositories()) {
            configuredIds.insert(item.getRepository().getId());
        }
    }
    QList<GitHubRepositoryEntry> entries;
    for (const auto &repository : discovered_) {
        if (!configuredIds.contains(repository.getId()) &&
            repository.getFullName().contains(filter_, Qt::CaseInsensitive)) {
            entries.append(GitHubRepositoryEntry(repository));
        }
    }
    candidateList_.replace(std::move(entries));
}

void GitHubConnector::filterCandidates(const QString &filter) {
    filter_ = filter.trimmed();
    buildCandidateRows();
    emit changed();
}

void GitHubConnector::loadCandidates(int page) {
    auto *api = begin(
        &Api::discoverGitHubRepositoriesSignalFull, &Api::discoverGitHubRepositoriesSignalErrorFull,
        [this, page](const openapi::GitHubDiscovery &result) {
            for (const auto &repository : result.getRepositories()) {
                const auto duplicate = std::ranges::any_of(discovered_, [&](const auto &item) {
                    return item.getId() == repository.getId();
                });
                if (!duplicate) {
                    discovered_.append(repository);
                }
            }
            candidatePage_ = result.getNextPage() > page ? result.getNextPage() : 0;
            const auto traffic = result.getTraffic();
            if (traffic.isValid()) {
                state_->setTraffic(traffic);
            }
            buildCandidateRows();
            finish();
        });
    if (api) {
        api->discoverGitHubRepositories(page);
    }
}

void GitHubConnector::chooseCandidate(int row) {
    const auto candidate = candidateList_.entryAt(row);
    if (credential() == Connected && !busy_ && candidate.id() > 0) {
        createDraft(candidate.name(), candidate.branch(), 0);
        emit changed();
    }
}

void GitHubConnector::loadMoreBranches() {
    if (editing() && credential() == Connected && !review_ && !busy_) {
        loadBranches(branchPage_ > 0 ? branchPage_ : 1);
    }
}

QStringList GitHubConnector::matchingBranches() const {
    return branches_.filter(branchFilter_, Qt::CaseInsensitive);
}

void GitHubConnector::filterBranches(const QString &filter) {
    branchFilter_ = filter.trimmed();
    emit changed();
}

void GitHubConnector::clearBranches() {
    branches_.clear();
    branchFilter_.clear();
    branchPage_ = 0;
    branchesLoaded_ = false;
}

void GitHubConnector::loadBranches(int page) {
    auto *api = begin(&Api::listGitHubRepositoryBranchesSignalFull,
                      &Api::listGitHubRepositoryBranchesSignalErrorFull,
                      [this, page](const openapi::GitHubBranchPage &result) {
                          if (page == 1) {
                              branches_.clear();
                          }
                          for (const auto &branch : result.getBranches()) {
                              if (!branches_.contains(branch)) {
                                  branches_.append(branch);
                              }
                          }
                          branchPage_ = result.getNextPage() > page ? result.getNextPage() : 0;
                          branchesLoaded_ = true;
                          finish();
                      });
    if (api) {
        api->listGitHubRepositoryBranches(draft_->getExpectedId(), state_->getRevision(), page);
    }
}

} // namespace ctxfab
