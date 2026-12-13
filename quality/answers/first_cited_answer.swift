import AppKit
import ComposableArchitecture
import DesktopFeature
import Foundation
import LocalAPI
import SwiftUI

@testable import ContextFabricator

@main
struct FirstCitedAnswer {
  struct Failure: LocalizedError {
    let errorDescription: String?
    init(_ description: String) { errorDescription = description }
  }

  @MainActor
  static func main() async {
    do {
      try await run()
    } catch {
      FileHandle.standardError.write(Data("\(error.localizedDescription)\n".utf8))
      exit(1)
    }
  }

  @MainActor
  static func run() async throws {
    let args = CommandLine.arguments
    let environment = ProcessInfo.processInfo.environment
    let directory = URL(filePath: args[1], directoryHint: .isDirectory)
    let output = URL(filePath: environment["CTXFAB_WINDOW_EVIDENCE"]!)
    let setupRestart = environment["CTXFAB_TEST_SETUP_RESTART"] != nil
    let supervisor = BackendSupervisor(
      directory: directory, helper: URL(filePath: args[2]),
      fixtureArguments: [
        "--github-scheduled-fixture",
        setupRestart ? environment["CTXFAB_SETUP_GITHUB_PORT"]! : args[3],
      ])
    _ = NSApplication.shared.setActivationPolicy(.prohibited)
    let store = Store(initialState: Dashboard.State()) {
      Dashboard(client: .live(supervisor))
    }
    defer { supervisor.stop() }

    let session = try await supervisor.connect()
    await store.send(.refresh).finish()
    try require(store.connection == .ready, "Dashboard failed to load: \(store.connection)")
    if setupRestart {
      try await verifyRestartedSetup(
        store: store, session: session, directory: directory, output: output,
        environment: environment)
      return
    }
    let fixture = URL(filePath: environment["CTXFAB_FIRST_ANSWER_FIXTURE"]!)
    let clean = try await session.status()
    try require(clean.indexedDocuments == 0, "The profile must start with an empty index.")

    if environment["CTXFAB_HISTORY_RESUME_SCENARIO"] != nil {
      try await verifyHistoryResume(store: store, session: session, output: output)
      return
    }
    if environment["CTXFAB_SOURCE_FRESHNESS_SCENARIO"] != nil {
      try await verifySourceFreshness(
        store: store, session: session, fixture: fixture, output: output)
      return
    }
    if let primaryWeights = environment["CTXFAB_MODEL_LIBRARY_PRIMARY_WEIGHTS"] {
      try await verifyLibraryModelSwitch(
        store: store, session: session, directory: directory,
        primaryWeights: URL(filePath: primaryWeights), output: output)
      return
    }
    if environment["CTXFAB_ANSWER_SCOPE_SCENARIO"] != nil {
      try await verifyAnswerScope(store: store, session: session, output: output)
      try await verifyLiveAnswerProgress(store: store, output: output)
      try await verifyOrganizationSso(
        store: store, session: session, fixture: fixture, output: output)
      return
    }

    let question = "Where is newly_collected_fixture defined?"
    store.send(.destinationChanged(.answers))
    store.send(.answers(.questionChanged(question)))
    await store.send(.answers(.readReadiness)).finish()
    try require(store.answers.branchReadiness?.action == .connectGitHub, "Missing GitHub recovery.")
    try require(!store.answers.canAsk, "An empty profile allowed a question.")
    try await capture("macos-01-connect", store: store, output: output)
    try await captureOverview(
      "01-connect", message: "Connect GitHub to search a repository.", showsBranch: false,
      store: store, output: output)

    store.send(.destinationChanged(.connectors))
    await store.send(.github(.manage)).finish()
    store.send(.github(.openAccount))
    await store.send(.github(.authorize(.init("github_pat_fixture_invalid")))).finish()
    try require(
      store.github.feedback?.localizedCaseInsensitiveContains("token") == true,
      "The invalid token did not report a GitHub error.")
    if let snapshot = store.github.snapshot {
      try await captureView(
        GitHubAccountSheet(
          store: store.scope(state: \.github, action: \.github), snapshot: snapshot),
        name: "macos-02-token-rejected", output: output, size: NSSize(width: 560, height: 550))
    }
    await store.send(.github(.authorize(.init("github_pat_fixture_primary")))).finish()
    try require(store.github.snapshot?.credential == .connected, "Valid GitHub token was rejected.")

    store.send(.destinationChanged(.answers))
    await store.send(.answers(.readReadiness)).finish()
    try require(
      store.answers.branchReadiness?.action == .addRepository, "Missing add-repository action.")
    try require(store.answers.question == question, "GitHub authorization changed the draft.")
    store.send(.destinationChanged(.connectors))
    await store.send(.github(.add)).finish()
    guard let candidate = store.github.candidates.first(where: { $0.id == 41 }) else {
      throw Failure("The fixture repository was not discoverable.")
    }
    store.send(.github(.select(candidate)))
    guard var draft = store.github.draft else {
      throw Failure("Repository configuration did not open.")
    }
    draft.features = .init(currentCode: true, history: false, actions: false, codeGraph: false)
    store.send(.github(.change(draft)))
    await store.send(.github(.save)).finish()
    guard let repositories = store.github.snapshot?.repositories,
      let repository = repositories.first
    else { throw Failure("Repository configuration did not save.") }

    try await captureView(
      GitHubView(
        store: store.scope(state: \.github, action: \.github),
        traceInspector: store.scope(state: \.traceInspector, action: \.traceInspector),
        answers: store.scope(state: \.answers, action: \.answers),
        recovery: .constant(nil)),
      name: "macos-00-github-handoff", output: output, size: NSSize(width: 860, height: 640))

    store.send(.answers(.repositoriesLoaded(repositories)))
    store.send(
      .answers(
        .selectCode(.init(repositoryId: repository.repository.id, branch: repository.branch))))
    store.send(.destinationChanged(.answers))
    await store.send(.answers(.readReadiness)).finish()
    try require(
      store.answers.branchReadiness?.waiting == true, "Initial sync progress was missing.")
    try await capture("macos-03-syncing", store: store, output: output)
    try await captureOverview(
      "02-syncing", message: "Syncing the branch for the first time…", showsBranch: false,
      store: store, output: output)

    try Data().write(to: fixture.appending(path: "deny-contents"))
    try FileManager.default.removeItem(at: fixture.appending(path: "hold-code-tree"))
    try await waitForReadiness("GitHub branch access needs attention.", store: store)
    try require(store.answers.question == question, "Branch sync changed the draft.")
    try require(
      store.answers.branchReadiness?.repository?.id == 41, "Retry lost the selected repository.")
    try await capture("macos-04-access-lost", store: store, output: output)

    try FileManager.default.removeItem(at: fixture.appending(path: "deny-contents"))
    store.send(.destinationChanged(.connectors))
    await store.send(.github(.reload)).finish()
    store.send(.github(.edit(repository)))
    await store.send(.github(.verifyAccess)).finish()
    store.send(.github(.dismissPanel))
    store.send(.destinationChanged(.answers))
    try await waitForReadiness("Set up a local model to start asking questions.", store: store)
    try require(!store.answers.canAsk, "Answers submitted with no model installed.")
    try await capture("macos-05-model-missing", store: store, output: output)
    try await captureOverview(
      "03-model", message: "Set up a local model to start asking questions.", showsBranch: true,
      store: store, output: output)

    guard let modelRepository = try await session.searchHubCatalog("catalog").first,
      let variant = try await session.hubCatalogVariants(modelRepository).first(where: {
        $0.file.contains("Q8_0")
      })
    else { throw Failure("The fixture answer model did not appear in the catalog.") }
    let profile = try await session.installHubModel(modelRepository, variant: variant)
    try await waitForReadiness("Answer model download failed.", store: store)
    try require(
      store.answers.branchReadiness?.action == .manageModels, "Download failure has no recovery.")
    try await capture("macos-06-download-failed", store: store, output: output)
    try await controlHub("allow-q8-retry", environment: environment)
    let downloads = try await session.modelDownloads()
    store.send(.modelLibrary(.catalogLoaded(downloads)))
    await store.send(.modelLibrary(.install(profile))).finish()
    try await waitForReadiness("Preparing the answer model…", store: store)
    try await controlHub("release-q8", environment: environment)
    try await waitForReadiness("Select an installed answer model.", store: store)
    await store.send(.answers(.loadModels)).finish()
    try require(
      store.answers.models?.profiles.contains { $0.id == profile } == true,
      "The installed model was not selectable without restarting.")
    await store.send(.answers(.selectModel(profile))).finish()
    await store.send(.answers(.readReadiness)).finish()
    try require(
      store.answers.canAsk, "The draft did not become runnable when the model was available.")
    try require(store.answers.question == question, "Model setup changed the draft.")
    try await captureOverview(
      "04-ready", message: nil, showsBranch: true, store: store, output: output)

    await store.send(.answers(.ask)).finish()
    guard let answer = store.answers.answer else {
      throw Failure(
        "The request did not return a published answer: \(store.answers.answerFeedback ?? "")")
    }
    try require(
      answer.outcome == .answered && answer.text?.contains("src/z-new.rs") == true,
      "The answer did not use branch data. Result: \(answer)")
    try require(
      answer.citations.contains { $0.quote.contains("newly_collected_fixture") },
      "The answer did not cite the synchronized branch.")
    try await capture("macos-07-cited", store: store, output: output)

    store.send(.answers(.questionChanged("Fabricate a quote of newly_collected_fixture")))
    await store.send(.answers(.ask)).finish()
    try require(
      store.answers.answer?.outcome == .insufficientEvidence,
      "The fabricated citation was not rejected.")
    try require(
      store.answers.answer?.citations.isEmpty == true, "Answers returned an invented citation.")
    print(
      "Fresh profile → GitHub rejection → tracked branch → sync retry → model setup → verified citation."
    )
  }

