import ComposableArchitecture
import Foundation
import LocalAPI

@Reducer
struct PipelineExecution {
  typealias Reference = PipelineInspection.Reference
  typealias Retrieval = PipelineInspection.Retrieval
  typealias Progress = Components.Schemas.RetrievalProgress

  struct BenchmarkResult: Identifiable, Sendable {
    let id: Int
    let question: PipelineBenchmarkQuestion
    var response: AnswerResponse?
    var error: String?
  }

  struct Job: Sendable {
    let query: String
    let destination: PipelineInspection.Destination
    var row: BenchmarkResult?
  }

  struct Run: Sendable {
    enum Phase: Sendable {
      case connecting
      case preparing(Cursor)
      case answering(UUID)
      case stoppingConnection
      case stoppingPreparation(Cursor)
      case waitingForPreparationCancellation(Cursor)
      case stoppingAnswer(UUID)

      var progress: Progress? {
        switch self {
        case .preparing(let cursor), .stoppingPreparation(let cursor),
          .waitingForPreparationCancellation(let cursor):
          cursor.progress
        default: nil
        }
      }
    }

    struct Cursor: Sendable {
      var id: String?
      var progress: Progress?
    }

    let id: UUID
    let suite: PipelineBenchmarkSuite?
    var jobs: ArraySlice<Job>
    var session: SessionClient?
    var phase: Phase = .connecting
    var cancellationError: String?
  }

  private enum PreparationRequest: Sendable {
    case start(Reference)
    case read(String)
    case cancel(String)
  }

  struct Failure: Error, Sendable {
    let message: String
    let corpusMissing: Bool
    let embeddingUnavailable: Bool

    init(_ preparation: Components.Schemas.BenchmarkPreparation) {
      message =
        preparation.problem?.message ?? String(localized: "Invalid response from the backend")
      corpusMissing = false
      embeddingUnavailable = preparation.canUseBm25
    }

    init(_ error: any Error) {
      message = error.localizedDescription
      corpusMissing = (error as? AnswerRejection)?.problemCode == "benchmark_corpus_not_loaded"
      embeddingUnavailable = PipelineBenchmark.embeddingUnavailable(error)
    }
  }

  @ObservableState
  struct State {
    var inspection: PipelineInspection?
    var response: AnswerResponse?
    var feedback: String?
    var hybridUnavailable = false
    var inspectionMode: Retrieval = .hybrid
    var benchmarkMode: Retrieval = .hybrid
    var rows: [BenchmarkResult] = []
    var resultSuiteID: String?
    var batch: Set<Int> = []
    var benchmarkFeedback: String?
    var benchmarkHybridUnavailable = false
    var run: Run?

    var inspecting: Bool { run != nil && !benchmarkRunning }
    var benchmarkRunning: Bool { run?.suite != nil }
    var indexProgress: Progress? { run?.phase.progress }
    var currentBenchmarkRow: Int? {
      switch run?.phase {
      case .answering, .stoppingAnswer: run?.jobs.first?.row?.id
      default: nil
      }
    }
    var stopping: Bool {
      switch run?.phase {
      case .stoppingConnection, .stoppingPreparation, .waitingForPreparationCancellation,
        .stoppingAnswer:
        true
      default: false
      }
    }
  }

  enum Action {
    case resetInspection
    case resetBenchmark
    case inspectionModeChanged(Retrieval)
    case benchmarkModeChanged(Retrieval)
    case inspect(PipelineInspection)
    case showResult(PipelineInspection, AnswerResponse)
    case runBenchmark(PipelineBenchmarkSuite, only: Int?)
    case stop
    case connected(UUID, Result<SessionClient, Failure>)
    case prepared(UUID, Result<Components.Schemas.BenchmarkPreparation, Failure>)
    case preparationCancelFailed(UUID, String, String)
    case answered(UUID, UUID, Result<AnswerResponse, Failure>)
    case answerCancellation(UUID, UUID, String?)
    case releaseCorpus(Reference)
  }

  let connect: @Sendable () async throws -> SessionClient
  @Dependency(\.uuid) var uuid

