import ComposableArchitecture
import DesktopFeature
import LocalAPI
import SwiftUI

struct AnswersView: View {
  private struct ObservationScope: Equatable {
    let connected: Bool
    let branch: CodeSelection?
  }

  @Environment(\.locale) private var locale
  private enum HistoryDestination {
    case settings
    case trace(String)
  }

  let store: StoreOf<Answers>
  let history: StoreOf<AnswerHistory>
  @State private var showsHistory = false
  @State private var pendingHistoryDestination: HistoryDestination?
  let connection: Dashboard.Connection
  let restart: () -> Void
  let showModelLibrary: () -> Void
  let showSetup: () -> Void
  let showPipeline: () -> Void
  let resumeGitHub: (Components.Schemas.AnswerReadiness) -> Void
  let showHistorySettings: () -> Void
  let showTrace: (String) -> Void

  var body: some View {
    WorkspacePage(fillsViewport: true) {
      HStack {
        WorkspaceHeading(title: "Answers")
        Spacer()
        Button("Inspect Pipeline…", systemImage: "scope", action: showPipeline)
          .disabled(connection != .ready || store.answerBusy || store.modelSwitching)
          .accessibilityIdentifier("open-answer-pipeline")
        Button("History…", systemImage: "clock.arrow.circlepath") { showsHistory = true }
          .disabled(connection != .ready)
          .accessibilityIdentifier("answer-history")
      }
      VStack(alignment: .leading, spacing: 4) {
        AnswerScopePicker(store: store, backendReady: connection == .ready)
        if connection == .ready, let freshness = store.branchReadiness?.sourceFreshness,
          !freshness.sources.isEmpty
        {
          AnswerSourceFreshnessView(
            freshness: freshness, isScoped: store.codeSelection != nil,
            retryPending: store.sourceRefreshPending, feedback: store.sourceRefreshFeedback,
            showRepositorySettings: inlineSyncRecovery.map { readiness in
              { resumeGitHub(readiness) }
            }
          ) { repository in
            store.send(.retrySource(.init(repositoryId: repository.id, branch: repository.branch)))
          }
        }
      }
      AnswerComposer(
        store: store, connection: connection, restart: restart, showModelLibrary: showModelLibrary)
      if connection == .ready {
        if let readiness = store.branchReadiness, !readiness.canAsk, inlineSyncRecovery == nil {
          AnswerReadinessCard(readiness: readiness, showsRepository: store.codeSelection == nil) {
            switch readiness.action {
            case .chooseModel: showSetup()
            case .manageModels: showModelLibrary()
            case .chooseSources where store.codeSelection != nil: store.send(.selectCode(nil))
            default: resumeGitHub(readiness)
            }
          }
        } else if store.branchReadiness == nil, store.models != nil, store.activeModel == nil {
          HStack {
            Label("Set up a local model to start asking questions.", systemImage: "sparkles")
            Spacer()
            Button("Choose a Model…", action: showSetup)
              .buttonStyle(.borderedProminent)
              .accessibilityIdentifier("set-up-answers")
          }
          .padding(12)
          .background(.quaternary, in: .rect(cornerRadius: 8))
        }
      }
      if let message = store.answerFeedback {
        HStack(spacing: 8) {
          Image(systemName: "info.circle").accessibilityHidden(true)
          Text(locale.localizedKey(message)).accessibilityIdentifier("answer-feedback")
          Spacer()
          if let id = store.answerTraceID { traceButton(id) }
        }
        .foregroundStyle(.secondary)
      }
      if store.answerBusy {
        LoadingStateView(progressTitle)
          .frame(maxWidth: .infinity, maxHeight: .infinity)
          .accessibilityIdentifier("answer-generation-progress")
      } else if let answer = store.answer {
        AnswerResult(
          answer: answer, viewTrace: store.answerTraceID.map { id in { showTrace(id) } })
      } else if !store.answerBusy && store.answerFeedback == nil
        && store.models?.activeProfile != nil && store.branchReadiness?.canAsk != false
      {
        ContentUnavailableView(
          "Ask about your corpus",
          systemImage: "text.bubble",
          description: Text("Answers appear here with citations from your local sources.")
        )
        .frame(maxWidth: .infinity, maxHeight: .infinity)
      }
    }
    .sheet(
      isPresented: $showsHistory,
      onDismiss: {
        let destination = pendingHistoryDestination
        pendingHistoryDestination = nil
        switch destination {
        case .settings: showHistorySettings()
        case .trace(let id): showTrace(id)
        case nil: break
        }
      }
    ) {
      AnswerHistoryView(
        store: history, answers: store,
        showSettings: {
          pendingHistoryDestination = .settings
          showsHistory = false
        }
      ) { id in
        pendingHistoryDestination = .trace(id)
        showsHistory = false
      }
    }
    .task(id: ObservationScope(connected: connection == .ready, branch: store.codeSelection)) {
      guard connection == .ready else { return }
      while !Task.isCancelled {
        await store.send(.readReadiness).finish()
        do {
          let readiness = store.branchReadiness
          let isUpdating = (readiness?.sourceFreshness?.updating ?? 0) > 0
          try await Task.sleep(for: .seconds(readiness?.canAsk == true && !isUpdating ? 5 : 2))
        } catch { return }
      }
    }
    .task(id: connection == .ready) {
      if connection == .ready {
        await store.send(.loadModels).finish()
      }
    }
    .task(id: store.activeAnswerID) {
      guard let id = store.activeAnswerID else { return }
      while !Task.isCancelled {
        await store.send(.readProgress(id)).finish()
        do { try await Task.sleep(for: .milliseconds(350)) } catch { return }
      }
    }
  }

