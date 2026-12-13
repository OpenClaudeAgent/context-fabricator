#pragma once

#include "AnswerReadiness.h"
#include "AnswerResult.h"
#include "AnswerSourceEntry.h"
#include "GenerationModels.h"
#include "LocalApiRequest.h"
#include "SavedAnswer.h"

#include <QObject>
#include <QStringList>
#include <QTimer>
#include <QtQmlIntegration/qqmlintegration.h>

#include <optional>

namespace ctxfab {

class BackendSupervisor;

class SessionQuestion {
    Q_GADGET
    QML_VALUE_TYPE(sessionQuestion)
    Q_DECLARE_TR_FUNCTIONS(SessionQuestion)

    Q_PROPERTY(QString traceId READ traceId CONSTANT FINAL)
    Q_PROPERTY(QString text READ text CONSTANT FINAL)
    Q_PROPERTY(QString outcome READ outcome CONSTANT FINAL)
    Q_PROPERTY(QString key READ key CONSTANT FINAL)
    Q_PROPERTY(ctxfab::SavedAnswer detail READ detail CONSTANT FINAL)

  public:
    enum class Outcome { Answered, Abstained, Ended };

    SessionQuestion() = default;
    SessionQuestion(const QString &key, const SavedAnswer &detail, Outcome outcome)
        : key_(key), detail_(detail), outcome_(outcome) {}

    [[nodiscard]] QString key() const { return key_; }
    [[nodiscard]] QString traceId() const { return detail_.traceId(); }
    [[nodiscard]] QString text() const { return detail_.question(); }
    [[nodiscard]] SavedAnswer detail() const { return detail_; }
    [[nodiscard]] QString outcome() const;

  private:
    QString key_;
    SavedAnswer detail_;
    Outcome outcome_ = Outcome::Ended;
};

class Answers final : public QObject {
    Q_OBJECT
    QML_ELEMENT
    QML_UNCREATABLE("Created by the application")

    Q_PROPERTY(bool readinessKnown READ readinessKnown NOTIFY changed FINAL)
    Q_PROPERTY(bool readinessUnavailable READ readinessUnavailable NOTIFY changed FINAL)
    Q_PROPERTY(bool readyToAnswer READ readyToAnswer NOTIFY changed FINAL)
    Q_PROPERTY(QStringList searchableBranches READ searchableBranches NOTIFY changed FINAL)
    Q_PROPERTY(QString readinessAction READ readinessAction NOTIFY changed FINAL)
    Q_PROPERTY(QString readinessMessage READ readinessMessage NOTIFY changed FINAL)
    Q_PROPERTY(QString readinessDetail READ readinessDetail NOTIFY changed FINAL)
    Q_PROPERTY(QString readinessRepository READ readinessRepository NOTIFY changed FINAL)
    Q_PROPERTY(bool readinessWaiting READ readinessWaiting NOTIFY changed FINAL)
    Q_PROPERTY(double readinessProgress READ readinessProgress NOTIFY changed FINAL)
    Q_PROPERTY(
        QList<ctxfab::AnswerSourceEntry> sourceEntries READ sourceEntries NOTIFY changed FINAL)
    Q_PROPERTY(int sourcesUpdating READ sourcesUpdating NOTIFY changed FINAL)
    Q_PROPERTY(int sourcesNeedingAttention READ sourcesNeedingAttention NOTIFY changed FINAL)
    Q_PROPERTY(bool sourceRefreshPending READ sourceRefreshPending NOTIFY changed FINAL)
    Q_PROPERTY(QString sourceRefreshFeedback READ sourceRefreshFeedback NOTIFY changed FINAL)
    Q_PROPERTY(QString scopeRepositoryId READ scopeRepositoryId NOTIFY changed FINAL)
    Q_PROPERTY(QString scopeRepositoryName READ scopeRepositoryName NOTIFY changed FINAL)
    Q_PROPERTY(QString scopeBranchName READ scopeBranchName NOTIFY changed FINAL)
    Q_PROPERTY(QString selectedBranch READ selectedBranch NOTIFY changed FINAL)
    Q_PROPERTY(bool ready READ ready NOTIFY changed FINAL)
    Q_PROPERTY(bool busy READ busy NOTIFY changed FINAL)
    Q_PROPERTY(bool cancelling READ cancelling NOTIFY changed FINAL)
    Q_PROPERTY(QString progressMessage READ progressMessage NOTIFY changed FINAL)
    Q_PROPERTY(bool canAsk READ canAsk NOTIFY changed FINAL)
    Q_PROPERTY(bool questionTooLong READ questionTooLong NOTIFY changed FINAL)
    Q_PROPERTY(bool modelsBusy READ modelsBusy NOTIFY changed FINAL)
    Q_PROPERTY(QStringList modelLabels READ modelLabels NOTIFY changed FINAL)
    Q_PROPERTY(QStringList modelProfileIds READ modelProfileIds NOTIFY changed FINAL)
    Q_PROPERTY(QString activeModel READ activeModel NOTIFY changed FINAL)
    Q_PROPERTY(int activeModelIndex READ activeModelIndex NOTIFY changed FINAL)
    Q_PROPERTY(QString modelFeedback READ modelFeedback NOTIFY changed FINAL)
    Q_PROPERTY(QString pendingModelProfile READ pendingModelProfile NOTIFY changed FINAL)
    Q_PROPERTY(QString modelFailureProfile READ modelFailureProfile NOTIFY changed FINAL)
    Q_PROPERTY(QString question READ question NOTIFY changed FINAL)
    Q_PROPERTY(QString submittedQuestion READ submittedQuestion NOTIFY changed FINAL)
    Q_PROPERTY(QString traceId READ traceId NOTIFY changed FINAL)
    Q_PROPERTY(QString feedback READ feedback NOTIFY changed FINAL)
    Q_PROPERTY(ctxfab::AnswerResult result READ result NOTIFY changed FINAL)
    Q_PROPERTY(QList<ctxfab::SessionQuestion> sessionQuestions READ sessionQuestions NOTIFY
                   sessionQuestionsChanged FINAL)
    Q_PROPERTY(QString resumeStage READ resumeStage NOTIFY changed FINAL)
    Q_PROPERTY(QStringList resumeSourceLabels READ resumeSourceLabels NOTIFY changed FINAL)
    Q_PROPERTY(QString resumeFeedback READ resumeFeedback NOTIFY changed FINAL)