  @MainActor
  static func verifyRestartedSetup(
    store: StoreOf<Dashboard>, session: SessionClient, directory: URL, output: URL,
    environment: [String: String]
  ) async throws {
    struct Endpoint: Decodable { let processId: Int }
    let endpoint = try JSONDecoder().decode(
      Endpoint.self, from: Data(contentsOf: directory.appending(path: "endpoint.json")))
    guard let previous = environment["CTXFAB_SETUP_PREVIOUS_PID"].flatMap(Int.init),
      previous != endpoint.processId
    else { throw Failure("Expected a new backend process after restart.") }
    print("Backend restarted: \(previous) -> \(endpoint.processId)")

    let catalog = try await session.modelDownloads()
    let runtime = try await session.runtimeStatus()
    let choices = InferenceSetupChoices(profiles: catalog)
    guard let model = choices.answers.first,
      model.profile == environment["CTXFAB_SETUP_INSTALLED_PROFILE"],
      model.state == .installed, runtime.state == .ready
    else { throw Failure("Setup did not prefer the installed model after restart.") }
    let setup = store.scope(state: \.modelLibrary, action: \.modelLibrary)
      .scope(state: \.setup, action: \.setup)
    let initialStatus = try await session.inferenceSetupStatus()
    try require(initialStatus == nil, "Setup had already been confirmed before restart.")
    try await captureView(
      InferenceSetupView(
        store: setup, profiles: catalog, catalogFeedback: nil, runtime: runtime, manageDownloads: {}
      ),
      name: "macos-selection", output: output, size: NSSize(width: 600, height: 560),
      followUps: [
        {
          await setup.send(
            .review(
              .init(answerProfile: model.profile, embedding: false, runtimeSource: .hosted), nil)
          ).finish()
          guard let plan = setup.plan else {
            throw Failure("Setup review did not return a plan. \(setup.feedback ?? "")")
          }
          try require(
            plan.selection.answerProfile == model.profile && plan.answerInstalled
              && plan.maximumTransferBytes == 0 && plan.peakAdditionalBytes == 0
              && plan.canStart && !plan.runtimeRequired,
            "Setup planned a transfer or could not reuse the installed model.")
          return "macos-review"
        },
        {
          await setup.send(.confirm).finish()
          let deadline = ContinuousClock.now + .seconds(35)
          repeat {
            let status = try await session.inferenceSetupStatus()
            await setup.send(.statusPolled(status)).finish()
            if let status, status.phase == .completed {
              try require(
                status.answerReady && status.selection?.answerProfile == model.profile,
                "Setup completed with a different model.")
              let active = try await session.generationModels()
              try require(
                active.activeProfile == model.profile,
                "Enable Model did not activate the local model.")
              return "macos-enabled"
            }
            if let status, status.phase == .failed || status.phase == .interrupted {
              throw Failure("Model activation failed. \(status.error ?? "")")
            }
            try await Task.sleep(for: .milliseconds(250))
          } while ContinuousClock.now < deadline
          throw Failure("Model activation did not complete. \(setup.feedback ?? "")")
        },
      ])
    print("Enable Model completed with the installed profile and 0 bytes to download.")

    let question = environment["CTXFAB_SETUP_QUESTION"]!
    store.send(.destinationChanged(.answers))
    store.send(.answers(.questionChanged(question)))
    await store.send(.answers(.loadModels)).finish()
    await store.send(.answers(.readReadiness)).finish()
    try require(store.answers.canAsk, "Answers is not ready after model activation.")
    await store.send(.answers(.ask)).finish()
    guard let answer = store.answers.answer else {
      throw Failure("Ask locally failed: \(store.answers.answerFeedback ?? "")")
    }
    try require(
      answer.outcome == .answered && answer.model == model.profile && answer.modelContext != nil
        && answer.citations.contains { $0.quote.contains("fn paced_source_fixture") },
      "The activated model did not produce a grounded answer. Outcome: \(answer.outcome)")
    try await capture("macos-answer", store: store, output: output)
    print("Ask locally generated a verified citation using the activated model.")
  }

