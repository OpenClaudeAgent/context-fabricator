import AppKit
import ComposableArchitecture
import DesktopFeature
import Foundation
import LocalAPI
import SwiftUI

struct AnswerPipelineView: View {
  private typealias Repository = Components.Schemas.GitHubConfiguredRepository
  private typealias Answer = Components.Schemas.LocalAnswer

  private typealias WorkflowOrigin = PipelineSources.Origin
  private typealias CorpusScope = PipelineSources.Selection

  private struct SelectedExample {
    let question: PipelineBenchmark.Question
    let reference: PipelineBenchmark.Reference?
  }

  @Environment(\.dismiss) private var dismiss
  @Environment(\.locale) private var locale
  @State private var question: String
  @State private var example: SelectedExample?
  @State private var benchmarkSelected = false
  @State private var benchmarkFilter = BenchmarkResultsFilter()
  @State private var showsSourceManager = false
  @State private var sourceManagerTab: PipelineSourceManager.Tab = .scope
  @State private var showsFixtureCatalog = false
  @State private var showsQuestions = false
  @State private var stage: PipelineStage = .retrieval
  @State private var selectedCandidate: Int?
  @State private var expandedRetrievalCandidate: Int?
  @State private var focusedSlot: Int?
  @State private var expandedModelSlots: Set<Int> = []
  @FocusState private var composerFocused: Bool

  let store: StoreOf<PipelineInspectorFeature>
  private let initialRepository: Repository?

  init(
    store: StoreOf<PipelineInspectorFeature>, initialQuestion: String,
    initialRepository: Components.Schemas.GitHubConfiguredRepository?
  ) {
    self.store = store
    self.initialRepository = initialRepository
    _question = State(initialValue: initialQuestion)
  }

  private var sources: StoreOf<PipelineSources> { store.scope(state: \.sources, action: \.sources) }
  private var execution: StoreOf<PipelineExecution> {
    store.scope(state: \.execution, action: \.execution)
  }
  private var query: String { question.trimmingCharacters(in: .whitespacesAndNewlines) }
  private var answer: Answer? { execution.response?.answer }
  private var review: Components.Schemas.AnswerEvidenceReview? { answer?.evidenceReview }
  private var capture: Components.Schemas.AnswerPipeline? { review?.pipeline }

  private var selectedExample: SelectedExample? { example?.question.query == query ? example : nil }
  private var referenceCorpus: PipelineBenchmark.Reference? {
    if case .reference(let reference) = sources.state.scope, let selected = example?.reference,
      selected.source == reference
    {
      return selected
    }
    return sources.referenceCorpus
  }

  private var canRun: Bool {
    execution.run == nil
      && sources.state.inspection(for: query, mode: execution.inspectionMode) != nil
  }

  private var inspectorSize: CGSize {
    let frame = NSScreen.main?.visibleFrame.size ?? CGSize(width: 1280, height: 900)
    return CGSize(width: min(1120, frame.width - 48), height: min(770, frame.height - 104))
  }

  var body: some View {
    VStack(spacing: 0) {
      header
      Divider()
      HStack(spacing: 0) {
        PipelineStageNavigation(
          execution: execution, sourcesBusy: sourcesLoading,
          stage: $stage, benchmarkSelected: $benchmarkSelected
        )
        .frame(width: inspectorSize.width < 950 ? 190 : 230)
        Divider()
        ZStack {
          if !benchmarkSelected { detail }
          benchmarkRunner
            .opacity(benchmarkSelected ? 1 : 0)
            .allowsHitTesting(benchmarkSelected)
            .accessibilityHidden(!benchmarkSelected)
        }
      }
      Divider()
      PipelineRunBar(store: execution, benchmarkSelected: benchmarkSelected)
    }
    .frame(width: inspectorSize.width, height: inspectorSize.height)
    .interactiveDismissDisabled(
      execution.inspecting || sources.loading || execution.benchmarkRunning
    )
    .sheet(
      isPresented: $showsSourceManager,
      onDismiss: {
        composerFocused = !benchmarkSelected
      }
    ) {
      PipelineSourceManager(
        sources: sources, execution: execution, referenceCorpus: referenceCorpus,
        inspectorSize: inspectorSize, selectScope: selectScope, sourceManagerTab: $sourceManagerTab)
    }
    .sheet(isPresented: $showsFixtureCatalog) {
      PipelineFixtureCatalog(
        activeWorkflows: sources.recordedWorkflows.active,
        close: { showsFixtureCatalog = false },
        select: { query, workflow in
          question = query
          example = nil
          selectScope(.workflow(workflow, origin: .recorded))
          showsFixtureCatalog = false
        })
    }
    .task {
      composerFocused = true
      await sources.send(.open(initialRepository)).finish()
    }
    .onChange(of: sources.importedSuiteID) { _, id in
      if id != nil, let first = sources.customQuestions.first {
        select(first, reference: sources.importedReference)
      }
    }
    .onChange(of: sources.loading) { old, loading in
      if old && !loading && !showsSourceManager { composerFocused = true }
    }
  }

