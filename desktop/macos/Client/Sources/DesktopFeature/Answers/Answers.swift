import ComposableArchitecture
import Foundation
import LocalAPI

@Reducer
public struct Answers {
  struct AnswerRequest: Equatable {
    let id: UUID
    let question: String
    var scope = Components.Schemas.AnswerHistoryScope()
    var repositoryName: String?
    var cancelling = false
    var phase: Components.Schemas.AnswerProgress.phasePayload = .preparing
    var purgedRepositories: Set<Int64> = []
    var keepsSessionQuestion = true
  }

  public struct SessionQuestion: Identifiable, Equatable, Sendable {
    public let id: String
    public let text: String
    public let traceID: String?
    public let scope: Components.Schemas.AnswerHistoryScope
    public let repositoryName: String?
    public let answer: Components.Schemas.LocalAnswer?
    public let feedback: String?
    public var outcome: Components.Schemas.LocalAnswer.outcomePayload? { answer?.outcome }
  }

  struct ModelRequest: Equatable {
    let id: UUID
    let profile: String?
  }

  @ObservableState
  public struct State: Equatable {
    public internal(set) var codeRepositories: [Components.Schemas.GitHubConfiguredRepository] = []
    public internal(set) var codeSelection: CodeSelection?
    public internal(set) var repositoryFeedback: String?
    public internal(set) var actionsRepositories: [Components.Schemas.GitHubConfiguredRepository] =
      []
    public internal(set) var actionsRepositoryId: Int64?
    public internal(set) var actionsSnapshot: Components.Schemas.GitHubActions?
    public internal(set) var actionsSelection: ActionsSelection?
    public internal(set) var actionsBusy = false
    public internal(set) var actionsFeedback: String?
    public internal(set) var historyRepositories: [Components.Schemas.GitHubConfiguredRepository] =
      []
    public internal(set) var historyRepositoryId: Int64?
    public internal(set) var historyLineage: Components.Schemas.GitHubHistory?
    public internal(set) var historySelection: HistorySelection?
    public internal(set) var historyBusy = false
    public internal(set) var historyFeedback: String?
    public internal(set) var question = ""
    public internal(set) var answer: Components.Schemas.LocalAnswer?
    public internal(set) var answerFeedback: String?
    public internal(set) var answerTraceID: String?
    public internal(set) var sessionQuestions: [SessionQuestion] = []
    public internal(set) var resume: Resume?
    var readiness: Components.Schemas.AnswerReadiness?
    var readinessScope: CodeSelection?
    public internal(set) var readinessUnavailable = false
    var sourceRefreshID: UUID?
    public internal(set) var sourceRefreshFeedback: String?
    public var sourceRefreshPending: Bool { sourceRefreshID != nil }

    public var currentReadiness: Components.Schemas.AnswerReadiness? {
      readinessScope == codeSelection ? readiness : nil
    }

    public var branchReadiness: Components.Schemas.AnswerReadiness? {
      guard historySelection == nil, actionsSelection == nil else { return nil }
      return currentReadiness
    }
    public internal(set) var models: Components.Schemas.GenerationModels?
    public internal(set) var modelFeedback: String?
    public internal(set) var modelFailureProfile: String?
    var answerRequest: AnswerRequest?
    var modelRequest: ModelRequest?
    var scopeNeedsSelection = false

    public var answerBusy: Bool { answerRequest != nil }
    public var activeAnswerID: UUID? { answerRequest?.id }
    public var answerPhase: Components.Schemas.AnswerProgress.phasePayload? { answerRequest?.phase }
    public var answerCancelling: Bool { answerRequest?.cancelling == true }
    public var loadingModel: String? { modelRequest?.profile }
    public var modelSwitching: Bool { loadingModel != nil }

    public var selectedCodeRepository: Components.Schemas.GitHubConfiguredRepository? {
      guard let codeSelection else { return nil }
      return codeRepositories.first(where: codeSelection.matches)
    }

    public var scopeUnavailable: Bool {
      scopeNeedsSelection || (codeSelection != nil && selectedCodeRepository == nil)
    }

    public var activeModel: Components.Schemas.GenerationProfile? {
      models?.profiles.first { $0.id == models?.activeProfile }
    }