  @MainActor
  static func verifyHistoryResume(
    store: StoreOf<Dashboard>, session: SessionClient, output: URL
  ) async throws {
    let features = Components.Schemas.GitHubFeatures(
      currentCode: true, history: false, actions: false, codeGraph: false)
    let authorized = try await session.authorizeGitHub("github_pat_fixture_primary", revision: 0)
    let alpha = try await session.saveGitHub(
      .init(
        revision: authorized.revision, repository: "fixture/alpha", expectedId: 41, branch: "main",
        intervalMinutes: 60, features: features))
    _ = try await session.saveGitHub(
      .init(
        revision: alpha.revision, repository: "fixture/beta", expectedId: 42, branch: "trunk",
        intervalMinutes: 60, features: features))
    let answers = store.scope(state: \.answers, action: \.answers)
    let history = store.scope(state: \.answerHistory, action: \.answerHistory)
    let source = CodeSelection(repositoryId: 41, branch: "main")
    let replacement = CodeSelection(repositoryId: 42, branch: "trunk")
    let question = "Where is paced_source_fixture defined?"
    let draft = "My unfinished draft"
    store.send(.destinationChanged(.answers))
    await answers.send(.loadRepositories).finish()
    await answers.send(.selectCode(source)).finish()
    await answers.send(.loadModels).finish()
    answers.send(.questionChanged(question))
    let deadline = ContinuousClock.now + .seconds(12)
    repeat {
      await answers.send(.readReadiness).finish()
      if answers.canAsk { break }
      try await Task.sleep(for: .milliseconds(150))
    } while ContinuousClock.now < deadline
    try require(answers.canAsk, "The source did not become searchable.")
    await answers.send(.ask).finish()
    guard let recent = answers.sessionQuestions.first else {
      throw Failure("A completed answer was missing from the session.")
    }
    try require(
      recent.scope.repositoryId == 41 && recent.scope.branch == "main"
        && recent.answer?.citations.contains { $0.quote.contains("fn paced_source_fixture") }
          == true,
      "Session history did not keep the original scope and citation.")
    await history.send(.loadSettings).finish()
    let disabledPage = try await session.answerHistory(beforeId: nil)
    try require(
      history.confirmed?.enabled == false && disabledPage.entries.isEmpty,
      "Reading session history wrote a durable answer while saving was off.")
    answers.send(.questionChanged(draft))
    let size = NSSize(width: 840, height: 580)
    func historyView(_ pane: AnswerHistoryView.Pane) -> AnswerHistoryView {
      AnswerHistoryView(
        store: history, answers: answers, initialPane: pane, showSettings: {}, showTrace: { _ in })
    }
    try await captureView(
      historyView(.session), name: "macos-history-01-session", output: output, size: size,
      followUps: [
        {
          await answers.send(.resume(.prepare(recent.text, recent.scope))).finish()
          try require(
            answers.resume?.phase == .confirm && answers.question == draft,
            "Resume replaced an existing draft without confirmation.")
          return "macos-history-02-keep-draft"
        }
      ])
    await answers.send(.resume(.cancel)).finish()
    try require(
      answers.question == draft && answers.codeSelection == source,
      "Keep Draft changed the question or scope.")
    await answers.send(.resume(.prepare(recent.text, recent.scope))).finish()
    await answers.send(.resume(.replaceDraft)).finish()
    try require(
      answers.question == question && answers.codeSelection == source && !answers.answerBusy
        && answers.answer == nil,
      "Confirming did not restore the question and scope without running it.")
    await answers.send(.resume(.cancel)).finish()

    let settings = try await session.answerHistorySettings()
    _ = try await session.saveAnswerHistorySettings(
      .init(revision: settings.revision, enabled: true, retentionDays: settings.retentionDays))
    await answers.send(.ask).finish()
    await history.send(.loadSettings).finish()
    await history.send(.reload).finish()
    guard let entryID = history.entries.first?.id else {
      throw Failure("The saved answer was not recorded.")
    }
    await history.send(.select(entryID)).finish()
    guard let saved = history.selected else {
      throw Failure("The saved answer detail was not available.")
    }
    try require(
      saved.answer.citations.contains { $0.quote.contains("fn paced_source_fixture") },
      "Saved history did not load the verified citation.")
    answers.send(.questionChanged(draft))
    try await captureView(
      historyView(.saved), name: "macos-history-03-saved", output: output, size: size,
      followUps: [
        {
          let current = try await session.githubState()
          _ = try await session.removeGitHub(id: 41, revision: current.revision)
          await answers.send(.resume(.prepare(saved.question, saved.scope))).finish()
          guard case .chooseSource(let options) = answers.resume?.phase else {
            throw Failure("A removed source did not prompt for replacement.")
          }
          try require(
            options.map(\.id) == [42] && answers.question == draft,
            "The removed repository was offered again or the draft changed.")
          return "macos-history-04-source-removed"
        },
        {
          await answers.send(.resume(.chooseSource(replacement))).finish()
          try require(
            answers.resume?.phase == .confirm && answers.question == draft,
            "Changing source replaced the draft without consent.")
          await answers.send(.resume(.replaceDraft)).finish()
          try require(
            answers.codeSelection == replacement && answers.question == question,
            "The replacement source or restored question was lost.")
          return "macos-history-05-applied"
        },
      ])
    try await capture("macos-history-05-restored", store: store, output: output)
    print(
      "Session and saved citations, draft protection and an explicit replacement source verified.")
  }

