#include "Answers.h"

#include "BackendSupervisor.h"
#include "DefaultApi.h"

#include <QLocale>
#include <QRegularExpression>
#include <QUuid>

#include <algorithm>

namespace ctxfab {
namespace {

using Api = openapi::DefaultApi;
using Worker = openapi::HttpRequestWorker;
constexpr int SessionQuestionLimit = 20;

[[maybe_unused]] constexpr const char *ReadinessMessages[] = {
    QT_TRANSLATE_NOOP("AnswerReadiness", "The selected branch is no longer configured."),
    QT_TRANSLATE_NOOP("AnswerReadiness", "Connect GitHub to search a repository."),
    QT_TRANSLATE_NOOP("AnswerReadiness", "Add a repository to start syncing its branch."),
    QT_TRANSLATE_NOOP("AnswerReadiness", "Enable branch sync for a repository."),
    QT_TRANSLATE_NOOP("AnswerReadiness", "Reconnect GitHub to sync this branch."),
    QT_TRANSLATE_NOOP("AnswerReadiness", "GitHub branch access needs attention."),
    QT_TRANSLATE_NOOP("AnswerReadiness", "Branch sync failed."),
    QT_TRANSLATE_NOOP("AnswerReadiness", "This branch has no searchable files."),
    QT_TRANSLATE_NOOP("AnswerReadiness", "Branch sync will retry."),
    QT_TRANSLATE_NOOP("AnswerReadiness", "Syncing the branch for the first time…"),
    QT_TRANSLATE_NOOP("AnswerReadiness", "Preparing the answer model…"),
    QT_TRANSLATE_NOOP("AnswerReadiness", "Answer model download is paused."),
    QT_TRANSLATE_NOOP("AnswerReadiness", "Answer model download failed."),
    QT_TRANSLATE_NOOP("AnswerReadiness", "Answer model download was interrupted."),
    QT_TRANSLATE_NOOP("AnswerReadiness", "Select an installed answer model."),
    QT_TRANSLATE_NOOP("AnswerReadiness", "Retry to resume the download."),
    QT_TRANSLATE_NOOP("AnswerReadiness", "The download did not pass verification."),
    QT_TRANSLATE_NOOP("AnswerReadiness",
                      "Free disk space or raise the inference artifact limit in Settings."),
    QT_TRANSLATE_NOOP("AnswerReadiness", "Model installation is currently unavailable."),
    QT_TRANSLATE_NOOP("AnswerReadiness", "Set up a local model to start asking questions."),
};

QString answerTraceId(const Worker &worker) {
    static const QRegularExpression pattern(QStringLiteral("\\A[0-9a-f]{32}\\z"));
    const auto headers = worker.getResponseHeaders();
    for (auto it = headers.cbegin(); it != headers.cend(); ++it) {
        if (it.key().compare(QLatin1StringView("X-Context-Trace-Id"), Qt::CaseInsensitive) == 0 &&
            pattern.match(it.value()).hasMatch()) {
            return it.value();
        }
    }
    return {};
}

bool delivered(const openapi::LocalAnswer &answer) {
    if (!answer.isValid()) {
        return false;
    }
    if (answer.getOutcome() == "insufficientEvidence") {
        return answer.getCitations().isEmpty();
    }
    return answer.getOutcome() == "answered" && !answer.getText().trimmed().isEmpty() &&
           !answer.getCitations().isEmpty();
}

} // namespace

QString SessionQuestion::outcome() const {
    switch (outcome_) {
    case Outcome::Answered:
        return tr("Answered");
    case Outcome::Abstained:
        return tr("Insufficient evidence");
    case Outcome::Ended:
        return tr("Request ended");
    }
    return {};
}

Answers::Answers(BackendSupervisor &backend) : backend_(backend) {
    connect(&backend_, &BackendSupervisor::changed, this, &Answers::backendChanged);
    progressPoll_.setInterval(350);
    connect(&progressPoll_, &QTimer::timeout, this, &Answers::refreshProgress);
}

bool Answers::ready() const { return backend_.session().has_value(); }

bool Answers::canAsk() const {
    return ready() && !busy() && !modelsBusy() && activeModelIndex() >= 0 &&
           (pinnedScope() || !readiness_.is_can_ask_Set() || readiness_.isCanAsk()) &&
           !question_.trimmed().isEmpty() && !questionTooLong();
}

bool Answers::questionTooLong() const { return question_.trimmed().toUcs4().size() > 512; }

QStringList Answers::modelLabels() const {
    QStringList labels;
    const auto profiles = models_.getProfiles();
    labels.reserve(profiles.size());
    for (const auto &profile : profiles) {
        labels.append(profile.getLabel());
    }
    return labels;
}

int Answers::activeModelIndex() const {
    const auto active = activeModel();
    const auto profiles = models_.getProfiles();
    const auto found = std::ranges::find_if(
        profiles, [&active](const auto &profile) { return profile.getId() == active; });
    return found == profiles.end() ? -1 : static_cast<int>(found - profiles.begin());
}

QStringList Answers::modelProfileIds() const {
    QStringList ids;
    const auto profiles = models_.getProfiles();
    ids.reserve(profiles.size());
    for (const auto &profile : profiles) {
        ids.append(profile.getId());
    }
    return ids;
}

QString Answers::questionForTrace(const QString &traceId) const {
    const auto found = std::ranges::find(sessionQuestions_, traceId, &SessionQuestion::traceId);
    return found == sessionQuestions_.end() ? QString{} : found->text();
}

void Answers::setQuestion(const QString &question) {
    if (question != question_) {
        question_ = question;
        emit changed();
    }
}

void Answers::backendChanged() {
    stopProgress();
    answerRequest_.cancel();
    cancellationRequest_.cancel();
    modelsRequest_.cancel();
    readinessRequest_.cancel();
    sourceRefreshRequest_.cancel();
    readiness_ = {};
    readinessLoading_ = false;
    readinessUnavailable_ = false;
    sourceRefreshPending_ = false;
    sourceRefreshFeedback_.clear();
    cancelResume();
    requestId_.clear();
    submittedQuestion_.clear();
    traceId_.clear();
    feedback_.clear();
    modelFeedback_.clear();
    requestedModel_.clear();
    purgedRepositories_.clear();
    rememberRequest_ = false;
    result_ = {};
    models_ = {};
    cancelling_ = false;
    modelsBusy_ = false;
    emit changed();
    refreshModels();
}

void Answers::refreshModels() {
    if (!modelsBusy_) {
        loadModels({});
    }
}

QStringList Answers::searchableBranches() const {
    QStringList branches;
    const auto repositories = readiness_.getSearchableRepositories();
    branches.reserve(repositories.size());
    for (const auto &repository : repositories) {
        branches.append(repository.getName() + QStringLiteral(" · ") + repository.getBranch());
    }
    return branches;
}

QString Answers::selectedBranch() const {
    return repositoryId_ > 0 ? repositoryName_ + QStringLiteral(" · ") + branch_ : QString{};
}

QString Answers::readinessMessage() const {
    if (pinnedScope())
        return {};
    return QCoreApplication::translate("AnswerReadiness",
                                       readiness_.getMessage().toUtf8().constData());
}

QString Answers::readinessDetail() const {
    QStringList details;
    if (repositoryId_ == 0 && readiness_.is_repository_Set()) {
        const auto repository = readiness_.getRepository();
        details.append(repository.getName() + QStringLiteral(" · ") + repository.getBranch());
    }
    if (readiness_.is_detail_Set()) {
        details.append(QCoreApplication::translate("AnswerReadiness",
                                                   readiness_.getDetail().toUtf8().constData()));
    }
    if (const auto files = readiness_.getFilesStaged(); files > 0) {
        details.append(tr("Files collected: %1").arg(QLocale().toString(files)));
    }
    return details.join(QLatin1Char('\n'));
}

double Answers::readinessProgress() const {
    return readiness_.is_download_progress_Set() ? readiness_.getDownloadProgress() : -1;
}

QList<AnswerSourceEntry> Answers::sourceEntries() const {
    if (pinnedScope())
        return {};
    const auto sources = readiness_.getSourceFreshness().getSources();
    QList<AnswerSourceEntry> entries;
    entries.reserve(sources.size());
    for (const auto &source : sources)
        entries.emplaceBack(source);
    return entries;
}

void Answers::selectBranch(const QString &id, const QString &name, const QString &branch) {
    const auto repositoryId = id.toLongLong();
    if (busy() || (repositoryId == repositoryId_ && branch == branch_ && !pinnedScope())) {
        return;
    }
    openapi::AnswerHistoryScope scope;
    if (repositoryId > 0) {
        scope.setRepositoryId(repositoryId);
        scope.setBranch(branch);
    }
    applyResumedScope(scope, name);
    emit changed();
    refreshReadiness();
}

void Answers::clearBranch() { selectBranch({}, {}, {}); }

void Answers::refreshReadiness() { loadReadiness(false); }

void Answers::refreshOverviewReadiness() { loadReadiness(true); }

void Answers::retrySource(const QString &id, const QString &branch) {
    const auto session = backend_.session();
    const auto sources = readiness_.getSourceFreshness().getSources();
    const auto repository = id.toLongLong();
    if (!session || sourceRefreshPending_ || std::ranges::none_of(sources, [&](const auto &source) {
            return source.getRepository().getId() == repository &&
                   source.getRepository().getBranch() == branch && source.isCanRetry();
        })) {
        return;
    }

    sourceRefreshFeedback_.clear();
    sourceRefreshPending_ = true;
    auto *api = sourceRefreshRequest_.begin(*session);
    const auto finish = [this, scopeId = repositoryId_,
                         scopeBranch = branch_](const QString &message) {
        sourceRefreshRequest_.cancel();
        sourceRefreshPending_ = false;
        if (scopeId == repositoryId_ && scopeBranch == branch_)
            sourceRefreshFeedback_ = message;
        readinessRequest_.cancel();
        readinessLoading_ = false;
        emit changed();
        refreshReadiness();
    };
    connect(api, &Api::refreshGitHubCurrentCodeSignalFull, this,
            [finish](const Worker *worker, const openapi::RefreshGitHubCurrentCode_200_response &) {
                finish(worker->getHttpResponseCode() == 202
                           ? QString{}
                           : tr("Invalid response from the backend"));
            });
    connect(api, &Api::refreshGitHubCurrentCodeSignalErrorFull, this,
            [finish](const Worker *worker) {
                finish(LocalApiRequest::rejection(*worker, tr("Backend request failed")));
            });
    api->refreshGitHubCurrentCode(repository, true);
    emit changed();
}

void Answers::applyReadiness(const openapi::AnswerReadiness &readiness,
                             bool includeSearchableRepositories) {
    readinessLoading_ = false;
    readinessUnavailable_ = false;
    readiness_ = readiness;
    if (!includeSearchableRepositories && readiness.getAction().isEmpty() &&
        models_.getProfiles().isEmpty()) {
        refreshModels();
    }
    emit changed();
}

void Answers::loadReadiness(bool includeSearchableRepositories) {
    const auto session = backend_.session();
    if (!session || readinessLoading_) {
        return;
    }
    readinessLoading_ = true;
    auto *api = readinessRequest_.begin(*session);
    const auto failed = [this, includeSearchableRepositories] {
        readinessLoading_ = false;
        if (includeSearchableRepositories) {
            readinessUnavailable_ = true;
            readiness_ = {};
            emit changed();
        }
    };
    connect(api, &Api::readAnswerReadinessSignalFull, this,
            [this, failed, includeSearchableRepositories](
                const Worker *worker, const openapi::AnswerReadiness &readiness) {
                if (worker->getHttpResponseCode() != 200 || !readiness.isValid()) {
                    failed();
                    return;
                }
                applyReadiness(readiness, includeSearchableRepositories);
            });
    connect(api, &Api::readAnswerReadinessSignalErrorFull, this, failed);
    const openapi::OptionalParam<bool> enabled{true};
    const openapi::OptionalParam<bool> omitted{};
    const auto &include = includeSearchableRepositories ? enabled : omitted;
    const auto &freshness = includeSearchableRepositories ? omitted : enabled;
    if (repositoryId_ > 0) {
        api->readAnswerReadiness({repositoryId_}, {branch_}, include, freshness);
    } else {
        api->readAnswerReadiness({}, {}, include, freshness);
    }
}

void Answers::selectModel(int index) {
    const auto profiles = models_.getProfiles();
    if (!busy() && !modelsBusy_ && index >= 0 && index < profiles.size() &&
        index != activeModelIndex()) {
        loadModels(profiles.at(index).getId());
    }
}

void Answers::loadModels(const QString &profile) {
    const auto session = backend_.session();
    if (!session) {
        return;
    }
    const auto timeout =
        profile.isEmpty() ? std::nullopt : std::optional{InferenceRequestTimeoutMs};
    auto *api = modelsRequest_.begin(*session, timeout);
    const auto received = [this, selecting = !profile.isEmpty()](
                              const Worker *worker, const openapi::GenerationModels &models) {
        if (worker->getHttpResponseCode() != 200 || !models.isValid()) {
            finishModels(tr("Invalid response from the backend"));
            return;
        }
        models_ = models;
        finishModels({});
        if (selecting) {
            refreshReadiness();
        }
    };
    const auto failed = [this](const Worker *worker) {
        finishModels(LocalApiRequest::rejection(*worker, tr("Backend request failed")));
    };
    modelsBusy_ = true;
    requestedModel_ = profile;
    modelFeedback_.clear();
    if (profile.isEmpty()) {
        connect(api, &Api::readGenerationModelsSignalFull, this, received);
        connect(api, &Api::readGenerationModelsSignalErrorFull, this, failed);
        api->readGenerationModels();
    } else {
        connect(api, &Api::selectGenerationModelSignalFull, this, received);
        connect(api, &Api::selectGenerationModelSignalErrorFull, this, failed);
        openapi::GenerationSelection selection;
        selection.setProfile(profile);
        api->selectGenerationModel(selection);
    }
    emit changed();
}

void Answers::finishModels(const QString &message) {
    modelsRequest_.cancel();
    modelFeedback_ = message;
    modelsBusy_ = false;
    emit changed();
}

void Answers::ask() {
    const auto session = backend_.session();
    if (!session || !canAsk()) {
        return;
    }
    submittedQuestion_ = question_.trimmed();
    requestId_ = QUuid::createUuid().toString(QUuid::WithoutBraces);
    rememberRequest_ = true;
    result_ = {};
    traceId_.clear();
    feedback_.clear();
    openapi::Question question;
    question.setQuery(submittedQuestion_);
    question.setRequestId(requestId_);
    question.setIncludeModelContext(true);
    if (repositoryId_ > 0) {
        question.setRepositoryId(repositoryId_);
        question.setBranch(branch_);
    }
    if (!historyCommit_.isEmpty())
        question.setHistoryCommit(historyCommit_);
    if (actionsRunId_ > 0) {
        question.setActionsRunId(actionsRunId_);
        question.setActionsRunAttempt(actionsRunAttempt_);
    }

    auto *api = answerRequest_.begin(*session);
    connect(api, &Api::askQuestionSignalFull, this,
            [this](const Worker *worker, const openapi::LocalAnswer &answer) {
                acceptAnswer(*worker, answer);
            });
    connect(api, &Api::askQuestionSignalErrorFull, this,
            [this](const Worker *worker) { rejectAnswer(*worker); });
    api->askQuestion(question);
    progressPoll_.start();
    emit changed();
}

QString Answers::progressMessage() const {
    if (cancelling_)
        return tr("Cancelling the answer…");
    if (phase_ == "searching")
        return tr("Searching local sources…");
    if (phase_ == "generating")
        return tr("Generating a local answer…");
    if (phase_ == "verifying")
        return tr("Verifying citations…");
    return tr("Preparing the answer…");
}

void Answers::refreshProgress() {
    const auto session = backend_.session();
    if (!session || !busy() || progressRequest_.active())
        return;
    auto *api = progressRequest_.begin(*session);
    connect(api, &Api::readAnswerProgressSignalFull, this,
            [this](const Worker *worker, const openapi::AnswerProgress &progress) {
                if (worker->getHttpResponseCode() == 200 && progress.getPhase() != phase_) {
                    phase_ = progress.getPhase();
                    emit changed();
                }
                progressRequest_.cancel();
            });
    connect(api, &Api::readAnswerProgressSignalErrorFull, this,
            [this](const Worker *) { progressRequest_.cancel(); });
    api->readAnswerProgress(requestId_);
}

void Answers::stopProgress() {
    progressPoll_.stop();
    progressRequest_.cancel();
    phase_.clear();
}

void Answers::acceptAnswer(const Worker &worker, const openapi::LocalAnswer &answer) {
    traceId_ = answerTraceId(worker);
    if (worker.getHttpResponseCode() != 200 || !delivered(answer)) {
        finishAnswer(tr("Invalid response from the backend"));
        return;
    }
    const AnswerResult result(answer);
    if (result.affectedBy(purgedRepositories_)) {
        traceId_.clear();
        finishAnswer(tr("Local repository data used by this answer was deleted."));
        return;
    }
    result_ = result;
    finishAnswer({});
}

void Answers::rejectAnswer(const Worker &worker) {
    traceId_ = answerTraceId(worker);
    const openapi::Problem problem(QString::fromUtf8(worker.response));
    const bool cancelled =
        worker.getHttpResponseCode() == 409 && problem.getCode() == "answer_cancelled";
    finishAnswer(cancelled ? tr("Answer request cancelled.")
                           : LocalApiRequest::rejection(worker, tr("Backend request failed")));
}

void Answers::finishAnswer(const QString &message) {
    stopProgress();
    answerRequest_.cancel();
    cancellationRequest_.cancel();
    purgedRepositories_.clear();
    cancelling_ = false;
    feedback_ = message;
    rememberQuestion();
    requestId_.clear();
    emit changed();
    emit requestFinished();
}

void Answers::rememberQuestion() {
    if (!rememberRequest_ || (traceId_.isEmpty() && !result_.present())) {
        return;
    }
    using Outcome = SessionQuestion::Outcome;
    auto outcome = Outcome::Ended;
    if (result_.present()) {
        outcome = result_.abstained() ? Outcome::Abstained : Outcome::Answered;
    }
    const SavedAnswer detail(submittedQuestion_, traceId_, currentScope(), repositoryName_, result_,
                             feedback_);
    sessionQuestions_.prepend(
        SessionQuestion(traceId_.isEmpty() ? requestId_ : traceId_, detail, outcome));
    if (sessionQuestions_.size() > SessionQuestionLimit) {
        sessionQuestions_.removeLast();
    }
    rememberRequest_ = false;
    emit sessionQuestionsChanged();
}

void Answers::cancelAnswer() {
    const auto session = backend_.session();
    if (!session || !busy() || cancelling_) {
        return;
    }
    auto *api = cancellationRequest_.begin(*session);
    connect(api, &Api::cancelAnswerSignalFull, this,
            [this](const Worker *worker, const openapi::AnswerCancellation &response) {
                cancellationRequest_.cancel();
                if (worker->getHttpResponseCode() != 200 || !response.isValid() ||
                    response.getRequestId() != requestId_ || response.getStatus() != "cancelled") {
                    cancelFailed(tr("Invalid response from the backend"));
                }
            });
    connect(api, &Api::cancelAnswerSignalErrorFull, this, [this](const Worker *worker) {
        cancelFailed(LocalApiRequest::rejection(*worker, tr("Backend request failed")));
    });
    cancelling_ = true;
    feedback_.clear();
    api->cancelAnswer(requestId_);
    emit changed();
}

void Answers::cancelFailed(const QString &message) {
    cancellationRequest_.cancel();
    cancelling_ = false;
    feedback_ = message;
    emit changed();
}

void Answers::repositoryPurged(qint64 repository) {
    submittedQuestion_.clear();
    if (busy()) {
        purgedRepositories_.insert(repository);
    }
    if (result_.affectedBy({repository})) {
        result_ = {};
        traceId_.clear();
        feedback_ = tr("Local repository data used by this answer was deleted.");
    }
    discardSessionQuestions();
}

void Answers::discardSessionQuestions() {
    rememberRequest_ = false;
    cancelResume();
    if (!sessionQuestions_.isEmpty()) {
        sessionQuestions_.clear();
        emit sessionQuestionsChanged();
    }
    emit changed();
}

} // namespace ctxfab
