#include "PipelineInspector.h"

#include "BackendSupervisor.h"

#include <QClipboard>
#include <QGuiApplication>
#include <QJsonArray>
#include <QJsonDocument>
#include <algorithm>

namespace ctxfab {
namespace {

QUrl sourceReference(const QString &source) {
    const QUrl url(source, QUrl::StrictMode);
    return url.scheme() == QStringLiteral("https") && url.host() == QStringLiteral("github.com") &&
                   url.userInfo().isEmpty() && url.port() == -1
               ? url
               : QUrl{};
}

QString sourceLabel(const QUrl &url, const QString &fallback) {
    const auto parts = url.path().split(QLatin1Char('/'), Qt::SkipEmptyParts);
    if (parts.size() > 4 && parts.at(2) == QStringLiteral("blob")) {
        return parts.sliced(4).join(QLatin1Char('/'));
    }
    return url.isEmpty() ? fallback : url.path().mid(1);
}

QString pretty(const QJsonValue &value) {
    if (value.isArray()) {
        return QString::fromUtf8(QJsonDocument(value.toArray()).toJson());
    }
    if (value.isObject()) {
        return QString::fromUtf8(QJsonDocument(value.toObject()).toJson());
    }
    return value.toString();
}

QJsonValue inspectionValue(const QJsonObject &pipeline, const QString &key,
                           const QJsonValue &fallback) {
    const auto value = pipeline.value(key);
    return value.isUndefined() ? fallback : value;
}

bool validQuery(const QString &query) { return !query.isEmpty() && query.toUcs4().size() <= 512; }

int failureStageIndex(const AnswerResult &result) {
    const auto stage = result.payload().getInspectionFailure().getStage();
    if (stage == QStringLiteral("retrieval")) {
        return 2;
    }
    if (stage == QStringLiteral("context")) {
        return 5;
    }
    if (stage == QStringLiteral("generation")) {
        return 6;
    }
    return stage == QStringLiteral("verification") ? 7 : -1;
}

QString attemptKey(const BenchmarkCase &question) {
    return question.action ? BenchmarkCatalog::key(*question.action) : QString{};
}

bool sameQuestion(const BenchmarkCase &left, const BenchmarkCase &right) {
    return left.query == right.query && left.expected == right.expected &&
           left.source == right.source && attemptKey(left) == attemptKey(right);
}

} // namespace

PipelineInspector::PipelineInspector(BackendSupervisor &backend, QSettings &settings)
    : backend_(backend), sources_(backend, settings) {
    connect(&sources_, &BenchmarkSources::suitesChanged, this, &PipelineInspector::rebuildSuites);
    connect(&sources_, &BenchmarkSources::changed, this, &PipelineInspector::changed);
    connect(&backend_, &BackendSupervisor::changed, this, [this] {
        if (busy()) {
            finish(tr("Request interrupted"));
        }
        emit changed();
    });
    rebuildSuites();
}

void PipelineInspector::open() {
    selectSuite(selectedSearchScope() < 0 ? -1 : selectedSuite_);
    sources_.open();
}

void PipelineInspector::rebuildSuites() {
    if (busy()) {
        refreshSuitesAfterRun_ = true;
        return;
    }
    const auto *previous = selected();
    const auto id =
        questionSelection_ ? questionSelection_->suite : (previous ? previous->id : QString{});
    auto updated = sources_.suites();
    if (imported_) {
        updated.append(*imported_);
    }
    const auto match = std::ranges::find(updated, id, &BenchmarkSuite::id);
    const bool matchingQuestions =
        previous && match != updated.end() &&
        std::ranges::equal(previous->questions, match->questions, sameQuestion);
    selectedSuite_ = match == updated.end() ? -1 : static_cast<int>(match - updated.begin());
    suites_ = std::move(updated);
    if (!matchingQuestions) {
        results_.clear();
        benchmarkRun_ = false;
        finished_ = total_ = 0;
    }
    emit changed();
}

const BenchmarkSuite *PipelineInspector::selected() const {
    return selectedSuite_ >= 0 && selectedSuite_ < suites_.size() ? &suites_.at(selectedSuite_)
                                                                  : nullptr;
}

QStringList PipelineInspector::suites() const {
    QStringList labels;
    labels.reserve(suites_.size());
    for (const auto &suite : suites_) {
        labels.append(suite.title);
    }
    return labels;
}

QList<int> PipelineInspector::searchScopeIndices() const {
    QList<int> indices{-1};
    for (int index = 0; index < suites_.size(); ++index) {
        const auto &suite = suites_.at(index);
        if (suite.reference || suite.localScope || !suite.documents.isEmpty()) {
            indices.append(index);
        }
    }
    return indices;
}

QStringList PipelineInspector::searchScopes() const {
    QStringList labels;
    for (const auto index : searchScopeIndices()) {
        labels.append(index == -1 ? tr("All Connected Sources") : suites_.at(index).title);
    }
    return labels;
}

int PipelineInspector::selectedSearchScope() const {
    return static_cast<int>(searchScopeIndices().indexOf(selectedSuite_));
}

void PipelineInspector::selectSearchScope(int index) {
    const auto indices = searchScopeIndices();
    if (index >= 0 && index < indices.size()) {
        selectSuite(indices.at(index));
    }
}

QString PipelineInspector::rowActivity(int index) const {
    if (!benchmarkRun_ || !busy()) {
        return {};
    }
    if (current_ && current_->row == index) {
        return stopping() ? tr("Stopping…") : tr("Running");
    }
    if (std::ranges::any_of(queue_,
                            [index](const auto &pending) { return pending.row == index; })) {
        return tr("Queued");
    }
    return {};
}

QList<BenchmarkResultRow> PipelineInspector::rows() const {
    QList<BenchmarkResultRow> rows;
    const auto *suite = selected();
    if (!suite) {
        return rows;
    }
    int index = 0;
    for (const auto &item : suite->questions) {
        const auto result = results_.value(index);
        const auto activity = rowActivity(index);
        const auto reference = sourceReference(item.source);
        const auto source = sourceLabel(reference, item.source);
        rows.append({item.query, source.isEmpty() ? suite->title : source, reference, item.expected,
                     result.result.payload().getOutcome(), result.error, result.result.text(),
                     result.result.present() || !result.error.isEmpty(), activity, index++,
                     failureStageIndex(result.result), result.result});
    }
    return rows;
}

QList<PipelineQuestionRow> PipelineInspector::questions() const {
    QList<PipelineQuestionRow> rows;
    for (int suiteIndex = 0; suiteIndex < suites_.size(); ++suiteIndex) {
        const auto &suite = suites_.at(suiteIndex);
        const auto source = suite.reference ? suite.reference->getRepository() : suite.title;
        int caseIndex = 0;
        for (const auto &item : suite.questions) {
            rows.append({suiteIndex, caseIndex++, item.title.isEmpty() ? item.query : item.title,
                         item.query, item.action ? item.action->getRepository() : source});
        }
    }
    return rows;
}

QString PipelineInspector::selectedCorpus() const {
    return selected() && selected()->reference ? selected()->id : QString{};
}

QString PipelineInspector::completionInput() const {
    return result_.payload().getEvidenceReview().getPipeline().getCompletionInput();
}

void PipelineInspector::copyCompletionInput() {
    if (auto *clipboard = QGuiApplication::clipboard()) {
        clipboard->setText(completionInput());
    }
}

bool PipelineInspector::sourceReady() const {
    return selected() && selected()->ready && backend_.session() && !sources_.busy();
}

const BenchmarkCase *PipelineInspector::selectedCase() const {
    const auto *suite = selected();
    if (!questionSelection_ || !suite || suite->id != questionSelection_->suite) {
        return nullptr;
    }
    const auto match = std::ranges::find_if(suite->questions, [this](const auto &question) {
        return question.query == questionSelection_->query &&
               attemptKey(question) == questionSelection_->attempt;
    });
    return match == suite->questions.end() ? nullptr : &*match;
}

void PipelineInspector::rememberQuestion(const BenchmarkSuite &suite,
                                         const BenchmarkCase &question) {
    questionSelection_ = QuestionSelection{suite.id, question.query, attemptKey(question)};
}

bool PipelineInspector::selectedQuestionUnavailable() const {
    return questionSelection_ && !selectedCase();
}

bool PipelineInspector::canAsk() const {
    if (busy() || sources_.busy() || !backend_.session() || selectedQuestionUnavailable()) {
        return false;
    }
    const auto *suite = selected();
    return !suite || (suite->ready && (suite->reference || suite->localScope ||
                                       !suite->documents.isEmpty() || questionSelection_));
}

bool PipelineInspector::hybridAvailable() const {
    return selected() && selected()->reference.has_value();
}

void PipelineInspector::selectSuite(int index) {
    if (busy() || index < -1 || index >= suites_.size()) {
        return;
    }
    const bool hadSelection = questionSelection_.has_value();
    questionSelection_.reset();
    if (index == selectedSuite_) {
        if (hadSelection) {
            emit changed();
        }
        return;
    }
    selectedSuite_ = index;
    results_.clear();
    feedback_.clear();
    hybridProblem_ = false;
    finished_ = 0;
    total_ = 0;
    benchmarkRun_ = false;
    emit changed();
}

void PipelineInspector::selectQuestion(int suiteIndex, int caseIndex) {
    if (busy() || sources_.busy() || suiteIndex < 0 || suiteIndex >= suites_.size()) {
        return;
    }
    const auto &suite = suites_.at(suiteIndex);
    if (caseIndex < 0 || caseIndex >= suite.questions.size()) {
        return;
    }
    selectSuite(suiteIndex);
    rememberQuestion(suite, suite.questions.at(caseIndex));
    result_ = {};
    traceId_.clear();
    inspectedQuestion_.clear();
    inspectedSource_.clear();
    feedback_.clear();
    emit changed();
}

void PipelineInspector::selectDefaultBenchmark() {
    if (selected() && !selected()->questions.isEmpty()) {
        return;
    }
    const auto ready = std::ranges::find_if(
        suites_, [](const auto &suite) { return suite.ready && !suite.questions.isEmpty(); });
    if (ready != suites_.end()) {
        selectSuite(static_cast<int>(ready - suites_.begin()));
    } else if (!suites_.isEmpty()) {
        selectSuite(0);
    }
}

void PipelineInspector::setHybrid(bool enabled) {
    if (busy() || hybrid_ == enabled) {
        return;
    }
    hybrid_ = enabled;
    emit changed();
}

void PipelineInspector::runQuestion(int index) {
    if (sourceReady() && !busy() && index >= 0 && index < selected()->questions.size()) {
        begin(*selected(), {{index, selected()->questions.at(index)}});
    }
}

void PipelineInspector::runAll() {
    if (!sourceReady() || busy()) {
        return;
    }
    QList<Pending> cases;
    int index = 0;
    for (const auto &item : selected()->questions) {
        cases.append({index++, item});
    }
    begin(*selected(), std::move(cases));
}

void PipelineInspector::ask(const QString &question) {
    const auto query = question.trimmed();
    if (!validQuery(query) || !canAsk()) {
        return;
    }
    const auto *suite = selected();
    if (!suite) {
        begin({}, {{-1, {query, {}, {}}}});
        return;
    }
    const auto *picked = selectedCase();
    auto item = picked ? *picked : BenchmarkCase{query, {}, {}};
    if (item.query != query) {
        item.expected.clear();
    }
    item.query = query;
    begin(*suite, {{-1, std::move(item)}});
}

void PipelineInspector::inspectResult(int index) {
    if (!selected() || !results_.contains(index) || index < 0 ||
        index >= selected()->questions.size()) {
        return;
    }
    inspectedSource_ = selected()->title;
    const auto &question = selected()->questions.at(index);
    rememberQuestion(*selected(), question);
    inspect({index, question}, results_.value(index));
    emit changed();
}

void PipelineInspector::inspect(const Pending &question, const Result &result) {
    inspectedQuestion_ = question.question.query;
    if (question.row < 0) {
        inspectedSource_ = scope_.title.isEmpty() ? tr("All sources") : scope_.title;
    }
    result_ = result.result;
    traceId_ = result.trace;
}

int PipelineInspector::diagnosticStage() const { return failureStageIndex(result_); }

QString PipelineInspector::stageText(int stage) const {
    const auto answer = result_.payload().asJsonObject();
    const auto review = answer.value("evidenceReview").toObject();
    const auto pipeline = review.value("pipeline").toObject();
    switch (stage) {
    case 0:
        return inspectedSource_;
    case 1:
        return pretty(review.value("searches"));
    case 2:
        return pretty(review.value("candidates"));
    case 3:
        return pretty(inspectionValue(pipeline, "embedding", pipeline.value("fallback")));
    case 4:
        return pretty(inspectionValue(pipeline, "fusion", review.value("candidates")));
    case 5:
        return pretty(inspectionValue(pipeline, "completionInput", answer.value("modelContext")));
    case 6:
        return pretty(pipeline.value("draft"));
    case 7:
        return pretty(QJsonObject{{"outcome", answer.value("outcome")},
                                  {"reason", review.value("reason")},
                                  {"citations", answer.value("citations")}});
    default:
        return {};
    }
}

} // namespace ctxfab
