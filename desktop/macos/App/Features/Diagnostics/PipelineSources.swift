import ComposableArchitecture
import DesktopFeature
import Foundation
import LocalAPI

@Reducer
struct PipelineSources {
  typealias Repository = Components.Schemas.GitHubConfiguredRepository
  typealias Reference = Components.Schemas.BenchmarkReference
  typealias Corpus = Components.Schemas.BenchmarkCorpus
  typealias Snapshot = Components.Schemas.GitHubActions
  typealias Download = Components.Schemas.BenchmarkActionDownload

  enum Origin: Hashable, Sendable { case connected, recorded, downloaded }

  enum Selection: Hashable, Sendable {
    case all
    case repository(Int64)
    case reference(Reference)
    case workflow(PipelineWorkflow, origin: Origin)
    case temporary
  }

  struct Preferences: Codable, Sendable {
    var workflows: Set<String> = []
    var recordedWorkflows: Set<String>?
    var downloadedWorkflows: Set<String>?
    var loadedCaptures: Bool?
    var importedQuestions: PipelineBenchmark.Reference?
  }

  enum Transfer: Sendable {
    case load(PipelineBenchmark.Reference)
    case unload(PipelineBenchmark.Reference)
    case download(PipelineBenchmark.Reference)
    case connected(Repository)
    case bundled

    var reference: Reference? {
      switch self {
      case .load(let reference), .unload(let reference), .download(let reference): reference.source
      case .connected, .bundled: nil
      }
    }

    var label: String? {
      switch self {
      case .load(let reference), .unload(let reference): reference.title
      case .download(let reference): reference.repository
      case .connected(let repository): repository.repository.fullName
      case .bundled: nil
      }
    }

    func execute(_ session: SessionClient) async throws -> Update {
      switch self {
      case .load(let reference):
        return .loaded(reference.source, try await session.loadBenchmarkCorpus(reference.source))
      case .unload(let reference):
        try await session.unloadBenchmarkCorpus(reference.source)
        return .unloaded(reference.source)
      case .download(let reference):
        return .downloaded(try await session.downloadBenchmarkActions(reference.source))
      case .connected(let repository):
        return .connected(try await Self.snapshot(repository, session: session, refresh: true))
      case .bundled:
        return .bundled(try await session.recordedBenchmarkActions(), persist: true)
      }
    }

    static func snapshot(_ repository: Repository, session: SessionClient, refresh: Bool)
      async throws -> Snapshot?
    {
      let id = repository.repository.id
      let state = try await session.gitHubActions(id: id)
      if let snapshot = state.snapshot, snapshot.branch == repository.branch,
        !refresh || !snapshot.runs.isEmpty
      {
        return snapshot
      }
      guard refresh else { return nil }
      let snapshot = try await session.refreshGitHubActions(id: id).snapshot
      guard let snapshot, snapshot.branch == repository.branch, !snapshot.runs.isEmpty
      else { return nil }
      return snapshot
    }
  }

  enum Update: Sendable {
    case loaded(Reference, Corpus)
    case unloaded(Reference)
    case downloaded(Download)
    case bundled([Snapshot], persist: Bool)
    case connected(Snapshot?)
  }

  struct Batch {
    let started: Date
    let total: Int
    var index: Int = 0
    var name: String?
    var completed = 0
    var failures: [String] = []
    var withoutRuns: [String] = []
  }

  struct Report {
    let started: Date
    let ended: Date
    let total: Int
    let completed: Int
  }

  @ObservableState
  struct State {
    var scope: Selection = .all
    var repositories: [Repository] = []
    var loadedCorpora: [Reference: Corpus] = [:]
    var savedCorpora: [Reference: Corpus] = [:]
    var workflows = PipelineWorkflowSources()
    var recordedWorkflows = PipelineWorkflowSources()
    var downloadedWorkflows = PipelineWorkflowSources()
    var actionDownloads: [Reference: Download] = [:]
    var recordedSnapshots: [Snapshot] = []
    var documents: [PipelineBenchmark.Document] = []
    var customQuestions: [PipelineBenchmark.Question] = []
    var importedReference: PipelineBenchmark.Reference?
    var importedSuiteID: UUID?
    var preferences = Preferences()

    var restoring = true
    var loading = false
    var pendingReference: Reference?
    var batch: Batch?
    var report: Report?
    var withoutRuns: [String] = []
    var managerFeedback: String?
    var importFeedback: String?
    var setupFeedback: String?