    public var canAsk: Bool {
      !answerBusy && !historyBusy && !modelSwitching && !scopeUnavailable && activeModel != nil
        && branchReadiness?.canAsk != false
        && !question.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    mutating func discardSessionQuestions() {
      sessionQuestions.removeAll()
      answerRequest?.keepsSessionQuestion = false
      resume = nil
    }

    fileprivate mutating func remember(
      _ request: AnswerRequest, traceID: String?,
      answer: Components.Schemas.LocalAnswer?, feedback: String? = nil
    ) {
      guard request.keepsSessionQuestion, answer != nil || traceID != nil,
        request.question.unicodeScalars.count <= 512
      else { return }
      let id = traceID ?? request.id.uuidString
      sessionQuestions.removeAll { $0.id == id }
      sessionQuestions.insert(
        .init(
          id: id, text: request.question, traceID: traceID, scope: request.scope,
          repositoryName: request.repositoryName, answer: answer, feedback: feedback),
        at: 0)
      if sessionQuestions.count > 20 { sessionQuestions.removeLast() }
    }
  }

  public enum Action {
    case loadActions(Int64)
    case actionsLoaded(Int64, Components.Schemas.GitHubActionsState)
    case selectActionRun(Int64, Int)
    case clearActions
    case actionsFailed(Int64, String)
    case loadRepositories
    case repositoriesLoaded([Components.Schemas.GitHubConfiguredRepository])
    case repositoriesFailed(String)
    case selectCode(CodeSelection?)
    case repositoryDataPurged(Int64)
    case resume(ResumeAction)
    case refreshHistory(Int64)
    case historyLoaded(Int64, Components.Schemas.GitHubHistory)
    case prepareHistory(String)
    case historyPrepared(HistorySelection)
    case clearHistory
    case historyFailed(String)
    case questionChanged(String)
    case ask
    case answered(UUID, AnswerResponse)
    case answerFailed(UUID, String, traceID: String?)
    case readProgress(UUID)
    case progressReceived(UUID, Components.Schemas.AnswerProgress.phasePayload)
    case cancelAnswer
    case cancelFailed(UUID, String)
    case readReadiness
    case readOverviewReadiness
    case retrySource(CodeSelection)
    case sourceRefreshFinished(UUID, CodeSelection?, String?)
    case overviewReadinessFailed(CodeSelection?)
    case readinessLoaded(CodeSelection?, Components.Schemas.AnswerReadiness)
    case loadModels
    case selectModel(String)
    case modelsLoaded(UUID, Components.Schemas.GenerationModels)
    case modelControlFailed(UUID, String)
  }

  private enum Cancellation: Hashable {
    case models, repositories, history, actions, readiness, resume
  }

  private let client: AnswersClient
  @Dependency(\.uuid) private var uuid

  public init(client: AnswersClient) { self.client = client }