  private var inlineSyncRecovery: Components.Schemas.AnswerReadiness? {
    guard let readiness = store.branchReadiness, readiness.waiting,
      readiness.action == .openRepository, readiness.sourceFreshness?.sources.count == 1
    else { return nil }
    return readiness
  }

  private var progressTitle: LocalizedStringKey {
    if store.answerCancelling { return "Cancelling the answer…" }
    switch store.answerPhase {
    case .searching: return "Searching local sources…"
    case .generating: return "Generating a local answer…"
    case .verifying: return "Verifying citations…"
    default: return "Preparing the answer…"
    }
  }

  private func traceButton(_ id: String) -> some View {
    Button("View Trace", systemImage: "waveform.path") { showTrace(id) }
      .accessibilityIdentifier("view-answer-trace")
  }
}

struct AnswerReadinessCard: View {
  @Environment(\.locale) private var locale
  let readiness: Components.Schemas.AnswerReadiness
  let showsRepository: Bool
  let resume: () -> Void

  private var button: LocalizedStringKey {
    switch readiness.action {
    case .connectGitHub: "Connect to GitHub…"
    case .addRepository: "Add Repository…"
    case .chooseModel: "Choose a Model…"
    case .manageModels: "Manage Models…"
    case .openRepository: "Repository Settings…"
    case .chooseSources: "Choose Source…"
    case nil: "View Details"
    }
  }

  private var symbol: String {
    switch readiness.action {
    case .connectGitHub: "link"
    case .chooseModel, .manageModels: "sparkles"
    default: "arrow.triangle.branch"
    }
  }

  var body: some View {
    HStack(spacing: 12) {
      Group {
        if readiness.waiting && readiness.downloadProgress == nil {
          ProgressView().controlSize(.small)
        } else {
          Image(systemName: symbol).foregroundStyle(.secondary)
        }
      }
      .frame(width: 20)
      .accessibilityHidden(true)
      VStack(alignment: .leading, spacing: 4) {
        if let message = readiness.message {
          Text(locale.localizedKey(message)).font(.headline)
        }
        if showsRepository, let repository = readiness.repository {
          Text(verbatim: "\(repository.name) · \(repository.branch)")
            .foregroundStyle(.secondary)
        }
        if let detail = readiness.detail {
          Text(locale.localizedKey(detail)).foregroundStyle(.secondary)
        }
        if let files = readiness.filesStaged, files > 0 {
          Text("Files collected: \(files)").foregroundStyle(.secondary)
        }
        if let progress = readiness.downloadProgress {
          ProgressView(value: progress)
            .accessibilityLabel("Download progress")
        }
      }
      .frame(maxWidth: .infinity, alignment: .leading)
      if readiness.action != nil {
        Button(button, action: resume)
          .buttonStyle(.borderedProminent)
          .accessibilityIdentifier(
            readiness.action == .chooseModel ? "set-up-answers" : "resume-answer")
      }
    }
    .padding(12)
    .background(.quaternary, in: .rect(cornerRadius: 8))
    .accessibilityIdentifier("answer-readiness")
  }
}
