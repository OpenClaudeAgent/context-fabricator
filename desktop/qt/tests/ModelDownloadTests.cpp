#include "BackendFixture.h"
#include "BackendSupervisor.h"
#include "HubCatalog.h"
#include "ModelLibrary.h"

#include <QFile>
#include <QNetworkReply>
#include <QtTest>

namespace {

using Entry = ctxfab::LibraryModel;
constexpr auto Q5 = "qwen3-4b-instruct-2507-q5-k-m-5bde5e9d-v1";
constexpr qint64 FirstChunk = 1'048'576;

class Fixture : public ctxfab::test::BackendFixture {
  public:
    bool start(const QString &executable) {
        if (!startOrigin(CTXFAB_HUB_FIXTURE, {"--setup-q5"}))
            return false;
        auto environment = QProcessEnvironment::systemEnvironment();
        environment.insert("CTXFAB_TEST_HUGGING_FACE_PORT", port_);
        server_.setProcessEnvironment(environment);
        return startBackend(executable, {marker("profile")});
    }

    void releaseFirstChunk() const {
        QNetworkAccessManager network;
        const QUrl url(QStringLiteral("http://127.0.0.1:%1/__ui/release-q5").arg(port_));
        auto *reply = network.post(QNetworkRequest(url), QByteArray{});
        QTRY_VERIFY(reply->isFinished());
        QCOMPARE(reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt(), 204);
    }

    [[nodiscard]] QString weightFile(const QString &profile) const {
        return marker(QStringLiteral("profile/inference/%1.gguf").arg(profile));
    }
};

} // namespace

class ModelDownloadTests : public QObject {
    Q_OBJECT

  private slots:
    void searchesDownloadsAndPreservesIdentityAcrossRemovalConfirmation() {
        const auto executable = qEnvironmentVariable("CTXFAB_TEST_BACKEND_EXECUTABLE");
        if (executable.isEmpty()) {
            QSKIP("Set CTXFAB_TEST_BACKEND_EXECUTABLE to exercise model removal");
        }
        Fixture fixture;
        QVERIFY2(fixture.start(executable), qPrintable(fixture.error()));
        ctxfab::BackendSupervisor backend(
            {.executable = {}, .directory = {}, .externalEndpoint = fixture.endpoint()});
        ctxfab::ModelLibrary library(backend);
        QCOMPARE(library.modelFolder().toLocalFile() + "/sample.gguf",
                 fixture.weightFile("sample"));
        library.open();
        QTRY_VERIFY(library.catalogReady());
        library.setQuery("fixture/catalog-qwen");
        QSignalSpy updated(&library, &ctxfab::ModelLibrary::installedModelsChanged);
        ctxfab::HubCatalog hub(backend);
        connect(&hub, &ctxfab::HubCatalog::downloadAccepted, &library,
                &ctxfab::ModelLibrary::refresh);
        hub.open();
        hub.setQuery("catalog");
        hub.search();
        QTRY_COMPARE(hub.repositories().size(), 1);
        QCOMPARE(hub.repositories().first().label(), QString("fixture/catalog-qwen"));
        hub.openRepository(0);
        QTRY_COMPARE(hub.variants().size(), 1);
        QCOMPARE(hub.variants().first().label(), QString("Qwen3-4B-Instruct-2507-Q4_K_M.gguf"));
        hub.selectVariant(0);
        QSignalSpy accepted(&hub, &ctxfab::HubCatalog::downloadAccepted);
        hub.download();
        QTRY_COMPARE_WITH_TIMEOUT(accepted.size(), 1, 10000);
        QVERIFY(!hub.active());
        const auto profile = accepted.constFirst().constFirst().toString();
        QVERIFY(!profile.isEmpty());
        const auto path = fixture.weightFile(profile);
        QTRY_COMPARE_WITH_TIMEOUT(library.answerModels()->entryAt(0).action(), Entry::Remove,
                                  12000);
        QCOMPARE(library.answerModels()->entryAt(0).profile(), profile);
        QVERIFY(QFile::exists(path));
        QCOMPARE(updated.count(), 1);

        library.act(library.answerModels()->entryAt(0));
        QTRY_VERIFY(!library.removalMessage().isEmpty());
        QVERIFY(library.removalMessage().contains(profile));
        library.cancelRemoval();
        QVERIFY(library.removalMessage().isEmpty());
        QVERIFY(QFile::exists(path));

        library.act(library.answerModels()->entryAt(0));
        QTRY_VERIFY(!library.removalMessage().isEmpty());
        const auto previous = path + QStringLiteral(".original");
        QVERIFY(QFile::rename(path, previous));
        QVERIFY(QFile::copy(previous, path));
        library.confirmRemoval();
        QTRY_VERIFY(library.removalMessage().contains("Review the updated removal plan"));
        QVERIFY(QFile::exists(path));
        library.confirmRemoval();
        QTRY_COMPARE_WITH_TIMEOUT(library.answerModels()->entryAt(0).action(), Entry::Download,
                                  8000);
        QVERIFY(!QFile::exists(path));
        QVERIFY(QFile::exists(previous));
        QCOMPARE(updated.count(), 2);
    }