  public:
    enum ResumeStage { ResumeIdle, ResumeChecking, ResumeChooseSource, ResumeConfirm };

    explicit Answers(BackendSupervisor &backend);

    [[nodiscard]] bool ready() const;
    [[nodiscard]] bool readinessKnown() const { return readiness_.is_can_ask_Set(); }
    [[nodiscard]] bool readinessUnavailable() const { return readinessUnavailable_; }
    [[nodiscard]] bool readyToAnswer() const {
        return pinnedScope() ? ready() && activeModelIndex() >= 0 : readiness_.isCanAsk();
    }
    [[nodiscard]] QStringList searchableBranches() const;
    [[nodiscard]] QString readinessAction() const { return readiness_.getAction(); }
    [[nodiscard]] QString readinessMessage() const;
    [[nodiscard]] QString readinessDetail() const;
    [[nodiscard]] QString readinessRepository() const {
        return readiness_.getRepository().getName();
    }
    [[nodiscard]] bool readinessWaiting() const { return readiness_.isWaiting(); }
    [[nodiscard]] double readinessProgress() const;
    [[nodiscard]] QList<AnswerSourceEntry> sourceEntries() const;
    [[nodiscard]] int sourcesUpdating() const {
        return readiness_.getSourceFreshness().getUpdating();
    }
    [[nodiscard]] int sourcesNeedingAttention() const {
        return readiness_.getSourceFreshness().getNeedsAttention();
    }
    [[nodiscard]] bool sourceRefreshPending() const { return sourceRefreshPending_; }
    [[nodiscard]] QString sourceRefreshFeedback() const { return sourceRefreshFeedback_; }
    [[nodiscard]] QString scopeRepositoryId() const { return QString::number(repositoryId_); }
    [[nodiscard]] QString scopeRepositoryName() const { return repositoryName_; }
    [[nodiscard]] QString scopeBranchName() const { return branch_; }
    [[nodiscard]] QString selectedBranch() const;
    [[nodiscard]] bool busy() const { return !requestId_.isEmpty(); }
    [[nodiscard]] bool cancelling() const { return cancelling_; }
    [[nodiscard]] bool canAsk() const;
    [[nodiscard]] bool questionTooLong() const;
    [[nodiscard]] bool modelsBusy() const { return modelsBusy_; }
    [[nodiscard]] QStringList modelLabels() const;
    [[nodiscard]] QStringList modelProfileIds() const;
    [[nodiscard]] QString activeModel() const { return models_.getActiveProfile(); }
    [[nodiscard]] int activeModelIndex() const;
    [[nodiscard]] QString modelFeedback() const { return modelFeedback_; }
    [[nodiscard]] QString pendingModelProfile() const {
        return modelsBusy_ ? requestedModel_ : QString{};
    }
    [[nodiscard]] QString modelFailureProfile() const {
        return modelFeedback_.isEmpty() ? QString{} : requestedModel_;
    }
    [[nodiscard]] QString question() const { return question_; }
    [[nodiscard]] QString submittedQuestion() const { return submittedQuestion_; }
    [[nodiscard]] QString traceId() const { return traceId_; }
    [[nodiscard]] QString feedback() const { return feedback_; }
    [[nodiscard]] AnswerResult result() const { return result_; }
    [[nodiscard]] QList<SessionQuestion> sessionQuestions() const { return sessionQuestions_; }
    [[nodiscard]] QString resumeStage() const;
    [[nodiscard]] QStringList resumeSourceLabels() const;
    [[nodiscard]] QString resumeFeedback() const { return resumeFeedback_; }
    Q_INVOKABLE void prepareResume(const ctxfab::SavedAnswer &entry);
    Q_INVOKABLE void chooseResumeSource(int index);
    Q_INVOKABLE void replaceDraft();
    Q_INVOKABLE void cancelResume();
    [[nodiscard]] QString questionForTrace(const QString &traceId) const;

