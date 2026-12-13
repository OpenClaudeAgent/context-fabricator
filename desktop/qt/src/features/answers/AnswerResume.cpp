#include "Answers.h"

#include "BackendSupervisor.h"
#include "DefaultApi.h"

namespace ctxfab {
namespace {

using Api = openapi::DefaultApi;
using Worker = openapi::HttpRequestWorker;

} // namespace

QString Answers::resumeStage() const {
    switch (resumeStage_) {
    case ResumeChecking:
        return QStringLiteral("checking");
    case ResumeChooseSource:
        return QStringLiteral("chooseSource");
    case ResumeConfirm:
        return QStringLiteral("confirm");
    case ResumeIdle:
        return QStringLiteral("idle");
    }
    return {};
}

void Answers::prepareResume(const SavedAnswer &entry) {
    if (!entry.present() || busy())
        return;
    resumeQuestion_ = entry.question();
    checkResume(entry.scopeValue(), std::nullopt);
}

QStringList Answers::resumeSourceLabels() const {
    QStringList labels;
    labels.reserve(resumeAlternatives_.size());
    for (const auto &repo : resumeAlternatives_)
        labels.append(repo.getName() + QStringLiteral(" · ") + repo.getBranch());
    return labels;
}

void Answers::chooseResumeSource(int index) {
    if (resumeStage_ != ResumeChooseSource || busy() || index < 0 ||
        index > resumeAlternatives_.size())
        return;
    openapi::AnswerHistoryScope scope;
    if (index > 0) {
        const auto &repository = resumeAlternatives_.at(index - 1);
        scope.setRepositoryId(repository.getId());
        scope.setBranch(repository.getBranch());
    }
    checkResume(scope, std::nullopt);
}

void Answers::replaceDraft() {
    if (resumeStage_ == ResumeConfirm && !busy())
        checkResume(resumeScope_, question_);
}

void Answers::cancelResume() {
    resumeRequest_.cancel();
    const bool changedState = resumeStage_ != ResumeIdle || !resumeFeedback_.isEmpty();
    resumeStage_ = ResumeIdle;
    resumeQuestion_.clear();
    resumeScope_ = {};
    resumeAlternatives_.clear();
    resumeFeedback_.clear();
    if (changedState)
        emit changed();
}

void Answers::checkResume(const openapi::AnswerHistoryScope &scope,
                          std::optional<QString> approvedDraft) {
    const auto session = backend_.session();
    if (!session)
        return;
    resumeScope_ = scope;
    resumeStage_ = ResumeChecking;
    resumeAlternatives_.clear();
    resumeFeedback_.clear();
    auto *api = resumeRequest_.begin(*session);
    const auto rejected = [this](const QString &message) {
        resumeRequest_.cancel();
        resumeStage_ = ResumeIdle;
        resumeFeedback_ = message;
        emit changed();
    };
    connect(api, &Api::resolveAnswerHistoryScopeSignalFull, this,
            [this, rejected, approvedDraft = std::move(approvedDraft)](
                const Worker *worker, const openapi::AnswerHistoryResumeScope &resolved) {
                if (worker->getHttpResponseCode() != 200 || !resolved.isValid()) {
                    rejected(tr("Invalid response from the backend"));
                    return;
                }
                resumeRequest_.cancel();
                if (busy()) {
                    cancelResume();
                    return;
                }
                if (!resolved.isAvailable()) {
                    resumeAlternatives_ = resolved.getAlternatives();
                    resumeStage_ = ResumeChooseSource;
                    emit changed();
                    return;
                }
                if (!question_.trimmed().isEmpty() && question_ != resumeQuestion_ &&
                    (!approvedDraft || question_ != *approvedDraft)) {
                    resumeStage_ = ResumeConfirm;
                    emit changed();
                    return;
                }
                question_ = resumeQuestion_;
                applyResumedScope(resumeScope_, resolved.getRepository().getName());
                cancelResume();
                emit changed();
                emit historyQuestionResumed();
                refreshReadiness();
            });
    connect(api, &Api::resolveAnswerHistoryScopeSignalErrorFull, this,
            [rejected](const Worker *worker) {
                rejected(LocalApiRequest::rejection(*worker, tr("Backend request failed")));
            });
    api->resolveAnswerHistoryScope(resumeScope_);
    emit changed();
}

void Answers::applyResumedScope(const openapi::AnswerHistoryScope &scope, const QString &name) {
    repositoryId_ = scope.getRepositoryId();
    repositoryName_ = name;
    branch_ = scope.getBranch();
    historyCommit_ = scope.getHistoryCommit();
    actionsRunId_ = scope.getActionsRunId();
    actionsRunAttempt_ = scope.getActionsRunAttempt();
    result_ = {};
    traceId_.clear();
    feedback_.clear();
    sourceRefreshFeedback_.clear();
    readinessRequest_.cancel();
    readinessLoading_ = false;
    readiness_ = {};
}

openapi::AnswerHistoryScope Answers::currentScope() const {
    openapi::AnswerHistoryScope scope;
    if (repositoryId_ > 0) {
        scope.setRepositoryId(repositoryId_);
        scope.setBranch(branch_);
    }
    if (!historyCommit_.isEmpty())
        scope.setHistoryCommit(historyCommit_);
    if (actionsRunId_ > 0) {
        scope.setActionsRunId(actionsRunId_);
        scope.setActionsRunAttempt(actionsRunAttempt_);
    }
    return scope;
}

} // namespace ctxfab
