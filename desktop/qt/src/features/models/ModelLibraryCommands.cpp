#include "ModelLibrary.h"

#include "BackendSupervisor.h"
#include "DefaultApi.h"

#include <utility>

namespace ctxfab {
namespace {

using Api = openapi::DefaultApi;
using Worker = openapi::HttpRequestWorker;
using Action = LibraryModel::Action;

} // namespace

bool ModelLibrary::canIssueCommand() const {
    return poll_.isActive() && catalogReady_ && !catalogFailed_ && command_ == CommandState::Idle &&
           !removal_.isValid();
}

Api *ModelLibrary::beginCommand(const QString &profile, CommandState state) {
    const auto session = backend_.session();
    if (!session) {
        return nullptr;
    }
    pendingProfile_ = profile;
    command_ = state;
    commandFeedback_.clear();
    feedbackProfile_.clear();
    emit changed();
    return commandRequest_.begin(*session);
}

void ModelLibrary::act(const LibraryModel &selected) {
    const auto profile = selected.profile();
    const auto action = selected.action();
    if (!canIssueCommand() || action == Action::NoAction || entry(profile).action() != action) {
        return;
    }
    const auto state =
        action == Action::Remove ? CommandState::PreparingRemoval : CommandState::Writing;
    if (auto *api = beginCommand(profile, state)) {
        if (action == Action::Remove) {
            sendRemovalPlan(*api, profile);
        } else if (action == Action::Download) {
            sendDownload(*api, profile);
        } else {
            sendTransferControl(*api, profile, action);
        }
    }
}

void ModelLibrary::sendDownload(Api &api, const QString &profile) {
    connect(&api, &Api::requestModelDownloadSignalFull, this,
            [this](const Worker *worker) { commandAccepted(*worker, 202); });
    connect(&api, &Api::requestModelDownloadSignalErrorFull, this,
            [this](const Worker *worker) { commandRejected(*worker); });
    openapi::ModelDownloadRequest request;
    request.setProfile(profile);
    api.requestModelDownload(request);
}

void ModelLibrary::sendTransferControl(Api &api, const QString &profile, Action action) {
    const bool pause = action == Action::Pause;
    connect(&api, pause ? &Api::pauseModelDownloadSignalFull : &Api::resumeModelDownloadSignalFull,
            this, [this](const Worker *worker) { commandAccepted(*worker, 202); });
    connect(&api,
            pause ? &Api::pauseModelDownloadSignalErrorFull
                  : &Api::resumeModelDownloadSignalErrorFull,
            this, [this](const Worker *worker) { commandRejected(*worker); });
    const auto control = pause ? &Api::pauseModelDownload : &Api::resumeModelDownload;
    (api.*control)(profile);
}

void ModelLibrary::discard(const QString &profile) {
    if (!canIssueCommand() || !entry(profile).canDiscard()) {
        return;
    }
    if (auto *api = beginCommand(profile, CommandState::Writing)) {
        connect(api, &Api::discardModelPartialSignalFull, this,
                [this](const Worker *worker) { commandAccepted(*worker, 204); });
        connect(api, &Api::discardModelPartialSignalErrorFull, this,
                [this](const Worker *worker) { commandRejected(*worker); });
        api->discardModelPartial(profile);
    }
}

void ModelLibrary::sendRemovalPlan(Api &api, const QString &profile) {
    connect(&api, &Api::readModelRemovalPlanSignalFull, this,
            [this](const Worker *worker, const openapi::ModelRemovalPlan &plan) {
                finishRemovalPlan(*worker, plan);
            });
    connect(&api, &Api::readModelRemovalPlanSignalErrorFull, this,
            [this](const Worker *worker) { commandRejected(*worker); });
    api.readModelRemovalPlan(profile);
}

void ModelLibrary::finishRemovalPlan(const Worker &worker, const openapi::ModelRemovalPlan &plan) {
    if (worker.getHttpResponseCode() != 200 || !plan.isValid() ||
        plan.getProfile() != pendingProfile_ || plan.getIdentity().isEmpty() ||
        plan.getBytes() < 0) {
        commandRejected(worker);
        return;
    }
    endCommand();
    removal_ = plan;
    emit changed();
}

void ModelLibrary::cancelRemoval() {
    if (removal_.isValid()) {
        removal_ = {};
        staleRemoval_ = false;
        emit changed();
    }
}

void ModelLibrary::confirmRemoval() {
    if (!poll_.isActive() || !removal_.isValid() || command_ != CommandState::Idle) {
        return;
    }
    const auto plan = std::exchange(removal_, {});
    staleRemoval_ = false;
    if (auto *api = beginCommand(plan.getProfile(), CommandState::Writing)) {
        connect(api, &Api::deleteModelDownloadSignalFull, this,
                [this](const Worker *worker) { commandAccepted(*worker, 204); });
        connect(api, &Api::deleteModelDownloadSignalErrorFull, this,
                [this](const Worker *worker) { removalRejected(*worker); });
        openapi::ModelRemovalRequest confirmation;
        confirmation.setIdentity(plan.getIdentity());
        api->deleteModelDownload(plan.getProfile(), openapi::OptionalParam(confirmation));
    } else {
        emit changed();
    }
}

void ModelLibrary::commandAccepted(const Worker &worker, int expectedStatus) {
    if (worker.getHttpResponseCode() != expectedStatus) {
        commandRejected(worker);
        return;
    }
    if (poll_.isActive()) {
        commandRequest_.cancel();
        command_ = CommandState::AwaitingCatalog;
        cancelReads();
        refresh();
    } else {
        endCommand();
    }
    emit changed();
}

void ModelLibrary::commandRejected(const Worker &worker) {
    feedbackProfile_ = pendingProfile_;
    commandFeedback_ = LocalApiRequest::rejection(worker, tr("Could not update the model."));
    staleRemoval_ = false;
    endCommand();
    emit changed();
}

void ModelLibrary::removalRejected(const Worker &worker) {
    const openapi::Problem problem(QString::fromUtf8(worker.response));
    if (problem.getCode() != QStringLiteral("stale_model_removal")) {
        commandRejected(worker);
        return;
    }
    const auto profile = pendingProfile_;
    endCommand();
    if (!poll_.isActive()) {
        emit changed();
        return;
    }
    if (auto *api = beginCommand(profile, CommandState::PreparingRemoval)) {
        staleRemoval_ = true;
        sendRemovalPlan(*api, profile);
    } else {
        emit changed();
    }
}

void ModelLibrary::endCommand() {
    commandRequest_.cancel();
    command_ = CommandState::Idle;
    pendingProfile_.clear();
}

} // namespace ctxfab