  @MainActor
  static func verifySourceFreshness(
    store: StoreOf<Dashboard>, session: SessionClient, fixture: URL, output: URL
  ) async throws {
    let features = Components.Schemas.GitHubFeatures(
      currentCode: true, history: false, actions: false, codeGraph: false)
    let authorized = try await session.authorizeGitHub("github_pat_fixture_primary", revision: 0)
    let alpha = try await session.saveGitHub(
      .init(
        revision: authorized.revision, repository: "fixture/alpha", expectedId: 41, branch: "main",
        intervalMinutes: 60, features: features))
    _ = try await session.saveGitHub(
      .init(
        revision: alpha.revision, repository: "fixture/beta", expectedId: 42, branch: "trunk",
        intervalMinutes: 60, features: features))
    let answers = store.scope(state: \.answers, action: \.answers)
    let scope = CodeSelection(repositoryId: 41, branch: "main")
    let old = String(repeating: "a", count: 40)
    let new = String(repeating: "b", count: 40)
    store.send(.destinationChanged(.answers))
    await answers.send(.loadRepositories).finish()
    await answers.send(.selectCode(scope)).finish()
    await answers.send(.loadModels).finish()
    answers.send(.questionChanged("Where is paced_source_fixture defined?"))

    func waitFor(
      _ state: Components.Schemas.AnswerSourceStatus.statePayload, commit: String?,
      canRetry: Bool = false
    ) async throws {
      let deadline = ContinuousClock.now + .seconds(12)
      repeat {
        await answers.send(.readReadiness).finish()
        if let source = answers.branchReadiness?.sourceFreshness?.sources.first,
          source.repository.id == 41 && source.state == state
            && source.commit == commit && source.canRetry == canRetry
        {
          return
        }
        try await Task.sleep(for: .milliseconds(150))
      } while ContinuousClock.now < deadline
      throw Failure("Did not observe source state \(state) at \(commit ?? "no local commit").")
    }

    func askAt(_ commit: String, path: String) async throws {
      try require(answers.canAsk, "Answers blocked a published source.")
      await answers.send(.ask).finish()
      try require(
        answers.answer?.outcome == .answered
          && answers.answer?.citations.contains {
            $0.evidence.revision == commit && $0.evidence.location?.path == path
          } == true,
        "Expected cited answer at \(commit.prefix(10)) in \(path). \(answers.answerFeedback ?? "")")
    }

    try await waitFor(.preparing, commit: nil)
    try require(!answers.canAsk, "An unpublished branch was offered to Answers.")
    try await capture("macos-source-01-first-sync", store: store, output: output)
    try FileManager.default.removeItem(at: fixture.appending(path: "hold-initial-code-tree"))
    try await waitFor(.ready, commit: old)

    for name in ["advance-code", "hold-code-tree", "truncate-refresh-tree"] {
      try Data().write(to: fixture.appending(path: name))
    }
    _ = try await session.refreshGitHubCode(id: 41)
    try await waitFor(.refreshing, commit: old)
    try await askAt(old, path: "src/old.rs")
    try await capture("macos-source-02-refreshing", store: store, output: output)

    try FileManager.default.removeItem(at: fixture.appending(path: "hold-code-tree"))
    try await waitFor(.failed, commit: old, canRetry: true)
    try await askAt(old, path: "src/old.rs")
    try await capture("macos-source-03-failed", store: store, output: output)

    try FileManager.default.removeItem(at: fixture.appending(path: "truncate-refresh-tree"))
    await answers.send(.retrySource(scope)).finish()
    try await waitFor(.ready, commit: new)
    try await askAt(new, path: "src/renamed.rs")
    try await capture("macos-source-04-new-commit", store: store, output: output)

    await answers.send(.selectCode(nil)).finish()
    await answers.send(.readReadiness).finish()
    try require(
      Set(answers.branchReadiness?.sourceFreshness?.sources.map(\.repository.id) ?? []) == [
        41, 42,
      ],
      "The all-sources summary did not cover both branches.")
    try await capture("macos-source-05-all-sources", store: store, output: output)
    print("Answers cited commit A during refresh and after failure, then cited B after Retry.")
  }

