#pragma once

#include "DefaultApi.h"
#include "LocalApiRequest.h"
#include "Session.h"

#include <QDeadlineTimer>
#include <QFile>
#include <QProcess>
#include <QTemporaryDir>
#include <QTest>

#include <optional>

namespace ctxfab::test {

class FixtureProcess final : public QProcess {
  public:
    ~FixtureProcess() override {
        if (state() != NotRunning) {
            terminate();
            if (!waitForFinished(2500)) {
                kill();
                waitForFinished(1000);
            }
        }
    }

    QString failure() {
        if (error() == FailedToStart)
            return QStringLiteral("failed to start");
        // Report known error classes only. Raw stderr may contain private paths or credentials.
        const auto output = readAllStandardError();
        QString reason = output.isEmpty() ? "no stderr" : "stderr withheld";
        for (const auto *category : {"Permission denied", "Address already in use", "No space left",
                                     "Too many open files", "database is locked", "panicked at"}) {
            if (output.contains(category)) {
                reason = QString::fromLatin1(category);
                break;
            }
        }
        return QStringLiteral("%1 (code %2, %3)")
            .arg(exitStatus() == CrashExit ? "crashed" : "exited")
            .arg(exitCode())
            .arg(reason);
    }
};

class BackendFixture {
    // Stop the backend before its origin and remove the profile last.
    QTemporaryDir directory_;
    FixtureProcess origin_;

  public:
    [[nodiscard]] QString endpoint() const { return marker("profile/endpoint.json"); }
    [[nodiscard]] QString marker(const QString &name) const { return directory_.filePath(name); }
    [[nodiscard]] const QString &error() const { return error_; }

  protected:
    bool startOrigin(const QString &script, const QStringList &options = {}) {
        if (!directory_.isValid())
            return fail("cannot create temporary profile");
        const QDeadlineTimer deadline(8000);
        origin_.start("python3", QStringList{"-B", script, directory_.path()} + options);
        return wait("origin port", deadline, [&] {
            QFile file(marker("port"));
            if (!file.open(QIODevice::ReadOnly))
                return false;
            port_ = QString::fromLatin1(file.readAll()).trimmed();
            return port_.toUShort() != 0;
        });
    }

    bool startBackend(const QString &program, const QStringList &args, int timeoutMs = 8000) {
        const QDeadlineTimer deadline(timeoutMs);
        server_.start(program, args);
        if (!wait("backend endpoint", deadline, [&] { return QFile::exists(endpoint()); }))
            return false;
        const auto session = Session::read(endpoint());
        if (!session || session->processId != server_.processId())
            return fail("invalid or stale backend endpoint");
        std::optional<int> statusCode;
        bool ready = false;
        LocalApiRequest request(timeoutMs);
        auto *api = request.begin(*session);
        QObject::connect(
            api, &openapi::DefaultApi::readStatusSignalFull, api,
            [&](const openapi::HttpRequestWorker *worker, const openapi::Status &status) {
                ready = worker->getHttpResponseCode() == 200 && status.isValid() &&
                        status.getApiVersion() == 1 && status.getStatus() == "ready";
                statusCode = worker->getHttpResponseCode();
            });
        QObject::connect(api, &openapi::DefaultApi::readStatusSignalErrorFull, api,
                         [&](const openapi::HttpRequestWorker *worker) {
                             statusCode = worker->getHttpResponseCode();
                         });
        api->readStatus();
        if (!wait("GET /v1/status", deadline, [&] { return statusCode.has_value(); }))
            return false;
        return ready || fail(QStringLiteral("GET /v1/status failed readiness check (HTTP %1)")
                                 .arg(*statusCode));
    }

    QString port_;
    FixtureProcess server_;

  private:
    bool fail(const QString &message) {
        error_ = message;
        return false;
    }

    template <typename Ready>
    bool wait(const QString &stage, QDeadlineTimer deadline, Ready ready) {
        const auto stopped = [](const QProcess &process) {
            return !process.program().isEmpty() && process.state() == QProcess::NotRunning;
        };
        const auto completed = QTest::qWaitFor(
            [&] { return stopped(origin_) || stopped(server_) || ready(); }, deadline);
        if (stopped(origin_))
            return fail(stage + ": origin " + origin_.failure());
        if (stopped(server_))
            return fail(stage + ": server " + server_.failure());
        return completed || fail(stage + ": timed out");
    }

    QString error_;
};

} // namespace ctxfab::test