  private var benchmarkRunner: some View {
    BenchmarkRunnerView(
      suites: sources.state.benchmarkSuites(locale: locale),
      preferredReference: referenceCorpus?.source, store: execution,
      isSelected: benchmarkSelected, manageSources: openSourceManager,
      loadingCorpus: sources.loading || sources.restoring, inspect: inspectBenchmarkResult,
      filter: $benchmarkFilter)
  }

  private func inspectBenchmarkResult(
    _ suite: PipelineBenchmarkSuite, _ item: PipelineBenchmarkQuestion,
    _ response: AnswerResponse
  ) {
    let reference = suite.reference.flatMap { key in
      sources.managedReferences.first { $0.source == key }
    }
    let origin: WorkflowOrigin = item.action?.downloaded == true ? .downloaded : .recorded
    let workflow = item.action.flatMap { target in
      sources.state.workflowSources(origin).all.first {
        $0.repository == target.repository && $0.runID == target.runId
          && $0.attempt == target.attempt
      }
    }
    let prompt = PipelineBenchmark.Question(
      title: item.query, query: item.query, expected: item.expected, source: nil)
    select(prompt, reference: reference)
    if let workflow { sources.send(.select(.workflow(workflow, origin: origin))) }
    if suite.documents != nil { sources.send(.select(.temporary)) }
    let retrieval: PipelineInspection.Retrieval = response.answer.mode == .bm25 ? .bm25 : .hybrid
    if let destination = suite.destination(for: item, mode: retrieval) {
      execution.send(
        .showResult(
          .init(
            query: item.query, destination: destination,
            corpus: suite.reference.flatMap { sources.loadedCorpora[$0] },
            workflow: workflow, files: suite.documents ?? []), response))
    }
    resetDisclosures()
    stage = PipelineStage(failure: response.answer.inspectionFailure?.stage)
    benchmarkSelected = false
  }

  private var header: some View {
    VStack(alignment: .leading, spacing: 10) {
      HStack {
        Label("Inspect Pipeline", systemImage: "point.topleft.down.to.point.bottomright.curvepath")
          .font(.title2.weight(.semibold))
          .lineLimit(1)
          .labelStyle(PipelineHeadingStyle(tint: .indigo))
        Spacer()
        sourceControl
        Button("Done") { dismiss() }
          .keyboardShortcut(showsQuestions ? nil : .cancelAction)
          .disabled(execution.inspecting || sources.loading || execution.benchmarkRunning)
          .accessibilityIdentifier("answer-pipeline-close")
      }
      if !benchmarkSelected { queryComposer }
    }
    .controlSize(.regular)
    .padding(.horizontal, 22)
    .padding(.vertical, 14)
  }

  private var queryComposer: some View {
    HStack(spacing: 8) {
      TextField("Question about the local corpus", text: $question)
        .textFieldStyle(.roundedBorder)
        .focused($composerFocused)
        .disabled(execution.run != nil)
        .onSubmit(run)
        .accessibilityIdentifier("answer-pipeline-question")
      questionPicker
      Button("Run", action: run)
        .buttonStyle(.borderedProminent)
        .disabled(!canRun)
        .accessibilityIdentifier("answer-pipeline-run")
    }
  }