    Q_INVOKABLE void setQuestion(const QString &question);
    Q_INVOKABLE void refreshModels();
    Q_INVOKABLE void refreshReadiness();
    Q_INVOKABLE void retrySource(const QString &id, const QString &branch);
    Q_INVOKABLE void refreshOverviewReadiness();
    Q_INVOKABLE void selectBranch(const QString &id, const QString &name, const QString &branch);
    Q_INVOKABLE void clearBranch();
    Q_INVOKABLE void selectModel(int index);
    Q_INVOKABLE void ask();
    Q_INVOKABLE void cancelAnswer();
    void repositoryPurged(qint64 repository);
    void discardSessionQuestions();

  signals:
    void changed();
    void sessionQuestionsChanged();
    void requestFinished();
    void historyQuestionResumed();

  private:
    static constexpr int InferenceRequestTimeoutMs = 90'000;

    void backendChanged();
    void applyReadiness(const openapi::AnswerReadiness &readiness,
                        bool includeSearchableRepositories);
    void loadReadiness(bool includeSearchableRepositories);
    void loadModels(const QString &profile);
    void finishModels(const QString &message);
    void refreshProgress();
    void stopProgress();
    [[nodiscard]] QString progressMessage() const;
    void acceptAnswer(const openapi::HttpRequestWorker &worker, const openapi::LocalAnswer &answer);
    void rejectAnswer(const openapi::HttpRequestWorker &worker);
    void finishAnswer(const QString &message);
    void rememberQuestion();
    void checkResume(const openapi::AnswerHistoryScope &scope,
                     std::optional<QString> approvedDraft);
    void applyResumedScope(const openapi::AnswerHistoryScope &scope, const QString &name);
    [[nodiscard]] openapi::AnswerHistoryScope currentScope() const;
    [[nodiscard]] bool pinnedScope() const {
        return !historyCommit_.isEmpty() || actionsRunId_ > 0;
    }
    void cancelFailed(const QString &message);

    BackendSupervisor &backend_;
    LocalApiRequest answerRequest_{InferenceRequestTimeoutMs};
    LocalApiRequest cancellationRequest_;
    LocalApiRequest modelsRequest_;
    LocalApiRequest readinessRequest_;
    LocalApiRequest sourceRefreshRequest_;
    LocalApiRequest progressRequest_;
    LocalApiRequest resumeRequest_;
    QTimer progressPoll_;
    QString phase_;
    openapi::AnswerReadiness readiness_;
    qint64 repositoryId_ = 0;
    QString repositoryName_;
    QString branch_;
    QString historyCommit_;
    qint64 actionsRunId_ = 0;
    int actionsRunAttempt_ = 0;
    bool readinessLoading_ = false;
    bool readinessUnavailable_ = false;
    bool sourceRefreshPending_ = false;
    QString sourceRefreshFeedback_;
    openapi::GenerationModels models_;
    AnswerResult result_;
    QList<SessionQuestion> sessionQuestions_;
    QSet<qint64> purgedRepositories_;
    QString requestId_;
    QString question_;
    QString submittedQuestion_;
    QString traceId_;
    QString feedback_;
    QString modelFeedback_;
    QString requestedModel_;
    QString resumeQuestion_;
    openapi::AnswerHistoryScope resumeScope_;
    QList<openapi::AnswerReadinessRepository> resumeAlternatives_;
    QString resumeFeedback_;
    ResumeStage resumeStage_ = ResumeIdle;
    bool cancelling_ = false;
    bool modelsBusy_ = false;
    bool rememberRequest_ = false;
};

} // namespace ctxfab
