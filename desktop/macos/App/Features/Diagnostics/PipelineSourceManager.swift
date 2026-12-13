import ComposableArchitecture
import DesktopFeature
import LocalAPI
import SwiftUI
import UniformTypeIdentifiers

struct PipelineSourceManager: View {
  private typealias Repository = Components.Schemas.GitHubConfiguredRepository
  private typealias WorkflowOrigin = PipelineSources.Origin
  private typealias CorpusScope = PipelineSources.Selection

  private enum BenchmarkImport { case files, suite }
  enum Tab: String {
    case scope, corpora, publicActions, connectedActions, recordedActions

    var title: LocalizedStringKey {
      switch self {
      case .scope: "Search in"
      case .corpora: "Benchmark Corpora"
      case .publicActions: "Public Actions for Benchmark Corpora"
      case .connectedActions: "Connected Repositories"
      case .recordedActions: "Bundled Runs"
      }
    }
  }

  let sources: StoreOf<PipelineSources>
  let execution: StoreOf<PipelineExecution>
  let referenceCorpus: PipelineBenchmark.Reference?
  let inspectorSize: CGSize
  let selectScope: (PipelineSources.Selection) -> Void
  @Binding var sourceManagerTab: Tab

  @Environment(\.dismiss) private var dismiss
  @Environment(\.locale) private var locale
  @State private var showsDocumentEditor = false
  @State private var showsCorpusImporter = false
  @State private var importKind: BenchmarkImport = .files