  @MainActor
  static func verifyLibraryModelSwitch(
    store: StoreOf<Dashboard>, session: SessionClient, directory: URL,
    primaryWeights: URL, output: URL
  ) async throws {
    let github = try await session.authorizeGitHub("github_pat_fixture_primary", revision: 0)
    _ = try await session.saveGitHub(
      .init(
        revision: github.revision, repository: "fixture/alpha", expectedId: 41,
        branch: "main", intervalMinutes: 60,
        features: .init(currentCode: true, history: false, actions: false, codeGraph: false)))

    let primary = "qwen3-4b-instruct-2507-q4-k-m-3605803b-v1"
    let alternate = "qwen3-4b-instruct-2507-q5-k-m-5bde5e9d-v1"
    let answers = store.scope(state: \.answers, action: \.answers)
    let library = store.scope(state: \.modelLibrary, action: \.modelLibrary)
    let observation = library.send(.observe)
    defer {
      library.send(.stopObserving)
      observation.cancel()
    }
    let deadline = ContinuousClock.now + .seconds(12)
    while !(library.profiles?.contains { $0.profile == alternate && $0.state == .installed }
      ?? false)
      && ContinuousClock.now < deadline
    {
      try await Task.sleep(for: .milliseconds(120))
    }

    await answers.send(.loadModels).finish()
    try require(answers.models?.activeProfile == primary, "The initial model is not active.")
    try require(
      library.profiles?.filter { $0.state == .installed }.map(\.profile).contains(alternate) == true
        && answers.models?.profiles.contains { $0.id == alternate } == true,
      "The alternate is missing from the local library.")
    let view = ModelLibraryView(
      store: library, answers: answers, inferenceDirectory: directory.appending(path: "inference"),
      connection: .ready, restartBlocked: false, restart: {})

    store.send(.destinationChanged(.answers))
    await answers.send(.loadRepositories).finish()
    await answers.send(.selectCode(.init(repositoryId: 41, branch: "main"))).finish()
    answers.send(.questionChanged("Where is paced_source_fixture defined?"))
    let readinessDeadline = ContinuousClock.now + .seconds(12)
    repeat {
      await answers.send(.readReadiness).finish()
      if answers.canAsk { break }
      try await Task.sleep(for: .milliseconds(120))
    } while ContinuousClock.now < readinessDeadline

    func verifyAnswer() async throws {
      try require(answers.canAsk, "Answers is unavailable after model selection.")
      await answers.send(.ask).finish()
      try require(
        answers.answer?.outcome == .answered && answers.answer?.model == alternate
          && answers.answer?.citations.contains { $0.quote.contains("fn paced_source_fixture") }
            == true,
        "The retained model did not produce a cited answer: \(answers.answerFeedback ?? "")")
    }
    try await captureView(
      view, name: "macos-model-01-before", output: output, size: NSSize(width: 820, height: 760),
      followUps: [
        {
          await answers.send(.selectModel(alternate)).finish()
          try require(answers.models?.activeProfile == alternate, "Model selection failed.")
          let deadline = ContinuousClock.now + .seconds(5)
          while ContinuousClock.now < deadline {
            if library.profiles?.contains(where: {
              $0.profile == primary && $0.state == .installed && $0.deletionBlock == nil
            }) == true {
              return "macos-model-02-switched"
            }
            try await Task.sleep(for: .milliseconds(120))
          }
          throw Failure("The library did not refresh the previous model’s removal policy.")
        },
        {
          try await verifyAnswer()
          let weights = try FileHandle(forWritingTo: primaryWeights)
          try weights.write(contentsOf: Data("fixture model boot failure".utf8))
          try weights.close()
          await answers.send(.selectModel(primary)).finish()
          try require(
            answers.modelFailureProfile == primary
              && answers.modelFeedback?.contains("could not") == true,
            "The failed activation did not report an error for the attempted profile.")
          try require(
            answers.models?.activeProfile == alternate, "Failed activation replaced the model.")
          return "macos-model-03-activation-failed"
        },
      ])
    try await verifyAnswer()
    try await capture("macos-model-04-answer-after-failure", store: store, output: output)
    print("The alternate model answered with a citation before and after failed activation.")
  }

