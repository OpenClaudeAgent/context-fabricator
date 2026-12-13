#pragma once

#include "AnswerSourceStatus.h"

#include <QtQmlIntegration/qqmlintegration.h>

namespace ctxfab {

class AnswerSourceEntry {
    Q_GADGET
    QML_VALUE_TYPE(answerSourceEntry)

    Q_PROPERTY(QString identifier READ identifier CONSTANT FINAL)
    Q_PROPERTY(QString name READ name CONSTANT FINAL)
    Q_PROPERTY(QString branch READ branch CONSTANT FINAL)
    Q_PROPERTY(QString state READ state CONSTANT FINAL)
    Q_PROPERTY(QString commit READ commit CONSTANT FINAL)
    Q_PROPERTY(qint64 publishedAt READ publishedAt CONSTANT FINAL)
    Q_PROPERTY(int stagedFiles READ stagedFiles CONSTANT FINAL)
    Q_PROPERTY(bool canRetry READ canRetry CONSTANT FINAL)

  public:
    AnswerSourceEntry() = default;
    explicit AnswerSourceEntry(const openapi::AnswerSourceStatus &source) : source_(source) {}

    QString identifier() const { return QString::number(source_.getRepository().getId()); }
    QString name() const { return source_.getRepository().getName(); }
    QString branch() const { return source_.getRepository().getBranch(); }
    QString state() const { return source_.getState(); }
    QString commit() const { return source_.getCommit(); }
    qint64 publishedAt() const {
        return source_.is_published_at_ms_Set() ? source_.getPublishedAtMs() : -1;
    }
    int stagedFiles() const {
        return source_.is_staged_files_Set() ? source_.getStagedFiles() : -1;
    }
    bool canRetry() const { return source_.isCanRetry(); }

  private:
    openapi::AnswerSourceStatus source_;
};

} // namespace ctxfab