  var body: some ReducerOf<Self> {
    Reduce { state, action in
      switch action {
      case .resetInspection:
        state.response = nil
        state.feedback = nil
        state.hybridUnavailable = false
      case .resetBenchmark:
        guard !state.benchmarkRunning else { return .none }
        state.rows = []
        state.resultSuiteID = nil
        state.batch = []
        state.benchmarkFeedback = nil
        state.benchmarkHybridUnavailable = false
      case .inspectionModeChanged(let mode):
        guard state.run == nil else { return .none }
        state.inspectionMode = mode
      case .benchmarkModeChanged(let mode):
        guard state.run == nil else { return .none }
        state.benchmarkMode = mode
      case .inspect(let input):
        guard state.run == nil else { return .none }
        state.inspection = input
        state.response = nil
        state.feedback = nil
        state.hybridUnavailable = false
        return begin(&state, jobs: [.init(query: input.query, destination: input.destination)])
      case .showResult(let input, let response):
        guard state.run == nil else { return .none }
        state.inspection = input
        state.response = response
        state.feedback = nil
        state.hybridUnavailable = false
      case .runBenchmark(let suite, let only):
        guard state.run == nil, suite.ready else { return .none }
        let jobs = suite.questions.enumerated().compactMap { index, question -> Job? in
          guard question.available, only == nil || only == index,
            let destination = suite.destination(for: question, mode: state.benchmarkMode)
          else { return nil }
          return .init(
            query: question.query, destination: destination,
            row: .init(id: index, question: question))
        }
        guard !jobs.isEmpty else { return .none }
        if state.resultSuiteID != suite.id { state.rows = [] }
        state.resultSuiteID = suite.id
        let batch = Set(jobs.compactMap { $0.row?.id })
        state.batch = batch
        state.rows.removeAll { batch.contains($0.id) }
        state.benchmarkFeedback = nil
        state.benchmarkHybridUnavailable = false
        return begin(&state, jobs: jobs, suite: suite)
      case .connected(let id, let outcome):
        guard state.run?.id == id, let run = state.run else { return .none }
        if case .stoppingConnection = run.phase { return finish(&state, stopped: true) }
        guard case .connecting = run.phase else { return .none }
        switch outcome {
        case .success(let session):
          state.run?.session = session
          if let reference = run.jobs.first?.destination.hybridReference {
            state.run?.phase = .preparing(.init())
            return requestPreparation(.start(reference), session: session, runID: id)
          }
          return answerNext(&state)
        case .failure(let error):
          return fail(&state, error)
        }
      case .prepared(let id, let outcome):
        guard let run = state.run, run.id == id, let session = run.session else { return .none }
        let previous: Run.Cursor
        switch run.phase {
        case .preparing(let cursor), .stoppingPreparation(let cursor),
          .waitingForPreparationCancellation(let cursor):
          previous = cursor
        default: return .none
        }
        switch outcome {
        case .success(let preparation):
          guard previous.id == nil || previous.id == preparation.id else {
            return fail(&state, Failure(URLError(.badServerResponse)))
          }
          let cursor = Run.Cursor(
            id: preparation.id, progress: preparation.progress ?? previous.progress)
          switch preparation.state {
          case .ready:
            return state.stopping ? finish(&state, stopped: true) : answerNext(&state)
          case .failed:
            return fail(&state, Failure(preparation))
          case .cancelled:
            return finish(&state, stopped: true)
          case .cancelling:
            state.run?.phase = .waitingForPreparationCancellation(cursor)
          case .preparing:
            if case .stoppingPreparation = run.phase {
              state.run?.phase = .stoppingPreparation(cursor)
              return requestPreparation(.cancel(preparation.id), session: session, runID: id)
            }
            state.run?.phase = .preparing(cursor)
          }
          return requestPreparation(.read(preparation.id), session: session, runID: id)
        case .failure(let error):
          return fail(&state, error)
        }
      case .preparationCancelFailed(let id, let preparationID, let message):
        guard let run = state.run, run.id == id, let session = run.session,
          case .stoppingPreparation(let cursor) = run.phase, cursor.id == preparationID
        else { return .none }
        state.run?.phase = .preparing(cursor)
        state.run?.cancellationError = message
        return requestPreparation(.read(preparationID), session: session, runID: id)
      case .answered(let id, let requestID, let outcome):
        guard let run = state.run, run.id == id, let job = run.jobs.first else { return .none }
        switch run.phase {
        case .answering(let active) where active == requestID:
          break
        case .stoppingAnswer(let active) where active == requestID:
          if case .success(let response) = outcome {
            if var row = job.row {
              row.response = response
              state.rows.append(row)
            } else {
              state.response = response
            }
          }
          return finish(&state, stopped: true)
        default:
          return .none
        }
        if var row = job.row {
          switch outcome {
          case .success(let response): row.response = response
          case .failure(let error): row.error = error.message
          }
          state.rows.append(row)
          state.run?.jobs.removeFirst()
          return answerNext(&state)
        }
        switch outcome {
        case .success(let response):
          state.response = response
          return finish(&state)
        case .failure(let error):
          return fail(&state, error)
        }
      case .stop:
        guard let run = state.run else { return .none }
        state.run?.cancellationError = nil
        switch run.phase {
        case .connecting:
          state.run?.phase = .stoppingConnection
        case .preparing(let cursor):
          state.run?.phase = .stoppingPreparation(cursor)
        case .answering(let requestID):
          guard let session = run.session else { return .none }
          state.run?.phase = .stoppingAnswer(requestID)
          return .run { send in
            do {
              try await session.cancelAnswer(requestID)
              await send(.answerCancellation(run.id, requestID, nil))
            } catch {
              await send(.answerCancellation(run.id, requestID, error.localizedDescription))
            }
          }
        default:
          break
        }
      case .answerCancellation(let id, let requestID, let message):
        guard let run = state.run, run.id == id, case .stoppingAnswer(let active) = run.phase,
          active == requestID
        else { return .none }
        guard let message else { return finish(&state, stopped: true) }
        state.run?.phase = .answering(requestID)
        state.run?.cancellationError = message
      case .releaseCorpus:
        break
      }
      return .none
    }
  }