  public var body: some ReducerOf<Self> {
    Reduce { state, action in
      switch action {
      case .loadActions(let id):
        guard !state.actionsBusy, !state.historyBusy, !state.answerBusy else { return .none }
        state.actionsBusy = true
        state.actionsRepositoryId = id
        state.actionsSnapshot = nil
        state.actionsSelection = nil
        state.actionsFeedback = nil
        return .run { [client] send in
          do {
            let result = try await client.loadActions(id)
            try Task.checkCancellation()
            await send(.actionsLoaded(id, result))
          } catch {
            if !Task.isCancelled { await send(.actionsFailed(id, error.localizedDescription)) }
          }
        }
        .cancellable(id: Cancellation.actions, cancelInFlight: true)
      case .actionsLoaded(let id, let result):
        guard state.actionsRepositoryId == id else { return .none }
        state.actionsBusy = false
        if result.availability != .ready {
          state.actionsFeedback = "Enable Actions and verify read access in Connectors."
        } else if let snapshot = result.snapshot, snapshot.repositoryId == id,
          state.actionsRepositories.contains(where: {
            $0.repository.id == id && $0.branch == snapshot.branch
          })
        {
          state.actionsSnapshot = snapshot
        } else {
          state.actionsFeedback = "No Actions data for this branch. Refresh Actions in Connectors."
        }
        return .none
      case .selectActionRun(let id, let attempt):
        guard !state.answerBusy, !state.historyBusy, let snapshot = state.actionsSnapshot,
          snapshot.runs.contains(where: { $0.id == id && $0.attempt == attempt })
        else { return .none }
        state.historySelection = nil
        state.codeSelection = nil
        state.scopeNeedsSelection = false
        state.actionsSelection = .init(
          repositoryId: snapshot.repositoryId, branch: snapshot.branch, runId: id, attempt: attempt)
        return .none
      case .clearActions:
        state.actionsSelection = nil
        return .none
      case .actionsFailed(let id, let message):
        guard state.actionsRepositoryId == id else { return .none }
        state.actionsBusy = false
        state.actionsFeedback = message
        return .none
      case .loadRepositories:
        state.repositoryFeedback = nil
        return .run { [client] send in
          do {
            let repositories = try await client.loadRepositories()
            try Task.checkCancellation()
            await send(.repositoriesLoaded(repositories))
          } catch {
            if !Task.isCancelled { await send(.repositoriesFailed(error.localizedDescription)) }
          }
        }
        .cancellable(id: Cancellation.repositories, cancelInFlight: true)
      case .repositoriesLoaded(let repositories):
        state.repositoryFeedback = nil
        state.codeRepositories = repositories.filter { $0.features.currentCode }
        state.historyRepositories = repositories.filter { $0.features.history }
        state.actionsRepositories = repositories.filter { $0.features.actions }
        if let snapshot = state.actionsSnapshot,
          !state.actionsRepositories.contains(where: {
            $0.repository.id == snapshot.repositoryId && $0.branch == snapshot.branch
          })
        {
          state.actionsSelection = nil
          state.actionsSnapshot = nil
          state.actionsRepositoryId = nil
        }
        return .none
      case .repositoriesFailed(let message):
        state.repositoryFeedback = message
        return .none
      case .repositoryDataPurged(let id):
        return repositoryDataPurged(id, state: &state)
      case .resume(let action):
        return resume(action, state: &state)
      case .selectCode(let selection):
        guard !state.answerBusy, !state.historyBusy, !state.actionsBusy else { return .none }
        if let selection, !state.codeRepositories.contains(where: selection.matches) {
          return .none
        }
        guard
          state.scopeNeedsSelection || state.codeSelection != selection
            || state.historySelection != nil
            || state.actionsSelection != nil
        else { return .none }
        state.codeSelection = selection
        state.readiness = nil
        state.readinessUnavailable = false
        state.sourceRefreshFeedback = nil
        state.scopeNeedsSelection = false
        state.historySelection = nil
        state.actionsSelection = nil
        state.answer = nil
        state.answerFeedback = nil
        state.answerTraceID = nil
        return .none
      case .refreshHistory(let id):
        guard !state.historyBusy, !state.actionsBusy, !state.answerBusy else { return .none }
        state.historyBusy = true
        state.historyRepositoryId = id
        state.historyLineage = nil
        state.historySelection = nil
        state.historyFeedback = nil
        return .run { [client] send in
          do {
            let lineage = try await client.refreshHistory(id)
            try Task.checkCancellation()
            await send(.historyLoaded(id, lineage))
          } catch {
            if !Task.isCancelled { await send(.historyFailed(error.localizedDescription)) }
          }
        }
        .cancellable(id: Cancellation.history, cancelInFlight: true)
      case .historyLoaded(let id, let lineage):
        guard state.historyRepositoryId == id else { return .none }
        state.historyBusy = false
        state.historyLineage = lineage
        return .none
      case .prepareHistory(let child):
        guard !state.historyBusy, !state.actionsBusy, !state.answerBusy,
          let id = state.historyRepositoryId,
          let repository = state.historyRepositories.first(where: { $0.repository.id == id }),
          state.historyLineage?.commits.contains(where: { $0.id == child && !$0.parents.isEmpty })
            == true
        else { return .none }
        let selection = HistorySelection(repositoryId: id, branch: repository.branch, child: child)
        state.historyBusy = true
        state.historyFeedback = nil
        return .run { [client] send in
          do {
            try await client.materializeHistory(selection)
            try Task.checkCancellation()
            await send(.historyPrepared(selection))
          } catch {
            if !Task.isCancelled { await send(.historyFailed(error.localizedDescription)) }
          }
        }
        .cancellable(id: Cancellation.history, cancelInFlight: true)
      case .historyPrepared(let selection):
        guard state.historyBusy, state.historyRepositoryId == selection.repositoryId else {
          return .none
        }
        state.historyBusy = false
        state.historySelection = selection
        state.actionsSelection = nil
        state.codeSelection = nil
        state.scopeNeedsSelection = false
        return .none
      case .clearHistory:
        state.historySelection = nil
        return .none
      case .historyFailed(let message):
        state.historyBusy = false
        state.historyFeedback = message
        return .none
      case .questionChanged(let question):
        state.question = question
        return .none
      case .ask:
        return ask(&state)
      case .readProgress(let id):
        guard state.activeAnswerID == id else { return .none }
        return .run { [client] send in
          // An answer can finish between polls. Its original request delivers the result.
          if let progress = try? await client.readProgress(id) {
            await send(.progressReceived(id, progress.phase))
          }
        }
      case .progressReceived(let id, let phase):
        guard state.activeAnswerID == id else { return .none }
        state.answerRequest?.phase = phase
        return .none
      case .answered(let id, let response):
        guard let request = state.answerRequest, request.id == id else { return .none }
        state.answerRequest = nil
        if affected(response.answer, by: request.purgedRepositories) {
          clearPurgedAnswer(&state)
          return .none
        }
        state.answer = response.answer
        state.answerTraceID = response.traceID
        state.answerFeedback = nil
        state.remember(request, traceID: response.traceID, answer: response.answer)
        return .none
      case .answerFailed(let id, let message, let traceID):
        guard let request = state.answerRequest, request.id == id else { return .none }
        state.answerRequest = nil
        state.answerFeedback = message
        state.answerTraceID = traceID
        state.remember(request, traceID: traceID, answer: nil, feedback: message)
        return .none
      case .cancelAnswer:
        return cancelAnswer(&state)
      case .cancelFailed(let id, let message):
        guard state.answerRequest?.id == id, state.answerCancelling else { return .none }
        state.answerRequest?.cancelling = false
        state.answerFeedback = message
        return .none
      case .readReadiness, .readOverviewReadiness:
        let includeSources = if case .readOverviewReadiness = action { true } else { false }
        return .run { [client, selection = state.codeSelection] send in
          do {
            let readiness = try await client.readReadiness(selection, includeSources)
            try Task.checkCancellation()
            await send(.readinessLoaded(selection, readiness))
          } catch {
            if includeSources && !Task.isCancelled {
              await send(.overviewReadinessFailed(selection))
            }
          }
        }
        .cancellable(id: Cancellation.readiness, cancelInFlight: true)
      case .retrySource(let source):
        guard state.sourceRefreshID == nil,
          state.branchReadiness?.sourceFreshness?.sources.contains(where: {
            $0.repository.id == source.repositoryId && $0.repository.branch == source.branch
              && $0.canRetry
          }) == true
        else { return .none }
        let id = uuid()
        state.sourceRefreshID = id
        state.sourceRefreshFeedback = nil
        return .run { [client, scope = state.codeSelection] send in
          do {
            try await client.refreshSource(source.repositoryId)
            await send(.sourceRefreshFinished(id, scope, nil))
          } catch {
            await send(.sourceRefreshFinished(id, scope, error.localizedDescription))
          }
        }
      case .sourceRefreshFinished(let id, let scope, let feedback):
        guard state.sourceRefreshID == id else { return .none }
        state.sourceRefreshID = nil
        if state.codeSelection == scope { state.sourceRefreshFeedback = feedback }
        return .send(.readReadiness)
      case .overviewReadinessFailed(let scope):
        guard state.codeSelection == scope else { return .none }
        state.readiness = nil
        state.readinessUnavailable = true
        return .none
      case .readinessLoaded(let scope, let readiness):
        guard state.codeSelection == scope else { return .none }
        state.readinessUnavailable = false
        state.readinessScope = scope
        state.readiness = readiness
        if readiness.searchableRepositories == nil && readiness.action == nil
          && state.activeModel == nil
          && state.models?.profiles.isEmpty != false && state.modelRequest == nil
        {
          return .send(.loadModels)
        }
        return .none
      case .loadModels:
        guard !state.modelSwitching else { return .none }
        return requestModels(&state, profile: nil, operation: client.loadModels)
      case .selectModel(let profile):
        guard !state.answerBusy, !state.modelSwitching, state.models?.activeProfile != profile
        else { return .none }
        state.answerFeedback = nil
        return requestModels(&state, profile: profile) { [client] in
          try await client.selectModel(profile)
        }
      case .modelsLoaded(let id, let models):
        guard state.modelRequest?.id == id else { return .none }
        let selected = state.modelRequest?.profile != nil
        state.modelRequest = nil
        state.models = models
        return selected ? .send(.readReadiness) : .none
      case .modelControlFailed(let id, let message):
        guard state.modelRequest?.id == id else { return .none }
        state.modelFailureProfile = state.modelRequest?.profile
        state.modelRequest = nil
        state.modelFeedback = message
        return .none
      }
    }
  }