    void filtersAvailableModelsAndControlsTheLiveDownload() {
        const auto executable = qEnvironmentVariable("CTXFAB_TEST_BACKEND_EXECUTABLE");
        if (executable.isEmpty()) {
            QSKIP("Set CTXFAB_TEST_BACKEND_EXECUTABLE to exercise the Rust model library");
        }
        Fixture fixture;
        QVERIFY2(fixture.start(executable), qPrintable(fixture.error()));
        ctxfab::BackendSupervisor backend(
            {.executable = {}, .directory = {}, .externalEndpoint = fixture.endpoint()});
        ctxfab::ModelLibrary library(backend);

        library.open();
        QTRY_VERIFY(library.catalogReady());
        QVERIFY(library.answerModels()->count() >= 2);
        QVERIFY(library.embeddingModels()->count() > 0);
        QVERIFY(library.downloads()->count() == 0);
        library.setQuery("  q5_k_m  ");
        QCOMPARE(library.answerModels()->count(), 1);
        QCOMPARE(library.answerModels()->entryAt(0).profile(), QString(Q5));
        QCOMPARE(library.answerModels()->entryAt(0).totalBytes(), 2'889'514'080LL);
        QVERIFY(!library.answerModels()->entryAt(0).sourceUrl().isEmpty());
        QVERIFY(library.embeddingModels()->count() == 0);

        library.act(library.answerModels()->entryAt(0));
        QTRY_COMPARE_WITH_TIMEOUT(library.downloads()->count(), 1, 8000);
        QCOMPARE(library.downloads()->entryAt(0).action(), Entry::Pause);
        QCOMPARE(library.downloads()->entryAt(0).downloadedBytes(), 0);
        library.setQuery("unmatched");
        QVERIFY(library.answerModels()->count() == 0);
        QCOMPARE(library.downloads()->entryAt(0).profile(), QString(Q5));
        QSignalSpy reset(library.downloads(), &QAbstractItemModel::modelReset);
        QSignalSpy changed(library.downloads(), &QAbstractItemModel::dataChanged);
        fixture.releaseFirstChunk();
        QVERIFY(!QTest::currentTestFailed());
        QTRY_COMPARE_WITH_TIMEOUT(library.downloads()->entryAt(0).downloadedBytes(), FirstChunk,
                                  10000);
        QVERIFY(!changed.isEmpty());
        QVERIFY(reset.isEmpty());

        library.act(library.downloads()->entryAt(0));
        QTRY_COMPARE_WITH_TIMEOUT(library.downloads()->entryAt(0).action(), Entry::Resume, 8000);
        QVERIFY(library.downloads()->entryAt(0).canDiscard());
        library.act(library.downloads()->entryAt(0));
        QTRY_COMPARE_WITH_TIMEOUT(library.downloads()->entryAt(0).action(), Entry::Pause, 8000);
        QTRY_VERIFY_WITH_TIMEOUT(library.downloads()->entryAt(0).downloadedBytes() > FirstChunk,
                                 8000);
        library.act(library.downloads()->entryAt(0));
        QTRY_COMPARE_WITH_TIMEOUT(library.downloads()->entryAt(0).action(), Entry::Resume, 8000);
        library.discard(Q5);
        QTRY_VERIFY(library.downloads()->count() == 0);
        library.setQuery("q5_k_m");
        QCOMPARE(library.answerModels()->entryAt(0).downloadedBytes(), 0);
        QCOMPARE(library.answerModels()->entryAt(0).action(), Entry::Download);
        QVERIFY(library.feedback().isEmpty());
        library.close();
    }
};

QTEST_GUILESS_MAIN(ModelDownloadTests)
#include "ModelDownloadTests.moc"