  private func begin(
    _ state: inout State, jobs: [Job], suite: PipelineBenchmarkSuite? = nil
  ) -> Effect<Action> {
    let id = uuid()
    state.run = .init(id: id, suite: suite, jobs: jobs[...])
    return .run { send in
      do { await send(.connected(id, .success(try await connect()))) } catch {
        await send(.connected(id, .failure(Failure(error))))
      }
    }
  }

  private func requestPreparation(
    _ request: PreparationRequest, session: SessionClient, runID: UUID
  ) -> Effect<Action> {
    .run { send in
      do {
        let value: Components.Schemas.BenchmarkPreparation
        switch request {
        case .start(let reference):
          value = try await session.startBenchmarkPreparation(reference)
        case .read(let id):
          try await Task.sleep(for: .milliseconds(250))
          value = try await session.readBenchmarkPreparation(id)
        case .cancel(let id):
          value = try await session.cancelBenchmarkPreparation(id)
        }
        await send(.prepared(runID, .success(value)))
      } catch {
        if case .cancel(let id) = request {
          await send(.preparationCancelFailed(runID, id, error.localizedDescription))
        } else {
          await send(.prepared(runID, .failure(Failure(error))))
        }
      }
    }
  }

  private func answerNext(_ state: inout State) -> Effect<Action> {
    guard let run = state.run, let session = run.session, let job = run.jobs.first
    else { return finish(&state) }
    let requestID = uuid()
    state.run?.phase = .answering(requestID)
    return .run { send in
      do {
        let response = try await job.destination.ask(job.query, id: requestID, session: session)
        await send(.answered(run.id, requestID, .success(response)))
      } catch { await send(.answered(run.id, requestID, .failure(Failure(error)))) }
    }
  }

  private func finish(_ state: inout State, stopped: Bool = false) -> Effect<Action> {
    if stopped {
      if state.benchmarkRunning {
        state.benchmarkFeedback = String(localized: "Benchmark stopped.")
      } else if state.response == nil {
        state.feedback = String(localized: "Request stopped.")
      }
    }
    state.run = nil
    return .none
  }

  private func fail(_ state: inout State, _ error: Failure) -> Effect<Action> {
    let destination = state.run?.jobs.first?.destination
    let hybridUnavailable = destination?.hybridReference != nil && error.embeddingUnavailable
    let missing = error.corpusMissing ? destination?.reference : nil
    if state.benchmarkRunning {
      state.benchmarkFeedback = error.message
      state.benchmarkHybridUnavailable = hybridUnavailable
    } else {
      state.feedback = error.message
      state.hybridUnavailable = hybridUnavailable
    }
    _ = finish(&state)
    return missing.map { .send(.releaseCorpus($0)) } ?? .none
  }
}

extension PipelineInspection.Destination {
  fileprivate func ask(_ query: String, id: UUID, session: SessionClient) async throws
    -> AnswerResponse
  {
    switch self {
    case .connected(let repository):
      try await session.askWithTrace(
        query, id: id, repositoryId: repository?.repository.id,
        branch: repository?.branch, inspectPipeline: true)
    case .connectedWorkflow(let workflow):
      try await session.askWithTrace(
        query, id: id, repositoryId: workflow.repositoryID, branch: workflow.branch,
        actionsRunId: workflow.runID, actionsRunAttempt: workflow.attempt, inspectPipeline: true)
    case .reference(let reference, let retrieval):
      try await session.askBenchmark(query, id: id, reference: reference, retrieval: retrieval)
    case .documents(let documents):
      try await session.askBenchmark(query, id: id, documents: documents)
    case .replay(let action):
      try await session.askBenchmark(query, id: id, action: action)
    }
  }
}