  private func repositoryDataPurged(_ id: Int64, state: inout State) -> EffectOf<Self> {
    state.answerRequest?.purgedRepositories.insert(id)
    state.discardSessionQuestions()
    if let answer = state.answer, affected(answer, by: [id]) { clearPurgedAnswer(&state) }

    if state.historySelection?.repositoryId == id {
      state.historySelection = nil
      state.scopeNeedsSelection = true
    }
    if state.actionsSelection?.repositoryId == id {
      state.actionsSelection = nil
      state.scopeNeedsSelection = true
    }

    var effects: [EffectOf<Self>] = []
    if state.historyRepositoryId == id {
      state.historyRepositoryId = nil
      state.historyLineage = nil
      state.historyBusy = false
      state.historyFeedback = nil
      effects.append(.cancel(id: Cancellation.history))
    }
    if state.actionsRepositoryId == id {
      state.actionsRepositoryId = nil
      state.actionsSnapshot = nil
      state.actionsBusy = false
      state.actionsFeedback = nil
      effects.append(.cancel(id: Cancellation.actions))
    }
    return .merge(effects)
  }

  private func affected(_ answer: Components.Schemas.LocalAnswer, by ids: Set<Int64>) -> Bool {
    guard !ids.isEmpty else { return false }
    if answer.evidenceReview != nil { return true }
    guard answer.outcome == .answered else { return false }
    return answer.evidenceRepositoryIds?.contains(where: ids.contains) ?? true
  }

