#include "BenchmarkImport.h"

#include <QFile>
#include <QFileInfo>
#include <QJsonArray>
#include <QJsonDocument>
#include <QRegularExpression>
#include <QSet>
#include <QStringDecoder>

namespace ctxfab::benchmark_import {
namespace {

constexpr qsizetype MaxFileBytes = 256 * 1024;
constexpr qsizetype MaxCorpusBytes = 512 * 1024;
constexpr qsizetype MaxSuiteBytes = 3 * 1024 * 1024;

std::optional<QByteArray> read(const QUrl &url, qsizetype limit) {
    const auto path = url.toLocalFile();
    QFile file(path);
    if (!QFileInfo(path).isFile() || !file.open(QIODevice::ReadOnly) || file.size() > limit) {
        return {};
    }
    const auto data = file.read(limit + 1);
    return data.size() <= limit ? std::optional{data} : std::nullopt;
}

bool validRelativePath(const QString &path) {
    static const QRegularExpression invalidPath(
        QStringLiteral("(^|/)(\\.{1,2}|)(/|$)|[\\x00-\\x1f\\x7f]"));
    return !path.isEmpty() && path.toUtf8().size() <= 1024 && !invalidPath.match(path).hasMatch();
}

bool validDocuments(const QList<openapi::BenchmarkDocument> &documents) {
    if (documents.isEmpty() || documents.size() > 64) {
        return false;
    }
    QSet<QString> seen;
    qsizetype total = 0;
    for (const auto &document : documents) {
        const auto path = document.getPath();
        const auto text = document.getText();
        const auto bytes = text.toUtf8().size();
        if (!validRelativePath(path) || seen.contains(path) || text.trimmed().isEmpty() ||
            text.contains(QChar::Null) || bytes > MaxFileBytes) {
            return false;
        }
        seen.insert(path);
        total += bytes;
    }
    return total <= MaxCorpusBytes;
}

QList<BenchmarkCase> readQuestions(const QJsonArray &items) {
    if (items.isEmpty() || items.size() > 128) {
        return {};
    }
    QList<BenchmarkCase> questions;
    for (const auto &item : items) {
        const auto entry = item.toObject();
        const auto title = entry.value("title").toString().trimmed();
        const auto query = entry.value("query").toString().trimmed();
        if (title.isEmpty() || title.size() > 160 || query.isEmpty() ||
            query.toUcs4().size() > 512) {
            return {};
        }
        questions.append({query,
                          entry.value("expected").toString(),
                          entry.value("source").toString(),
                          {},
                          title});
    }
    return questions;
}

bool validReference(const openapi::BenchmarkReference &reference) {
    static const QRegularExpression name(QStringLiteral("\\A[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+\\z"));
    static const QRegularExpression commit(QStringLiteral("\\A[0-9a-f]{40}\\z"));
    return name.match(reference.getRepository()).hasMatch() &&
           commit.match(reference.getRevision()).hasMatch();
}

} // namespace

std::variant<QList<openapi::BenchmarkDocument>, FileError>
readFiles(const QList<QUrl> &urls, QList<openapi::BenchmarkDocument> documents) {
    for (const auto &url : urls) {
        const auto data = read(url, MaxFileBytes);
        QStringDecoder decoder(QStringDecoder::Utf8);
        const QString text = data ? decoder(*data) : QString{};
        if (!data || decoder.hasError()) {
            return FileError::UnreadableText;
        }
        openapi::BenchmarkDocument item;
        item.setPath(QFileInfo(url.toLocalFile()).fileName());
        item.setText(text);
        documents.append(item);
    }
    if (!validDocuments(documents)) {
        return FileError::InvalidCorpus;
    }
    return documents;
}

std::variant<Suite, SuiteError> readSuite(const QUrl &url) {
    const auto data = read(url, MaxSuiteBytes);
    const auto object = data ? QJsonDocument::fromJson(*data).object() : QJsonObject{};
    auto questions = readQuestions(object.value("questions").toArray());
    if (questions.isEmpty()) {
        return SuiteError::InvalidQuestions;
    }
    if (object.contains("reference")) {
        openapi::BenchmarkReference reference;
        reference.fromJsonObject(object.value("reference").toObject());
        if (object.contains("documents") || !validReference(reference)) {
            return SuiteError::InvalidSource;
        }
        return Suite{std::move(reference), std::move(questions), {}};
    }
    QList<openapi::BenchmarkDocument> documents;
    for (const auto &item : object.value("documents").toArray()) {
        openapi::BenchmarkDocument document;
        document.fromJsonObject(item.toObject());
        documents.append(std::move(document));
    }
    if (!validDocuments(documents)) {
        return SuiteError::InvalidSource;
    }
    return Suite{std::nullopt, std::move(questions), std::move(documents)};
}

} // namespace ctxfab::benchmark_import