    var selectedRepository: Repository? {
      guard case .repository(let id) = scope else { return nil }
      return repositories.first { $0.repository.id == id }
    }

    var referenceCorpus: PipelineBenchmark.Reference? {
      guard case .reference(let reference) = scope else { return nil }
      return managedReferences.first { $0.source == reference }
    }

    var readyReference: Corpus? {
      referenceCorpus.flatMap { loadedCorpora[$0.source] }
    }

    var selectedWorkflow: PipelineWorkflow? {
      if case .workflow(let workflow, _) = scope { return workflow }
      return nil
    }

    var workflowOrigin: Origin? {
      if case .workflow(_, let origin) = scope { return origin }
      return nil
    }

    var actionRepositories: [Repository] { repositories.filter { $0.features.actions } }

    func workflowSources(_ origin: Origin) -> PipelineWorkflowSources {
      switch origin {
      case .connected: workflows
      case .recorded: recordedWorkflows
      case .downloaded: downloadedWorkflows
      }
    }

    func inspection(for query: String, mode: PipelineInspection.Retrieval)
      -> PipelineInspection?
    {
      guard !query.isEmpty, query.unicodeScalars.count <= 512, !loading, !restoring
      else { return nil }
      switch scope {
      case .all:
        return .init(query: query, destination: .connected(nil))
      case .repository:
        guard let selectedRepository else { return nil }
        return .init(
          query: query, destination: .connected(selectedRepository), repository: selectedRepository)
      case .temporary:
        return documents.isEmpty
          ? .init(query: query, destination: .connected(nil))
          : .init(query: query, destination: .documents(documents), files: documents)
      case .reference(let reference):
        guard let corpus = loadedCorpora[reference] else { return nil }
        return .init(query: query, destination: .reference(reference, mode), corpus: corpus)
      case .workflow(let workflow, let origin):
        guard workflowSources(origin).isActive(workflow) else { return nil }
        let destination: PipelineInspection.Destination =
          origin == .connected
          ? .connectedWorkflow(workflow)
          : .replay(
            .init(
              repository: workflow.repository, runId: workflow.runID, attempt: workflow.attempt,
              downloaded: origin == .downloaded))
        return .init(query: query, destination: destination, workflow: workflow)
      }
    }
  }

  enum Action {
    case open(Repository?)
    case restoredCorpora([Corpus])
    case restoredDownloads([Download])
    case restoredRepositories([Repository], PipelineWorkflowSources)
    case restoreEnded
    case restoreFailed(String, corpus: Bool)
    case select(Selection)
    case workflowChanged(PipelineWorkflow, Origin, Bool)
    case transfer([Transfer], batch: Bool)
    case transferStep(Int, Transfer)
    case transferUpdated(Update)
    case transferFailed(Transfer, String)
    case transferEnded(Date)
    case corpusUnavailable(Reference)
    case importFiles([URL], suite: Bool)
    case importFailed(String)
    case addDocument(PipelineBenchmark.Document)
    case clearDocuments
    case clearImportFeedback
  }

  let connect: @Sendable () async throws -> SessionClient
  let preferencesKey: String
  @Dependency(\.date.now) var now
  @Dependency(\.uuid) var uuid