  private func clearPurgedAnswer(_ state: inout State) {
    state.answer = nil
    state.answerTraceID = nil
    state.answerFeedback = "Local repository data used by this answer was deleted."
  }

  private func ask(_ state: inout State) -> EffectOf<Self> {
    guard state.canAsk else { return .none }
    let id = uuid()
    let scope = Components.Schemas.AnswerHistoryScope(
      repositoryId: state.actionsSelection?.repositoryId ?? state.historySelection?.repositoryId
        ?? state.codeSelection?.repositoryId,
      branch: state.actionsSelection?.branch ?? state.historySelection?.branch
        ?? state.codeSelection?.branch,
      historyCommit: state.historySelection?.child,
      actionsRunId: state.actionsSelection?.runId,
      actionsRunAttempt: state.actionsSelection?.attempt)
    let repository =
      (state.codeRepositories + state.historyRepositories + state.actionsRepositories)
      .first { $0.repository.id == scope.repositoryId }?.repository.fullName
    state.answerRequest = .init(
      id: id, question: state.question, scope: scope, repositoryName: repository)
    state.answer = nil
    state.answerFeedback = nil
    state.answerTraceID = nil
    return .run {
      [
        client, question = state.question, history = state.historySelection,
        actions = state.actionsSelection, code = state.codeSelection
      ] send in
      do {
        let response: AnswerResponse
        if let actions {
          response = try await client.askActions(question, id, actions)
        } else if let history {
          response = try await client.askHistory(question, id, history)
        } else if let code {
          response = try await client.askCode(question, id, code)
        } else {
          response = try await client.ask(question, id)
        }
        await send(.answered(id, response))
      } catch {
        await send(
          .answerFailed(
            id, error.localizedDescription, traceID: (error as? AnswerRejection)?.traceID))
      }
    }
  }

