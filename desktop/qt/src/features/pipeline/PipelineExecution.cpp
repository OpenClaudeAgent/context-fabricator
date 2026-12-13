#include "PipelineInspector.h"

#include "BackendSupervisor.h"
#include "DefaultApi.h"

#include <QTimer>
#include <QUuid>

namespace ctxfab {
namespace {

using Api = openapi::DefaultApi;
using Worker = openapi::HttpRequestWorker;

QString traceId(const Worker &worker) {
    const auto headers = worker.getResponseHeaders();
    for (auto it = headers.cbegin(); it != headers.cend(); ++it) {
        if (it.key().compare(QLatin1StringView("X-Context-Trace-Id"), Qt::CaseInsensitive) == 0) {
            return it.value();
        }
    }
    return {};
}

} // namespace

void PipelineInspector::begin(BenchmarkSuite scope, QList<Pending> cases) {
    if (cases.isEmpty()) {
        return;
    }
    for (const auto &pending : cases) {
        results_.remove(pending.row);
    }
    scope_ = std::move(scope);
    queue_ = std::move(cases);
    total_ = static_cast<int>(queue_.size());
    finished_ = 0;
    indexed_ = 0;
    indexTotal_ = 0;
    benchmarkRun_ = queue_.first().row >= 0;
    phase_ = hybrid_ && scope_.reference ? Phase::Preparing : Phase::Answering;
    cancellationError_.clear();
    ++runEpoch_;
    feedback_.clear();
    hybridProblem_ = false;
    emit changed();
    if (preparing()) {
        startPreparation();
    } else {
        sendNext();
    }
}

void PipelineInspector::startPreparation() {
    const auto session = backend_.session();
    if (!session) {
        finish(tr("Backend request failed"));
        return;
    }
    auto *api = request_.begin(*session);
    connect(api, &Api::startBenchmarkPreparationSignalFull, this,
            [this](const Worker *, const openapi::BenchmarkPreparation &status) {
                acceptPreparation(status);
            });
    connect(api, &Api::startBenchmarkPreparationSignalErrorFull, this,
            &PipelineInspector::rejectPreparation);
    api->startBenchmarkPreparation(*scope_.reference);
}

void PipelineInspector::readPreparation() {
    const auto session = backend_.session();
    if (!session) {
        finish(tr("Backend request failed"));
        return;
    }
    auto *api = request_.begin(*session);
    connect(api, &Api::readBenchmarkPreparationSignalFull, this,
            [this](const Worker *, const openapi::BenchmarkPreparation &status) {
                acceptPreparation(status);
            });
    connect(api, &Api::readBenchmarkPreparationSignalErrorFull, this,
            &PipelineInspector::rejectPreparation);
    api->readBenchmarkPreparation(preparationId_);
}

void PipelineInspector::cancelPreparation() {
    const auto session = backend_.session();
    if (!session) {
        finish(tr("Backend request failed"));
        return;
    }
    auto *api = request_.begin(*session);
    connect(api, &Api::cancelBenchmarkPreparationSignalFull, this,
            [this](const Worker *, const openapi::BenchmarkPreparation &status) {
                acceptPreparation(status);
            });
    connect(api, &Api::cancelBenchmarkPreparationSignalErrorFull, this,
            [this](const Worker *worker) {
                cancellationError_ =
                    tr("Could not stop the run: %1")
                        .arg(LocalApiRequest::rejection(*worker, tr("Backend request failed")));
                phase_ = Phase::Preparing;
                emit changed();
                pollPreparation();
            });
    api->cancelBenchmarkPreparation(preparationId_);
}

void PipelineInspector::acceptPreparation(const openapi::BenchmarkPreparation &status) {
    if (!preparing() || !status.isValid() || status.getId().isEmpty() ||
        (!preparationId_.isEmpty() && preparationId_ != status.getId())) {
        finish(tr("Invalid response from the backend"));
        return;
    }
    updatePreparationProgress(status);
    advancePreparation(status);
}

void PipelineInspector::updatePreparationProgress(const openapi::BenchmarkPreparation &status) {
    preparationId_ = status.getId();
    if (status.is_progress_Set()) {
        const auto progress = status.getProgress();
        indexed_ = progress.getIndexed();
        indexTotal_ = progress.getTotal();
    }
}

void PipelineInspector::advancePreparation(const openapi::BenchmarkPreparation &status) {
    const auto phase = status.getState();
    if (phase == QStringLiteral("ready")) {
        if (stopping()) {
            finish(stoppedMessage());
            return;
        }
        indexTotal_ = 0;
        phase_ = Phase::Answering;
        sendNext();
    } else if (phase == QStringLiteral("failed")) {
        hybridProblem_ = status.isCanUseBm25();
        finish(status.is_problem_Set() ? status.getProblem().getMessage()
                                       : tr("Invalid response from the backend"));
    } else if (phase == QStringLiteral("cancelled")) {
        finish(stoppedMessage());
    } else if (phase == QStringLiteral("preparing")) {
        if (phase_ == Phase::StoppingPreparation) {
            cancelPreparation();
        } else {
            emit changed();
            pollPreparation();
        }
    } else if (phase == QStringLiteral("cancelling")) {
        phase_ = Phase::WaitingForPreparationCancellation;
        emit changed();
        pollPreparation();
    } else {
        finish(tr("Invalid response from the backend"));
    }
}

void PipelineInspector::pollPreparation() {
    QTimer::singleShot(250, this, [this, epoch = runEpoch_] {
        if (epoch == runEpoch_ && preparing()) {
            readPreparation();
        }
    });
}

bool PipelineInspector::preparing() const {
    return phase_ == Phase::Preparing || phase_ == Phase::StoppingPreparation ||
           phase_ == Phase::WaitingForPreparationCancellation;
}

bool PipelineInspector::stopping() const {
    return phase_ == Phase::StoppingPreparation ||
           phase_ == Phase::WaitingForPreparationCancellation || phase_ == Phase::StoppingAnswer;
}

QString PipelineInspector::stoppedMessage() const {
    return benchmarkRun_ ? tr("Benchmark stopped.") : tr("Request stopped.");
}

QString PipelineInspector::runStatus() const {
    if (stopping()) {
        return tr("Stopping…");
    }
    if (preparing()) {
        return indexTotal_ > 0
                   ? tr("Indexing embeddings · %1 of %2 passages").arg(indexed_).arg(indexTotal_)
                   : tr("Preparing benchmark embeddings…");
    }
    if (busy() && !benchmarkRun_) {
        return tr("Running local Answers…");
    }
    if (benchmarkRun_ && total_ > 0 && (busy() || finished_ == total_)) {
        return tr("%1 of %2 questions completed").arg(finished_).arg(total_);
    }
    return {};
}

void PipelineInspector::rejectPreparation(const Worker *worker) {
    finish(LocalApiRequest::rejection(*worker, tr("Backend request failed")));
}

void PipelineInspector::sendNext() {
    const auto session = backend_.session();
    if (queue_.isEmpty() || !session) {
        finish(session ? QString{} : tr("Request interrupted"));
        return;
    }
    current_ = queue_.takeFirst();
    requestId_ = QUuid::createUuid().toString(QUuid::WithoutBraces);
    emit changed();
    auto *api = request_.begin(*session);
    const auto &question = current_->question;
    const bool benchmark = scope_.reference || question.action || !scope_.documents.isEmpty();
    setupAnswerSignals(api, benchmark);
    if (!benchmark) {
        auto input = scope_.localScope.value_or(openapi::Question{});
        input.setRequestId(requestId_);
        input.setQuery(question.query);
        input.setInspectPipeline(true);
        api->askQuestion(input);
        return;
    }
    sendBenchmark(*api, question);
}

void PipelineInspector::sendBenchmark(Api &api, const BenchmarkCase &question) {
    openapi::BenchmarkQuestion input;
    input.setRequestId(requestId_);
    input.setQuery(question.query);
    if (scope_.reference) {
        input.setReference(*scope_.reference);
        input.setRetrieval(hybrid_ ? QStringLiteral("hybrid") : QStringLiteral("bm25"));
    } else if (question.action) {
        input.setAction(*question.action);
    } else {
        input.setDocuments(scope_.documents);
    }
    api.askBenchmarkQuestion(input);
}

void PipelineInspector::setupAnswerSignals(Api *api, bool benchmark) {
    if (benchmark) {
        connect(api, &Api::askBenchmarkQuestionSignalFull, this, &PipelineInspector::accept);
        connect(api, &Api::askBenchmarkQuestionSignalErrorFull, this, &PipelineInspector::reject);
    } else {
        connect(api, &Api::askQuestionSignalFull, this, &PipelineInspector::accept);
        connect(api, &Api::askQuestionSignalErrorFull, this, &PipelineInspector::reject);
    }
}

void PipelineInspector::accept(const Worker *worker, const openapi::LocalAnswer &answer) {
    if (!answer.isValid()) {
        complete({{}, tr("Invalid response from the backend"), ctxfab::traceId(*worker)});
        return;
    }
    complete({AnswerResult(answer), {}, ctxfab::traceId(*worker)});
}

void PipelineInspector::reject(const Worker *worker) {
    complete({{},
              LocalApiRequest::rejection(*worker, tr("Backend request failed")),
              ctxfab::traceId(*worker)});
}

void PipelineInspector::complete(const Result &result) {
    if (!current_) {
        return;
    }
    const bool stopRequested = phase_ == Phase::StoppingAnswer;
    if (!stopRequested || result.result.present()) {
        if (current_->row < 0) {
            inspect(*current_, result);
            feedback_ = result.error;
        } else {
            results_.insert(current_->row, result);
        }
        ++finished_;
    }
    current_.reset();
    requestId_.clear();
    if (stopRequested) {
        finish(benchmarkRun_ || !result.result.present() ? stoppedMessage() : QString{});
        return;
    }
    sendNext();
}

void PipelineInspector::stop() {
    if (phase_ != Phase::Preparing && phase_ != Phase::Answering) {
        return;
    }
    cancellationError_.clear();
    if (phase_ == Phase::Preparing) {
        phase_ = Phase::StoppingPreparation;
        emit changed();
        return;
    }
    const auto session = backend_.session();
    if (!session || requestId_.isEmpty()) {
        finish(tr("Request interrupted"));
        return;
    }
    phase_ = Phase::StoppingAnswer;
    auto *api = cancel_.begin(*session);
    connect(api, &Api::cancelAnswerSignalFull, this,
            [this](const Worker *) { finish(stoppedMessage()); });
    connect(api, &Api::cancelAnswerSignalErrorFull, this, [this](const Worker *worker) {
        phase_ = Phase::Answering;
        cancellationError_ =
            tr("Could not stop the run: %1")
                .arg(LocalApiRequest::rejection(*worker, tr("Backend request failed")));
        emit changed();
    });
    api->cancelAnswer(requestId_);
    emit changed();
}

void PipelineInspector::finish(const QString &message) {
    request_.cancel();
    cancel_.cancel();
    queue_.clear();
    current_.reset();
    requestId_.clear();
    indexTotal_ = 0;
    preparationId_.clear();
    phase_ = Phase::Idle;
    cancellationError_.clear();
    if (!message.isEmpty()) {
        feedback_ = message;
    }
    if (refreshSuitesAfterRun_) {
        refreshSuitesAfterRun_ = false;
        rebuildSuites();
    } else {
        emit changed();
    }
}

} // namespace ctxfab
