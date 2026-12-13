#include "PipelineInspector.h"

#include "BenchmarkImport.h"

#include <algorithm>

namespace ctxfab {

void PipelineInspector::importFiles(const QList<QUrl> &urls) {
    if (busy() || urls.isEmpty()) {
        return;
    }
    auto result = benchmark_import::readFiles(
        urls, imported_ ? imported_->documents : QList<openapi::BenchmarkDocument>{});
    if (const auto *error = std::get_if<benchmark_import::FileError>(&result)) {
        feedback_ =
            *error == benchmark_import::FileError::UnreadableText
                ? tr("Select UTF-8 text files.")
                : tr("Use 1 to 64 text files with relative paths, up to 256 KiB per file and 512 "
                     "KiB total.");
        emit changed();
        return;
    }
    importTemporary(std::get<QList<openapi::BenchmarkDocument>>(std::move(result)),
                    imported_ ? imported_->questions : QList<BenchmarkCase>{});
}

void PipelineInspector::importSuite(const QUrl &url) {
    if (busy()) {
        return;
    }
    auto result = benchmark_import::readSuite(url);
    if (const auto *error = std::get_if<benchmark_import::SuiteError>(&result)) {
        feedback_ =
            *error == benchmark_import::SuiteError::InvalidQuestions
                ? tr("Use 1 to 128 questions with titles and queries of at most 512 characters.")
                : tr("Use a GitHub owner/repository and a full commit ID for a benchmark "
                     "reference.");
        emit changed();
        return;
    }
    auto suite = std::get<benchmark_import::Suite>(std::move(result));
    if (suite.reference) {
        auto &reference = *suite.reference;
        const auto id = BenchmarkCatalog::key(reference);
        const auto title =
            reference.getRepository() + QStringLiteral(" · ") + reference.getRevision().left(8);
        sources_.addCorpus({id, title, std::move(reference), std::move(suite.questions)});
        const auto match = std::ranges::find(suites_, id, &BenchmarkSuite::id);
        selectSuite(static_cast<int>(match - suites_.begin()));
        feedback_.clear();
        emit changed();
        return;
    }
    importTemporary(std::move(suite.documents), std::move(suite.questions));
}

void PipelineInspector::importTemporary(QList<openapi::BenchmarkDocument> documents,
                                        QList<BenchmarkCase> questions) {
    imported_ = BenchmarkSuite{QStringLiteral("temporary"), tr("Temporary files"), {},
                               std::move(questions),        std::move(documents),  true};
    rebuildSuites();
    selectSuite(static_cast<int>(suites_.size() - 1));
    feedback_.clear();
    emit changed();
}

} // namespace ctxfab