  private func resume(_ action: ResumeAction, state: inout State) -> EffectOf<Self> {
    switch action {
    case .prepare(let question, let scope):
      guard !state.answerBusy, !state.historyBusy, !state.actionsBusy else { return .none }
      return checkResume(question, scope: scope, approvedDraft: nil, state: &state)
    case .chooseSource(let source):
      guard let resume = state.resume, case .chooseSource(let alternatives) = resume.phase,
        source.map({ chosen in
          alternatives.contains { $0.id == chosen.repositoryId && $0.branch == chosen.branch }
        }) != false
      else { return .none }
      return checkResume(
        resume.question, scope: .init(repositoryId: source?.repositoryId, branch: source?.branch),
        approvedDraft: nil, state: &state)
    case .replaceDraft:
      guard let resume = state.resume, resume.phase == .confirm else { return .none }
      return checkResume(
        resume.question, scope: resume.scope, approvedDraft: state.question, state: &state)
    case .cancel:
      state.resume = nil
      return .cancel(id: Cancellation.resume)
    case .failed(let id, let message):
      guard state.resume?.id == id else { return .none }
      state.resume?.phase = .failed(message)
      return .none
    case .resolved(let id, let resolved):
      return applyResume(id, resolved: resolved, state: &state)
    }
  }

  private func applyResume(
    _ id: UUID, resolved: Components.Schemas.AnswerHistoryResumeScope, state: inout State
  ) -> EffectOf<Self> {
    guard let resume = state.resume, resume.id == id, !state.answerBusy,
      !state.historyBusy, !state.actionsBusy
    else { return .none }
    guard resolved.available else {
      state.resume?.phase = .chooseSource(resolved.alternatives)
      return .none
    }
    if !state.question.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
      state.question != resume.question, state.question != resume.approvedDraft
    {
      state.resume?.phase = .confirm
      return .none
    }
    state.question = resume.question
    state.codeSelection = nil
    state.historySelection = nil
    state.actionsSelection = nil
    state.actionsSnapshot = nil
    if let repository = resolved.repository {
      if let child = resume.scope.historyCommit {
        state.historySelection = .init(
          repositoryId: repository.id, branch: repository.branch, child: child)
      } else if let run = resume.scope.actionsRunId, let attempt = resume.scope.actionsRunAttempt {
        state.actionsSelection = .init(
          repositoryId: repository.id, branch: repository.branch, runId: run, attempt: attempt)
      } else {
        state.codeSelection = .init(repositoryId: repository.id, branch: repository.branch)
      }
    }
    state.scopeNeedsSelection = false
    state.readiness = nil
    state.readinessUnavailable = false
    state.sourceRefreshFeedback = nil
    state.answer = nil
    state.answerFeedback = nil
    state.answerTraceID = nil
    state.resume?.phase = .applied
    return .merge(.send(.loadRepositories), .send(.readReadiness))
  }

  private func checkResume(
    _ question: String, scope: Components.Schemas.AnswerHistoryScope, approvedDraft: String?,
    state: inout State
  ) -> EffectOf<Self> {
    let id = uuid()
    state.resume = .init(
      id: id, question: question, scope: scope, approvedDraft: approvedDraft, phase: .checking)
    return .run { [client] send in
      do {
        let resolved = try await client.resolveHistoryScope(scope)
        try Task.checkCancellation()
        await send(.resume(.resolved(id, resolved)))
      } catch {
        if !Task.isCancelled { await send(.resume(.failed(id, error.localizedDescription))) }
      }
    }
    .cancellable(id: Cancellation.resume, cancelInFlight: true)
  }

  private func cancelAnswer(_ state: inout State) -> EffectOf<Self> {
    guard let id = state.answerRequest?.id, !state.answerCancelling else { return .none }
    state.answerRequest?.cancelling = true
    state.answerFeedback = nil
    return .run { [client] send in
      do {
        try await client.cancel(id)
      } catch {
        await send(.cancelFailed(id, error.localizedDescription))
      }
    }
  }

  private func requestModels(
    _ state: inout State, profile: String?, operation: @escaping AnswersClient.LoadModels
  ) -> EffectOf<Self> {
    let id = uuid()
    state.modelRequest = .init(id: id, profile: profile)
    state.modelFeedback = nil
    state.modelFailureProfile = nil
    return .run { send in
      do {
        let models = try await operation()
        try Task.checkCancellation()
        await send(.modelsLoaded(id, models))
      } catch {
        if !Task.isCancelled { await send(.modelControlFailed(id, error.localizedDescription)) }
      }
    }
    .cancellable(id: Cancellation.models, cancelInFlight: true)
  }
}