  @MainActor
  static func verifyAnswerScope(
    store: StoreOf<Dashboard>, session: SessionClient, output: URL
  ) async throws {
    var github = try await session.authorizeGitHub("github_pat_fixture_primary", revision: 0)
    let fixtures: [(id: Int64, repo: String, branch: String, filter: String, index: Int)] = [
      (41, "alpha", "main", "ALPHA MAIN", 1),
      (42, "beta", "trunk", "TrUnK beta", 3),
    ]
    for (id, repo, branch, _, _) in fixtures {
      github = try await session.saveGitHub(
        .init(
          revision: github.revision, repository: "fixture/\(repo)", expectedId: id, branch: branch,
          intervalMinutes: 60,
          features: .init(currentCode: true, history: false, actions: false, codeGraph: false)))
    }

    let draft = "Where is paced_source_fixture defined?"
    store.send(.destinationChanged(.answers))
    store.send(.answers(.questionChanged(draft)))
    await store.send(.answers(.loadRepositories)).finish()
    await store.send(.answers(.loadModels)).finish()
    let answers = store.scope(state: \.answers, action: \.answers)
    for (id, repo, branch, filter, index) in fixtures {
      let options = AnswerScopeOptions(
        store: answers, selected: answers.codeSelection, query: .constant(filter), choose: { _ in })
      try require(
        !options.showsAll && options.matches.map(\.repository.id) == [id],
        "The scope filter did not return only fixture/\(repo) at \(branch).")
      try await captureView(
        options, name: "macos-scope-0\(index)-filter-\(repo)", output: output,
        size: NSSize(width: 360, height: 256))

      let scope = CodeSelection(repositoryId: id, branch: branch)
      await answers.send(.selectCode(scope)).finish()
      try require(answers.codeSelection == scope, "Answers did not select the filtered branch.")
      try require(answers.question == draft, "Changing repositories cleared the draft.")
      let deadline = ContinuousClock.now + .seconds(12)
      repeat {
        await answers.send(.readReadiness).finish()
        if answers.canAsk { break }
        try await Task.sleep(for: .milliseconds(150))
      } while ContinuousClock.now < deadline
      try require(
        answers.canAsk,
        "The selected branch did not become searchable. \(answers.branchReadiness?.message ?? "")")
      await answers.send(.ask).finish()
      try require(
        answers.answer?.outcome == .answered
          && answers.answer?.citations.first?.lineUrl?.contains("/fixture/\(repo)/blob/") == true,
        "The cited evidence did not come from fixture/\(repo). \(String(describing: answers.answer))"
      )
      try await capture("macos-scope-0\(index + 1)-\(repo)", store: store, output: output)
    }

    let unmatched = AnswerScopeOptions(
      store: answers, selected: answers.codeSelection, query: .constant("missing"), choose: { _ in }
    )
    try require(
      !unmatched.showsAll && unmatched.matches.isEmpty, "The search showed unrelated sources.")
    await answers.send(.selectCode(nil)).finish()
    try require(
      answers.codeSelection == nil && answers.question == draft, "All sources lost the draft.")
    print("Filtered two repositories, preserved the draft and verified citations on both scopes.")
  }