  var body: some View {
    VStack(alignment: .leading, spacing: 0) {
      HStack {
        Text("Manage Sources").font(.title2.weight(.semibold))
        Spacer()
        Button("Done") { dismiss() }.keyboardShortcut(.cancelAction)
          .disabled(sources.loading)
          .accessibilityIdentifier("pipeline-manage-sources-done")
      }
      .padding(.horizontal, 18).padding(.vertical, 13)
      Divider()
      NavigationSplitView {
        sourceManagerNavigation
          .navigationSplitViewColumnWidth(min: 180, ideal: 205, max: 225)
      } detail: {
        VStack(alignment: .leading, spacing: 0) {
          HStack(spacing: 12) {
            Text(sourceManagerTab.title).font(.headline).lineLimit(2)
              .accessibilityAddTraits(.isHeader)
            Spacer()
            sourceManagerAction
              .fixedSize()
          }
          .padding(.horizontal, 18)
          .frame(height: 52)
          .disabled(sources.loading)
          Divider()
          sourceManagerContent
        }
      }
      .navigationSplitViewStyle(.balanced)
      .toolbar(removing: .sidebarToggle)
      Divider()
      sourceManagerStatus
        .padding(.horizontal, 18).padding(.vertical, 10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .frame(height: 44)
    }
    .frame(width: min(920, inspectorSize.width), height: min(620, inspectorSize.height))
    .interactiveDismissDisabled(sources.loading)
    .sheet(isPresented: $showsDocumentEditor) {
      BenchmarkDocumentEditor { document in
        sources.send(.addDocument(document))
        return sources.importFeedback
      }
    }
    .fileImporter(
      isPresented: $showsCorpusImporter,
      allowedContentTypes: importKind == .files ? [.data] : [.json],
      allowsMultipleSelection: importKind == .files
    ) { result in
      switch result {
      case .success(let urls): sources.send(.importFiles(urls, suite: importKind == .suite))
      case .failure(let error): sources.send(.importFailed(error.localizedDescription))
      }
    }
  }

  private func openCorpusImporter(_ kind: BenchmarkImport) {
    importKind = kind
    showsCorpusImporter = true
  }

  private var sourceManagerContent: some View {
    ZStack {
      sourceManagerPane
        .disabled(sources.loading)
      if sources.loading
        && (sources.batch == nil && sources.pendingReference == nil
          || sourceManagerTab == .recordedActions && sources.recordedSnapshots.isEmpty)
      {
        ProgressView().padding(16).background(.regularMaterial, in: .rect(cornerRadius: 8))
      }
    }
    .frame(maxWidth: .infinity, maxHeight: .infinity)
  }

  @ViewBuilder private var sourceManagerPane: some View {
    switch sourceManagerTab {
    case .scope, .corpora:
      ScrollView {
        VStack(alignment: .leading, spacing: 12) {
          if sourceManagerTab == .scope {
            sourceChoices
          } else {
            benchmarkCorpusDownloads
          }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(18)
      }
      .accessibilityIdentifier(
        sourceManagerTab == .scope ? "pipeline-source-list" : "pipeline-source-manager-content")
    case .connectedActions where sources.actionRepositories.isEmpty:
      ContentUnavailableView {
        Label("Connected Repositories", systemImage: "link")
      } description: {
        Text("Enable GitHub Actions for a connected repository to load its runs.")
      }
    case .recordedActions where sources.recordedSnapshots.isEmpty:
      ContentUnavailableView {
        Label("Bundled Runs", systemImage: "archivebox")
      } description: {
        Text("Replay benchmark runs using data included with the app.")
      }
      .opacity(sources.loading ? 0 : 1)
      .accessibilityHidden(sources.loading)
    default:
      let origin: WorkflowOrigin =
        sourceManagerTab == .connectedActions
        ? .connected
        : sourceManagerTab == .publicActions ? .downloaded : .recorded
      PipelineWorkflowTable(
        repositories: workflowRepositories(origin),
        emptyMessage: "No workflow runs have been collected.",
        activity: { workflowActivation($0, origin: origin) }
      )
      .id(sourceManagerTab)
    }
  }

  private var sourceManagerNavigation: some View {
    List(
      selection: Binding<Tab?>(
        get: { sourceManagerTab },
        set: { if let tab = $0 { sourceManagerTab = tab } })
    ) {
      sourceManagerLink(.scope, icon: "magnifyingglass")
      sourceManagerLink(.corpora, icon: "tray.full")
      Section("GitHub Actions") {
        sourceManagerLink(.publicActions, icon: "arrow.down.circle")
        sourceManagerLink(.connectedActions, icon: "link")
        sourceManagerLink(.recordedActions, icon: "archivebox")
      }
    }
    .listStyle(.sidebar)
    .disabled(sources.loading)
    .accessibilityIdentifier("pipeline-source-manager-tab")
  }

  private func sourceManagerLink(_ tab: Tab, icon: String) -> some View {
    Label(tab == .publicActions ? "Public Downloads" : tab.title, systemImage: icon)
      .lineLimit(2)
      .tag(tab)
      .accessibilityIdentifier(
        tab == .recordedActions ? "pipeline-bundled-actions" : "pipeline-source-tab-\(tab.rawValue)"
      )
  }

  @ViewBuilder private var sourceManagerAction: some View {
    switch sourceManagerTab {
    case .scope:
      HStack {
        if let reference = referenceCorpus {
          referenceActivity(reference.source)
          referenceStatus(reference)
          benchmarkModePicker
        }
        addCorpusMenu
      }
    case .corpora:
      let pending = sources.managedReferences.filter { sources.loadedCorpora[$0.source] == nil }
      let needsDownload = pending.contains { sources.savedCorpora[$0.source] == nil }
      Button(needsDownload ? "Download & Activate All" : "Activate All") {
        importBatch(references: pending, actionRepositories: [])
      }
      .disabled(pending.isEmpty)
    case .publicActions:
      Button("Download All Actions") {
        importBatch(
          references: [], actionRepositories: [], benchmarkActions: sources.managedReferences)
      }
      .disabled(sources.managedReferences.isEmpty)
      .accessibilityIdentifier("pipeline-download-all-actions")
    case .connectedActions:
      Button("Refresh") {
        importBatch(references: [], actionRepositories: sources.actionRepositories)
      }
      .disabled(sources.actionRepositories.isEmpty)
      .accessibilityIdentifier("pipeline-load-workflow-runs")
    case .recordedActions:
      if sources.recordedSnapshots.isEmpty {
        Button("Load Bundled Runs") {
          importBatch(references: [], actionRepositories: [], loadCaptures: true)
        }
        .accessibilityIdentifier("pipeline-load-bundled-actions")
      }
    }
  }

  private var benchmarkCorpusDownloads: some View {
    PipelineGroup("Benchmark Corpora", tint: .indigo) {
      ForEach(sources.managedReferences, id: \.source) { reference in
        if reference.source != sources.managedReferences.first?.source { Divider() }
        benchmarkCorpusRow(reference)
      }
    }
  }

  @ViewBuilder private var sourceManagerStatus: some View {
    if let batch = sources.batch {
      TimelineView(.periodic(from: batch.started, by: 1)) { context in
        HStack {
          ProgressView().controlSize(.small)
          Text(
            verbatim: batch.name.map { "\(batch.index)/\(batch.total) · \($0)" }
              ?? locale.localized("Connecting…")
          ).lineLimit(1)
          Spacer()
          Text(verbatim: elapsed(from: batch.started, to: context.date)).monospacedDigit()
        }
      }
    } else if let message = sourceManagerMessage {
      Label(message, systemImage: "exclamationmark.circle")
        .foregroundStyle(.orange).lineLimit(1).help(message)
        .accessibilityIdentifier("benchmark-import-feedback")
    } else if sourceManagerTab == .recordedActions && !sources.recordedSnapshots.isEmpty {
      Text("Replay benchmark runs using data included with the app.").foregroundStyle(.secondary)
    } else if let report = sources.report {
      Text(
        "Imported \(report.completed) of \(report.total) sources · \(elapsed(from: report.started, to: report.ended))"
      )
      .foregroundStyle(.secondary)
    } else if sourceManagerTab == .corpora {
      Text("Downloaded corpora stay on this Mac when deactivated.").foregroundStyle(.secondary)
    } else if sourceManagerTab == .connectedActions {
      Text("Active attempts are available in Search in.").foregroundStyle(.secondary)
    }
  }

  private var sourceManagerMessage: String? {
    let errors =
      [sources.managerFeedback].compactMap { $0 }
      + sources.withoutRuns.map {
        "\($0) · \(locale.localized("No workflow runs have been collected."))"
      }
    return errors.isEmpty
      ? sources.importFeedback ?? sources.setupFeedback : errors.joined(separator: "\n")
  }

  private func corpusIdentity(_ reference: PipelineBenchmark.Reference) -> some View {
    VStack(alignment: .leading, spacing: 4) {
      Text(verbatim: reference.repository).font(.body.weight(.medium))
      Text(verbatim: String(reference.revision.prefix(12)))
        .font(.caption.monospaced()).foregroundStyle(.secondary)
    }
    .padding(.vertical, 3)
  }

  private func referenceActivity(_ source: Components.Schemas.BenchmarkReference) -> some View {
    sourceActivity(sources.pendingReference == source)
  }

  private func sourceActivity(_ pending: Bool) -> some View {
    Color.clear.frame(width: 18, height: 18)
      .overlay {
        if pending { ProgressView().controlSize(.small) }
      }
  }

  private func benchmarkCorpusRow(_ reference: PipelineBenchmark.Reference) -> some View {
    HStack {
      corpusIdentity(reference)
      Spacer()
      referenceActivity(reference.source)
      Group {
        if sources.savedCorpora[reference.source] == nil {
          Button("Download") { loadReference(reference) }
        } else {
          Toggle(
            reference.repository,
            isOn: Binding(
              get: { sources.loadedCorpora[reference.source] != nil },
              set: { enabled in
                if enabled { loadReference(reference) } else { unloadReference(reference) }
              }
            )
          )
          .toggleStyle(.switch)
          .labelsHidden()
          .accessibilityIdentifier(
            "pipeline-active-corpus-\(reference.repository)-\(reference.revision)")
        }
      }
      .frame(width: 116, alignment: .trailing)
    }
    .frame(minHeight: 38)
  }

  private func workflowRepositories(_ origin: WorkflowOrigin) -> [PipelineWorkflowTable.Repository]
  {
    switch origin {
    case .connected:
      sources.actionRepositories.map { item in
        .init(
          id: String(item.repository.id), name: item.repository.fullName,
          runs: sources.workflows.runs(for: item.repository.id) ?? [], action: "Refresh",
          refresh: { importBatch(references: [], actionRepositories: [item]) })
      }
    case .downloaded:
      sources.managedReferences.map { reference in
        let download = sources.actionDownloads[reference.source]
        let runs = (download?.snapshots ?? []).flatMap { snapshot in
          (sources.downloadedWorkflows.runs(for: snapshot.repositoryId) ?? []).filter {
            $0.commit == reference.revision && $0.branch == snapshot.branch
          }
        }
        return .init(
          id: "\(reference.repository)-\(reference.revision)", name: reference.repository,
          revision: String(reference.revision.prefix(12)), runs: runs,
          action: download == nil ? "Download" : "Refresh",
          refresh: {
            importBatch(references: [], actionRepositories: [], benchmarkActions: [reference])
          })
      }
    case .recorded:
      sources.recordedSnapshots.map { snapshot in
        .init(
          id: String(snapshot.repositoryId), name: snapshot.repository,
          runs: sources.recordedWorkflows.runs(for: snapshot.repositoryId) ?? [])
      }
    }
  }

  @ViewBuilder private var sourceChoices: some View {
    sourceRow(.all, title: locale.localized("All Connected Sources"))
    if !sources.documents.isEmpty {
      sourceRow(.temporary, title: locale.localized("Temporary files"))
    }
    PipelineGroup("Benchmark Corpora", tint: .indigo) {
      ForEach(sources.managedReferences, id: \.source) { reference in
        sourceRow(
          .reference(reference.source),
          title: "\(reference.repository) · \(reference.revision.prefix(8))",
          downloadable: sources.savedCorpora[reference.source] == nil
        )
        .accessibilityIdentifier("benchmark-corpus-\(reference.repository)-\(reference.revision)")
      }
    }
    let currentRepositories = sources.repositories.filter { $0.features.currentCode }
    if !currentRepositories.isEmpty {
      PipelineGroup("Repositories", tint: .indigo) {
        ForEach(currentRepositories, id: \.repository.id) { item in
          sourceRow(
            .repository(item.repository.id), title: "\(item.repository.fullName) · \(item.branch)")
        }
      }
    }
    if !sources.workflows.active.isEmpty {
      PipelineGroup("GitHub Actions", tint: .indigo) {
        ForEach(sources.workflows.active) { workflow in
          sourceRow(
            .workflow(workflow, origin: .connected),
            title: "\(workflow.repository) · \(workflow.name)",
            detail: locale.localized("Run \(workflow.runID) · Attempt \(workflow.attempt)")
          )
          .accessibilityIdentifier("pipeline-workflow-source-\(workflow.id)")
        }
      }
    }
  }

  private func sourceRow(
    _ next: CorpusScope, title: String, detail: String? = nil, downloadable: Bool = false
  ) -> some View {
    let selected = sources.state.scope == next
    return Button {
      selectScope(next)
    } label: {
      HStack(spacing: 10) {
        VStack(alignment: .leading, spacing: 3) {
          Text(verbatim: title).lineLimit(1).truncationMode(.middle)
          if let detail {
            Text(verbatim: detail).font(.caption.monospaced()).foregroundStyle(.secondary)
          }
        }
        Spacer(minLength: 8)
        ZStack {
          if selected {
            Image(systemName: "checkmark").foregroundStyle(Color.accentColor)
          } else if downloadable {
            Image(systemName: "arrow.down.circle").foregroundStyle(.secondary)
          }
        }
        .frame(width: 16)
        .accessibilityHidden(true)
      }
      .padding(.horizontal, 9)
      .frame(minHeight: 31)
      .background(
        selected ? Color.accentColor.opacity(0.12) : .clear, in: .rect(cornerRadius: 5)
      )
      .contentShape(Rectangle())
    }
    .buttonStyle(.plain)
    .accessibilityAddTraits(selected ? [.isSelected] : [])
    .help(detail.map { "\(title)\n\($0)" } ?? title)
  }

  private var addCorpusMenu: some View {
    Menu {
      Button("Add Files…", systemImage: "doc.badge.plus") {
        openCorpusImporter(.files)
      }
      Button("Paste Text…", systemImage: "clipboard") {
        showsDocumentEditor = true
      }
      .accessibilityIdentifier("benchmark-add-text")
      Button("Import Question Set (JSON)…", systemImage: "square.and.arrow.down") {
        openCorpusImporter(.suite)
      }
      .accessibilityIdentifier("benchmark-import")
      if !sources.documents.isEmpty {
        Divider()
        Button("Clear Temporary Corpus", role: .destructive) {
          sources.send(.clearDocuments)
        }
      }
    } label: {
      Label("Add", systemImage: "plus")
    }
    .fixedSize()
    .accessibilityIdentifier("answer-pipeline-import-corpus")
  }

  @ViewBuilder private func referenceStatus(_ reference: PipelineBenchmark.Reference) -> some View {
    if let loaded = sources.readyReference {
      Label("Ready", systemImage: "checkmark.circle")
        .foregroundStyle(.green)
        .help("\(loaded.files) files indexed · \(reference.revision.prefix(12))")
        .accessibilityIdentifier("benchmark-reference-ready")
    } else {
      Button(sources.savedCorpora[reference.source] == nil ? "Download Corpus" : "Activate") {
        loadReference(reference)
      }
      .accessibilityIdentifier("benchmark-load-reference")
    }
  }

  private func loadReference(_ reference: PipelineBenchmark.Reference) {
    sources.send(.transfer([.load(reference)], batch: false))
  }

  private var benchmarkModePicker: some View {
    Picker(
      "Search mode",
      selection: Binding(
        get: { execution.inspectionMode }, set: { execution.send(.inspectionModeChanged($0)) })
    ) {
      Text("Hybrid").tag(Components.Schemas.BenchmarkQuestion.retrievalPayload.hybrid)
      Text("BM25").tag(Components.Schemas.BenchmarkQuestion.retrievalPayload.bm25)
    }
    .pickerStyle(.menu)
    .fixedSize()
    .accessibilityIdentifier("benchmark-retrieval-mode")
  }

  private func workflowActivation(_ workflow: PipelineWorkflow, origin: WorkflowOrigin)
    -> Binding<Bool>
  {
    Binding(
      get: { sources.state.workflowSources(origin).isActive(workflow) },
      set: { sources.send(.workflowChanged(workflow, origin, $0)) }
    )
  }

  private func unloadReference(_ reference: PipelineBenchmark.Reference) {
    sources.send(.transfer([.unload(reference)], batch: false))
  }

  private func importBatch(
    references: [PipelineBenchmark.Reference], actionRepositories: [Repository],
    benchmarkActions: [PipelineBenchmark.Reference] = [], loadCaptures: Bool = false
  ) {
    let transfers =
      references.map(PipelineSources.Transfer.load)
      + benchmarkActions.map(PipelineSources.Transfer.download)
      + (loadCaptures ? [.bundled] : [])
      + actionRepositories.map(PipelineSources.Transfer.connected)
    sources.send(.transfer(transfers, batch: true))
  }

  private func elapsed(from start: Date, to end: Date) -> String {
    Duration.seconds(max(0, end.timeIntervalSince(start)))
      .formatted(.units(allowed: [.minutes, .seconds], width: .abbreviated))
  }
}