  var body: some ReducerOf<Self> {
    Reduce { state, action in
      switch action {
      case .open(let repository):
        state.restoring = true
        state.loading = false
        state.scope = repository.map { .repository($0.repository.id) } ?? .all
        state.repositories = repository.map { [$0] } ?? []
        state.documents = []
        state.importedSuiteID = nil
        state.importFeedback = nil
        state.managerFeedback = nil
        state.setupFeedback = nil
        state.report = nil
        state.withoutRuns = []
        state.preferences =
          UserDefaults.standard.data(forKey: preferencesKey)
          .flatMap { try? JSONDecoder().decode(Preferences.self, from: $0) } ?? Preferences()
        state.importedReference = state.preferences.importedQuestions
        state.customQuestions = state.importedReference?.questions ?? []
        let preferences = state.preferences
        return .run { send in
          do {
            let session = try await connect()
            async let corpora: Void = restoreCorpora(session, send: send)
            async let actions: Void = restoreActions(session, preferences: preferences, send: send)
            await restoreRepositories(session, chosen: preferences.workflows, send: send)
            _ = await (corpora, actions)
          } catch {
            await send(.restoreFailed(error.localizedDescription, corpus: false))
          }
          await send(.restoreEnded)
        }
      case .restoredCorpora(let saved):
        state.savedCorpora = Dictionary(
          uniqueKeysWithValues: saved.map {
            (.init(repository: $0.repository, revision: $0.revision), $0)
          })
        state.loadedCorpora = state.savedCorpora.filter { $0.value.active == true }
      case .restoredDownloads(let downloads):
        state.actionDownloads = Dictionary(
          uniqueKeysWithValues: downloads.map { ($0.reference, $0) })
        rebuildDownloads(&state)
      case .restoredRepositories(let repositories, let workflows):
        state.repositories = repositories
        state.workflows = workflows
        if case .repository = state.scope, state.selectedRepository == nil { state.scope = .all }
      case .restoreEnded:
        state.restoring = false
      case .restoreFailed(let message, let corpus):
        if corpus {
          state.savedCorpora = [:]
          state.loadedCorpora = [:]
          state.importFeedback = message
        } else {
          state.setupFeedback = message
        }
      case .select(let selection):
        state.scope = selection
      case .workflowChanged(let workflow, let origin, let enabled):
        updateWorkflow(&state, workflow: workflow, origin: origin, enabled: enabled)
        persist(state.preferences)
      case .transfer(let transfers, let batch):
        guard !state.restoring, !state.loading, !transfers.isEmpty else { return .none }
        state.loading = true
        state.pendingReference = transfers.first?.reference
        state.importFeedback = nil
        state.managerFeedback = nil
        state.withoutRuns = []
        if batch {
          state.report = nil
          state.batch = .init(started: now, total: transfers.count)
        }
        return .run { send in
          do {
            let session = try await connect()
            for (index, transfer) in transfers.enumerated() {
              await send(.transferStep(index + 1, transfer))
              do {
                await send(.transferUpdated(try await transfer.execute(session)))
              } catch {
                await send(.transferFailed(transfer, error.localizedDescription))
              }
            }
          } catch {
            if let first = transfers.first {
              await send(.transferFailed(first, error.localizedDescription))
            }
          }
          await send(.transferEnded(now))
        }
      case .transferStep(let index, let transfer):
        state.pendingReference = transfer.reference
        state.batch?.index = index
        state.batch?.name = transfer.label
      case .transferUpdated(let update):
        apply(&state, update)
      case .transferFailed(let transfer, let message):
        if state.batch != nil {
          state.batch?.failures.append(transfer.label.map { "\($0) · \(message)" } ?? message)
        } else {
          if case .unload = transfer {
            state.managerFeedback = message
          } else {
            state.importFeedback = message
          }
        }
      case .transferEnded(let ended):
        if let batch = state.batch {
          state.report = .init(
            started: batch.started, ended: ended, total: batch.total, completed: batch.completed)
          state.managerFeedback =
            batch.failures.isEmpty ? nil : batch.failures.joined(separator: "\n")
          state.withoutRuns = batch.withoutRuns
        }
        state.batch = nil
        state.loading = false
        state.pendingReference = nil
      case .corpusUnavailable(let reference):
        state.loadedCorpora.removeValue(forKey: reference)
      case .importFiles(let urls, let suite):
        importFiles(&state, urls: urls, suite: suite)
      case .importFailed(let message):
        state.importFeedback = message
      case .addDocument(let document):
        do { try addDocuments(&state, [document]) } catch {
          state.importFeedback = error.localizedDescription
        }
      case .clearDocuments:
        state.documents = []
        if state.scope == .temporary { state.scope = .all }
      case .clearImportFeedback:
        state.importFeedback = nil
      }
      return .none
    }
  }

  private func apply(_ state: inout State, _ update: Update) {
    switch update {
    case .loaded(let reference, let corpus):
      state.loadedCorpora[reference] = corpus
      state.savedCorpora[reference] = corpus
    case .unloaded(let reference):
      state.loadedCorpora.removeValue(forKey: reference)
    case .downloaded(let download):
      let previous = Set(state.downloadedWorkflows.all.map(\.id))
      state.actionDownloads[download.reference] = download
      rebuildDownloads(&state, previous: previous)
      persist(state.preferences)
    case .bundled(let snapshots, let save):
      var workflows = PipelineWorkflowSources()
      workflows.loadAll(snapshots)
      workflows.restoreSelection(
        state.preferences.recordedWorkflows ?? Set(workflows.all.map(\.id)))
      state.recordedWorkflows = workflows
      state.recordedSnapshots = snapshots
      if save {
        state.preferences.loadedCaptures = true
        persist(state.preferences)
      }
    case .connected(let snapshot):
      guard let snapshot else {
        if let name = state.batch?.name { state.batch?.withoutRuns.append(name) }
        return
      }
      state.workflows.load(snapshot)
      state.workflows.restoreSelection(state.preferences.workflows)
    }
    state.batch?.completed += 1
  }