  @MainActor
  static func verifyLiveAnswerProgress(store: StoreOf<Dashboard>, output: URL) async throws {
    let question = "Hold the answer. Where is paced_source_fixture defined?"
    await store.send(.answers(.selectCode(.init(repositoryId: 41, branch: "main")))).finish()
    store.send(.answers(.questionChanged(question)))
    await store.send(.answers(.readReadiness)).finish()
    let request = store.send(.answers(.ask))
    guard let id = store.answers.activeAnswerID else {
      throw Failure("The slow question did not start.")
    }
    let deadline = ContinuousClock.now + .seconds(6)
    while store.answers.answerPhase != .generating && ContinuousClock.now < deadline {
      await store.send(.answers(.readProgress(id))).finish()
      try await Task.sleep(for: .milliseconds(120))
    }
    try require(
      store.answers.answerPhase == .generating, "Rust did not report generation in progress.")
    try await capture("macos-answer-generating", store: store, output: output)
    await store.send(.answers(.cancelAnswer)).finish()
    await request.finish()
    try require(
      store.answers.answerPhase == nil && store.answers.question == question
        && store.answers.answer == nil && store.answers.answerFeedback != nil,
      "Cancellation did not preserve the draft and clear activity.")
    try await capture("macos-answer-cancelled", store: store, output: output)
  }

  @MainActor
  static func verifyOrganizationSso(
    store: StoreOf<Dashboard>, session: SessionClient, fixture: URL, output: URL
  ) async throws {
    try Data().write(to: fixture.appending(path: "organization-access"))
    let authorization = fixture.appending(path: "organization-sso-authorized")
    try Data().write(to: authorization)
    let current = try await session.githubState()
    let classic = try await session.authorizeGitHub(
      "ghp_fixtureClassic", revision: current.revision)
    let configured = try await session.saveGitHub(
      .init(
        revision: classic.revision, repository: "fixture-org/private", expectedId: 43,
        branch: "main", intervalMinutes: 60,
        features: .init(currentCode: true, history: false, actions: false, codeGraph: false)))
    guard let repository = configured.repositories.first(where: { $0.repository.id == 43 }),
      repository.verified
    else { throw Failure("The organization fixture was never authorized.") }
    await store.send(.github(.manage)).finish()
    store.send(.github(.edit(repository)))
    try FileManager.default.removeItem(at: authorization)
    await store.send(.github(.verifyAccess)).finish()
    try require(
      store.github.snapshot?.credential == .connected
        && store.github.repositorySsoRequired
        && store.github.snapshot?.repositories.first(where: { $0.repository.id == 43 })?.verified
          == false,
      "The SSO error did not update repository access independently of the account.")
    if let draft = store.github.draft {
      try await captureView(
        GitHubOptionsSheet(
          store: store.scope(state: \.github, action: \.github), draft: draft, showTrace: { _ in }),
        name: "macos-github-sso", output: output, size: NSSize(width: 760, height: 720))
    } else {
      throw Failure("The SSO error closed the repository settings.")
    }
  }

