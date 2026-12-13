#pragma once

#include "DefaultApi.h"
#include "GitHubConnector.h"

namespace ctxfab {

template <typename Payload, typename Handler>
GitHubConnector::Api *GitHubConnector::begin(void (Api::*response)(Worker *, Payload),
                                             ErrorSignal error, Handler handler,
                                             ConflictHandling conflict) {
    auto *api = beginCommand(error, conflict);
    if (api) {
        connect(api, response, this, [this, handler](const Worker *worker, const Payload &payload) {
            if (worker->getHttpResponseCode() == 200 && payload.isValid()) {
                handler(payload);
            } else {
                finish(QT_TR_NOOP("Invalid response from the backend"));
            }
        });
    }
    return api;
}

} // namespace ctxfab