  private var questionPicker: some View {
    Button("Questions…", systemImage: "list.bullet") {
      showsQuestions.toggle()
    }
    .fixedSize()
    .disabled(execution.inspecting || sources.loading || sources.restoring)
    .accessibilityIdentifier("benchmark-questions-for-corpus")
    .popover(isPresented: $showsQuestions, arrowEdge: .bottom) {
      PipelineQuestionPicker(
        entries: questionChoices,
        select: { entry in
          showsQuestions = false
          select(entry.question, reference: entry.reference)
        },
        openReplayCatalog: {
          showsQuestions = false
          showsFixtureCatalog = true
        }
      )
      .onExitCommand { showsQuestions = false }
    }
  }

  private var questionChoices: [PipelineQuestionPicker.Entry] {
    let references =
      (referenceCorpus.map { [$0] } ?? []) + PipelineBenchmark.Reference.bundled
      + PipelineBenchmark.Catalog.bundled.references
    let imported = sources.customQuestions.map {
      PipelineQuestionPicker.Entry(question: $0, reference: sources.importedReference)
    }
    var seen = Set<PipelineQuestionPicker.Entry.ID>()
    return
      (imported
      + references.flatMap { reference in
        reference.questions.map { PipelineQuestionPicker.Entry(question: $0, reference: reference) }
      }).filter { seen.insert($0.id).inserted }
  }

  private var sourceScopeTitle: String {
    if let workflow = sources.selectedWorkflow { return "\(workflow.name) · #\(workflow.runID)" }
    if let referenceCorpus {
      return "\(referenceCorpus.repository) · \(referenceCorpus.revision.prefix(8))"
    }
    if sources.state.scope == .temporary { return locale.localized("Temporary corpus") }
    if let repository = sources.selectedRepository { return repository.repository.fullName }
    return locale.localized("All Connected Sources")
  }

  private var sourcesLoading: Bool { sources.loading || sources.restoring }

  private var sourceControl: some View {
    HStack(spacing: 10) {
      if !benchmarkSelected {
        Text(verbatim: sourceScopeTitle)
          .font(.callout)
          .foregroundStyle(.secondary)
          .lineLimit(1)
          .truncationMode(.middle)
          .frame(maxWidth: 210, alignment: .trailing)
          .help(sourceScopeTitle)
      }
      Button("Sources…", systemImage: "slider.horizontal.3", action: openSourceManager)
        .fixedSize()
        .accessibilityLabel("Manage Sources")
        .accessibilityValue(sourceScopeTitle)
        .accessibilityIdentifier("answer-pipeline-scope")
        .disabled(execution.inspecting || execution.benchmarkRunning || sources.restoring)
    }
  }

  private func openSourceManager() {
    sourceManagerTab = benchmarkSelected ? .corpora : .scope
    showsSourceManager = true
  }

  private func selectScope(_ next: CorpusScope) {
    guard sources.state.scope != next else { return }
    sources.send(.select(next))
    execution.send(.resetInspection)
  }

  @ViewBuilder
  private func benchmarkReference(_ example: SelectedExample) -> some View {
    VStack(alignment: .leading, spacing: 3) {
      if let reference = example.reference, referenceCorpus?.source != reference.source {
        let revision = String(reference.revision.prefix(12))
        if sources.selectedRepository?.repository.fullName == reference.repository,
          sources.selectedRepository?.codeCollection?.commit == reference.revision
        {
          Label("Reference commit \(revision)", systemImage: "checkmark.circle")
            .foregroundStyle(.secondary)
        } else {
          Label(
            "Reference: \(reference.repository) · \(revision). This run uses the selected corpus.",
            systemImage: "info.circle"
          ).foregroundStyle(.secondary)
        }
      }
      if let expected = example.question.expected {
        DisclosureGroup("Expected answer") {
          Text(verbatim: expected).textSelection(.enabled)
          if let source = example.question.source, source.scheme == "https" {
            Link("Reference source", destination: source)
          }
        }
      }
    }
    .font(.caption)
    .accessibilityIdentifier("answer-pipeline-benchmark-reference")
  }

  private func select(_ item: PipelineBenchmark.Question, reference: PipelineBenchmark.Reference?) {
    example = .init(question: item, reference: reference)
    question = item.query
    execution.send(.resetInspection)
    sources.send(.clearImportFeedback)
    if let reference {
      sources.send(.select(.reference(reference.source)))
    } else if case .reference = sources.state.scope {
      sources.send(.select(.all))
    }
    composerFocused = true
  }

