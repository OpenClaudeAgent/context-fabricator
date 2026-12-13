#pragma once

#include "BenchmarkCatalog.h"

#include <QUrl>

#include <variant>

namespace ctxfab::benchmark_import {

enum class FileError { UnreadableText, InvalidCorpus };
enum class SuiteError { InvalidQuestions, InvalidSource };

struct Suite {
    std::optional<openapi::BenchmarkReference> reference;
    QList<BenchmarkCase> questions;
    QList<openapi::BenchmarkDocument> documents;
};

std::variant<QList<openapi::BenchmarkDocument>, FileError>
readFiles(const QList<QUrl> &urls, QList<openapi::BenchmarkDocument> documents);
std::variant<Suite, SuiteError> readSuite(const QUrl &url);

} // namespace ctxfab::benchmark_import