  private func updateWorkflow(
    _ state: inout State, workflow: PipelineWorkflow, origin: Origin, enabled: Bool
  ) {
    switch origin {
    case .recorded:
      state.recordedWorkflows.setActive(enabled, for: workflow)
      state.preferences.recordedWorkflows = Set(state.recordedWorkflows.active.map(\.id))
    case .downloaded:
      state.downloadedWorkflows.setActive(enabled, for: workflow)
      state.preferences.downloadedWorkflows = Set(state.downloadedWorkflows.active.map(\.id))
    case .connected:
      state.workflows.setActive(enabled, for: workflow)
      if enabled {
        state.preferences.workflows.insert(workflow.id)
      } else {
        state.preferences.workflows.remove(workflow.id)
      }
    }
  }

  private func rebuildDownloads(_ state: inout State, previous: Set<String>? = nil) {
    var workflows = PipelineWorkflowSources()
    workflows.loadAll(state.actionDownloads.values.flatMap(\.snapshots))
    let all = Set(workflows.all.map(\.id))
    var active = state.preferences.downloadedWorkflows ?? all
    if let previous {
      active.formUnion(all.subtracting(previous))
      state.preferences.downloadedWorkflows = active
    }
    workflows.restoreSelection(active)
    state.downloadedWorkflows = workflows
  }

  private func restoreCorpora(_ session: SessionClient, send: Send<Action>) async {
    do { await send(.restoredCorpora(try await session.listBenchmarkCorpora())) } catch {
      await send(.restoreFailed(error.localizedDescription, corpus: true))
    }
  }

  private func restoreActions(
    _ session: SessionClient, preferences: Preferences, send: Send<Action>
  ) async {
    do { await send(.restoredDownloads(try await session.benchmarkActionDownloads())) } catch {
      await send(.restoreFailed(error.localizedDescription, corpus: false))
    }
    if preferences.loadedCaptures == true || preferences.recordedWorkflows != nil {
      do {
        await send(
          .transferUpdated(.bundled(try await session.recordedBenchmarkActions(), persist: false)))
      } catch { await send(.restoreFailed(error.localizedDescription, corpus: false)) }
    }
  }

  private func restoreRepositories(
    _ session: SessionClient, chosen: Set<String>, send: Send<Action>
  ) async {
    do {
      let repositories = try await session.githubState().repositories
      var workflows = PipelineWorkflowSources()
      for repository in repositories where repository.features.actions {
        do {
          if let snapshot = try await Transfer.snapshot(
            repository, session: session, refresh: false)
          {
            workflows.load(snapshot)
          }
        } catch {
          await send(
            .restoreFailed(
              "\(repository.repository.fullName) · \(error.localizedDescription)", corpus: false))
        }
      }
      workflows.restoreSelection(chosen)
      await send(.restoredRepositories(repositories, workflows))
    } catch {
      await send(.restoreFailed(error.localizedDescription, corpus: false))
    }
  }

  private func importFiles(_ state: inout State, urls: [URL], suite: Bool) {
    do {
      if suite, let url = urls.first {
        let input = try PipelineBenchmark.load(url)
        state.importedReference = input.reference.map {
          .init(
            title: $0.repository, repository: $0.repository, revision: $0.revision, suite: nil,
            questions: input.questions)
        }
        if let files = input.documents {
          state.documents = files
          state.scope = .temporary
        }
        state.customQuestions = input.questions
        if let reference = state.importedReference {
          state.preferences.importedQuestions = reference
          persist(state.preferences)
        }
        state.importedSuiteID = uuid()
      } else if !urls.isEmpty {
        try addDocuments(&state, PipelineBenchmark.files(urls))
      }
      state.importFeedback = nil
    } catch {
      state.importFeedback = error.localizedDescription
    }
  }

  private func addDocuments(_ state: inout State, _ documents: [PipelineBenchmark.Document]) throws
  {
    let combined = state.documents + documents
    try PipelineBenchmark.validate(combined)
    state.documents = combined
    state.scope = .temporary
    state.importFeedback = nil
  }

  private func persist(_ preferences: Preferences) {
    if let data = try? JSONEncoder().encode(preferences) {
      UserDefaults.standard.set(data, forKey: preferencesKey)
    }
  }
}