  @ViewBuilder private var detail: some View {
    if sources.restoring {
      ProgressView("Loading sources…")
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    } else if execution.inspecting {
      ContentUnavailableView("Question in progress", systemImage: "hourglass")
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    } else if let feedback = execution.feedback {
      ContentUnavailableView {
        Text(verbatim: feedback).font(.headline)
      }
      .frame(maxWidth: .infinity, maxHeight: .infinity)
    } else if stage == .ranking, let answer {
      VStack(alignment: .leading, spacing: 12) {
        stageHeading
        candidateStage(.ranking, answer: answer)
      }
      .padding(18)
      .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    } else if answer != nil || stage == .corpus || stage == .index {
      ScrollViewReader { proxy in
        ScrollView {
          VStack(alignment: .leading, spacing: 16) {
            stageHeading
            if stage != .verification, let failure = answer?.inspectionFailure,
              PipelineStage(failure: failure.stage) == stage, let review
            {
              Text(verbatim: review.explanation(in: locale))
                .foregroundStyle(.secondary).textSelection(.enabled)
            }
            stageContent
          }
          .padding(22)
          .frame(maxWidth: .infinity, alignment: .leading)
        }
        .task(id: focusedSlot) {
          if stage == .context, let focusedSlot { proxy.scrollTo(focusedSlot, anchor: .top) }
        }
      }
      .id(stage)
    } else {
      ContentUnavailableView(
        "Run a question", systemImage: "scope",
        description: Text("Inspect the exact local request from retrieval through verification.")
      )
      .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
  }

  private var stageHeading: some View {
    Label(stage.title, systemImage: stage.icon)
      .font(.title3.weight(.semibold))
      .labelStyle(PipelineHeadingStyle(tint: stage.tint))
      .accessibilityAddTraits(.isHeader)
  }

  @ViewBuilder private var stageContent: some View {
    switch stage {
    case .corpus:
      PipelineCorpusStage(
        sources: sources.state, execution: execution.state, referenceCorpus: referenceCorpus
      ) { selectedBenchmarkReference }
    case .index:
      PipelineIndexStage(lexicalOnly: lexicalOnly)
    case .ranking: EmptyView()
    case .embedding:
      PipelineEmbeddingStage(capture: capture, inspection: execution.inspection) {
        stage = .retrieval
      }
    case .retrieval:
      if let answer { candidateStage(.retrieval, answer: answer) }
    case .context:
      if let answer {
        PipelineModelInputStage(answer: answer, expandedModelSlots: $expandedModelSlots)
      }
    case .generation:
      if let answer { PipelineGenerationStage(answer: answer) }
    case .verification:
      if let answer { PipelineVerificationStage(answer: answer) { selectedBenchmarkReference } }
    }
  }

  @ViewBuilder private var selectedBenchmarkReference: some View {
    if let selectedExample { benchmarkReference(selectedExample) }
  }

  private var lexicalOnly: Bool {
    answer == nil
      ? sources.state.scope == .temporary
        || (referenceCorpus != nil && execution.inspectionMode == .bm25)
      : !(execution.inspection?.files.map(\.path) ?? []).isEmpty
        || (execution.inspection?.usesBenchmarkBM25 ?? false)
  }

  private func candidateStage(_ mode: PipelineCandidateStages.Mode, answer: Answer) -> some View {
    PipelineCandidateStages(
      mode: mode, answer: answer, query: execution.inspection?.query ?? "",
      expandedRetrievalCandidate: $expandedRetrievalCandidate,
      selectedCandidate: $selectedCandidate,
      showRanking: { stage = .ranking },
      openModelSlot: { slot in
        expandedModelSlots.insert(slot)
        focusedSlot = slot
        stage = .context
      })
  }

  private func run() {
    guard !execution.inspecting,
      let inspection = sources.state.inspection(for: query, mode: execution.inspectionMode)
    else { return }
    resetDisclosures()
    execution.send(.inspect(inspection))
  }

  private func resetDisclosures() {
    selectedCandidate = nil
    expandedRetrievalCandidate = nil
    focusedSlot = nil
    expandedModelSlots = []
  }
}