  @MainActor
  static func waitForReadiness(_ message: String, store: StoreOf<Dashboard>) async throws {
    let deadline = ContinuousClock.now + .seconds(12)
    repeat {
      await store.send(.answers(.readReadiness)).finish()
      if store.answers.branchReadiness?.message == message { return }
      try await Task.sleep(for: .milliseconds(150))
    } while ContinuousClock.now < deadline
    throw Failure(
      "Expected \(message), received \(store.answers.branchReadiness?.message ?? "nothing").")
  }

  static func controlHub(_ action: String, environment: [String: String]) async throws {
    let port = environment["CTXFAB_TEST_HUGGING_FACE_PORT"]!
    var request = URLRequest(url: URL(string: "http://127.0.0.1:\(port)/__test/\(action)")!)
    request.httpMethod = "POST"
    request.httpBody = Data()
    let (_, response) = try await URLSession.shared.data(for: request)
    try require(
      (response as? HTTPURLResponse)?.statusCode == 204, "Fixture download control failed.")
  }

  static func require(_ condition: @autoclosure () -> Bool, _ failure: String) throws {
    guard condition() else { throw Failure(failure) }
  }

  @MainActor
  static func capture(_ name: String, store: StoreOf<Dashboard>, output: URL) async throws {
    try await captureView(
      AnswersView(
        store: store.scope(state: \.answers, action: \.answers),
        history: store.scope(state: \.answerHistory, action: \.answerHistory),
        connection: .ready, restart: {}, showModelLibrary: {}, showSetup: {}, showPipeline: {},
        resumeGitHub: { _ in }, showHistorySettings: {}, showTrace: { _ in }),
      name: name, output: output, size: NSSize(width: 860, height: 640))
  }

  @MainActor
  static func captureOverview(
    _ state: String, message: String?, showsBranch: Bool, store: StoreOf<Dashboard>, output: URL
  ) async throws {
    guard ProcessInfo.processInfo.environment["CTXFAB_OVERVIEW_SCENARIO"] != nil else { return }
    let draft = store.answers.question
    let scope = store.answers.codeSelection
    store.send(.destinationChanged(.overview))
    await store.send(.answers(.readOverviewReadiness)).finish()
    guard let readiness = store.answers.currentReadiness else {
      throw Failure("Overview could not read answer readiness.")
    }
    try require(
      readiness.message == message && readiness.canAsk == (message == nil),
      "Overview displayed the wrong readiness for \(state).")
    try require(
      readiness.searchableRepositories?.map(\.name) == (showsBranch ? ["fixture/alpha"] : []),
      "Overview did not receive the expected searchable branches.")
    for (width, size) in [(1120, "wide"), (480, "compact")] {
      try await captureView(
        OverviewView(store: store), name: "macos-overview-\(state)-\(size)",
        output: output, size: NSSize(width: width, height: 580))
    }
    await store.send(.resumeOverview).finish()
    try require(
      store.destination == .answers && store.answers.question == draft
        && store.answers.codeSelection == scope,
      "Overview did not preserve the Answers draft and scope.")
  }

  @MainActor
  static func captureView<V: View>(
    _ view: V, name: String, output: URL, size: NSSize,
    followUps: [() async throws -> String] = []
  ) async throws {
    let frame = NSRect(origin: .zero, size: size)
    let window = NSWindow(
      contentRect: frame, styleMask: .borderless, backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    window.appearance = NSAppearance(named: .darkAqua)
    let host = NSHostingView(
      rootView: view.environment(\.locale, Locale(identifier: "en"))
        .preferredColorScheme(.dark).frame(width: size.width, height: size.height)
        .background(Color(nsColor: .windowBackgroundColor)))
    window.contentView = host
    host.frame = frame
    func capture(_ name: String) async throws {
      host.layoutSubtreeIfNeeded()
      try await Task.sleep(for: .milliseconds(170))
      host.layoutSubtreeIfNeeded()
      guard let image = host.bitmapImageRepForCachingDisplay(in: frame) else {
        throw Failure("Could not render \(name).")
      }
      host.cacheDisplay(in: frame, to: image)
      guard let png = image.representation(using: .png, properties: [:]) else {
        throw Failure("Could not encode \(name).")
      }
      try png.write(to: output.appending(path: "\(name).png"))
    }
    try await capture(name)
    for followUp in followUps {
      try await capture(followUp())
    }
  }
}
