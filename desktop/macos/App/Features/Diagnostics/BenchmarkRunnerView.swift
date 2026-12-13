import ComposableArchitecture
import LocalAPI
import SwiftUI

struct BenchmarkRunnerView: View {
  typealias Question = PipelineBenchmarkQuestion
  typealias Suite = PipelineBenchmarkSuite
  typealias ResultRow = PipelineExecution.BenchmarkResult

  let suites: [Suite]
  let preferredReference: Components.Schemas.BenchmarkReference?
  let store: StoreOf<PipelineExecution>
  let isSelected: Bool
  let manageSources: () -> Void
  let loadingCorpus: Bool
  let inspect: (Suite, Question, AnswerResponse) -> Void

  @State private var selectedID: String?
  @State private var selectedRow: Int?
  @Binding var filter: BenchmarkResultsFilter

  private var running: Bool { store.run != nil }
  private var mode: Binding<PipelineInspection.Retrieval> {
    Binding(get: { store.benchmarkMode }, set: { store.send(.benchmarkModeChanged($0)) })
  }

  private var suite: Suite? {
    store.run?.suite ?? suites.first { $0.id == selectedID }
      ?? suites.first { preferredReference != nil && $0.reference == preferredReference }
      ?? suites.first(where: \.ready) ?? suites.first
  }
  private var selectedQuestion: Question? {
    visibleRows.first { $0.id == selectedRow }?.question
  }
  private var visibleRows: [ResultRow] {
    displayedRows.filter { filter.matches($0, source: suite?.title ?? "") }
  }
  private var displayedRows: [ResultRow] {
    guard let suite else { return [] }
    let results = store.resultSuiteID == suite.id ? store.rows : []
    let completed = Dictionary(uniqueKeysWithValues: results.map { ($0.id, $0) })
    return suite.questions.enumerated().map { index, question in
      if let row = completed[index], row.question == question { return row }
      return .init(id: index, question: question, response: nil, error: nil)
    }
  }

  var body: some View {
    VStack(alignment: .leading, spacing: 0) {
      HStack {
        if let suite {
          Picker(
            "Question Set", selection: Binding(get: { suite.id }, set: { selectedID = $0 })
          ) {
            ForEach(suites) { option in
              Text(verbatim: option.title).tag(option.id)
            }
          }
          .disabled(running)
        }
        if suite?.reference != nil {
          Picker("Search mode", selection: mode) {
            Text("Hybrid").tag(Components.Schemas.BenchmarkQuestion.retrievalPayload.hybrid)
            Text("BM25").tag(Components.Schemas.BenchmarkQuestion.retrievalPayload.bm25)
          }
          .fixedSize()
          .disabled(running)
        }
        Spacer(minLength: 16)
        Button("Run Question", systemImage: "play.fill") {
          if let selectedRow { run(only: selectedRow) }
        }
        .buttonStyle(.borderedProminent)
        .disabled(
          running || loadingCorpus || suite?.ready != true || selectedQuestion?.available != true
        )
        .accessibilityIdentifier("benchmark-run-question")
        Button("Run All") { run() }
          .disabled(running || loadingCorpus || suite?.ready != true)
          .accessibilityIdentifier("benchmark-run-suite")
      }
      .padding(14)
      if let suite {
        HStack {
          if suite.ready {
            Label("Ready", systemImage: "checkmark.circle").foregroundStyle(.green)
          } else {
            Label("Activate the source for this question set.", systemImage: "tray")
              .foregroundStyle(.secondary)
              .lineLimit(1)
            Spacer()
            if loadingCorpus {
              ProgressView().controlSize(.small)
            }
            Button("Sources…", action: manageSources).disabled(loadingCorpus)
          }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .frame(height: 26)
        .padding(.horizontal, 14).padding(.bottom, 8)
      }
      Divider()
      if displayedRows.isEmpty {
        ContentUnavailableView("Benchmark Results", systemImage: "checklist")
          .frame(maxWidth: .infinity, maxHeight: .infinity)
      } else {
        HSplitView {
          VStack(spacing: 0) {
            filters
            Divider()
            if visibleRows.isEmpty {
              ContentUnavailableView("No matching results", systemImage: "magnifyingglass")
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
              List(visibleRows, selection: $selectedRow) { row in
                resultRow(row)
              }
              .accessibilityIdentifier("benchmark-filtered-results")
            }
          }
          .frame(minWidth: 285, idealWidth: 320)
          if let row = visibleRows.first(where: { $0.id == selectedRow }) {
            ScrollView {
              BenchmarkResultComparison(row: row, source: suite?.title ?? "", running: running) {
                if let suite, let response = row.response {
                  inspect(suite, row.question, response)
                }
              }
              .padding(18)
            }
            .frame(minWidth: 350)
          } else {
            ContentUnavailableView("Select a question", systemImage: "list.bullet")
              .frame(minWidth: 350, maxWidth: .infinity, maxHeight: .infinity)
          }
        }
      }

    }
    .frame(maxWidth: .infinity, maxHeight: .infinity)
    .onChange(of: isSelected, initial: true) { _, _ in selectAvailableSuite() }
    .onChange(of: suites.map(\.id)) { _, _ in selectAvailableSuite() }
    .onChange(of: suite?.id, initial: true) { _, id in
      if store.resultSuiteID != id { store.send(.resetBenchmark) }
      selectedRow = visibleRows.first(where: { $0.question.available })?.id ?? visibleRows.first?.id
    }
    .onChange(of: visibleRows.map(\.id), initial: true) { _, ids in
      if selectedRow.map(ids.contains) != true { selectedRow = ids.first }
    }
  }

  private func selectAvailableSuite() {
    guard isSelected else { return }
    selectedID = suite?.id
  }

  @ViewBuilder private func outcome(_ row: ResultRow) -> some View {
    if row.error != nil {
      Label("Error", systemImage: "xmark.circle").foregroundStyle(.red)
    } else if row.response == nil {
      if store.currentBenchmarkRow == row.id {
        Label("Running", systemImage: "play.circle").foregroundStyle(.secondary)
      } else if store.benchmarkRunning && store.batch.contains(row.id) {
        Label("Queued", systemImage: "clock").foregroundStyle(.secondary)
      }
    } else if row.response?.answer.outcome == .answered {
      Label("Published", systemImage: "checkmark.circle").foregroundStyle(.green)
    } else {
      Label("Insufficient evidence", systemImage: "exclamationmark.circle").foregroundStyle(.orange)
    }
  }

  private var filters: some View {
    VStack(spacing: 8) {
      HStack(spacing: 8) {
        Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
        TextField("Filter by question or source…", text: $filter.query)
          .textFieldStyle(.plain)
          .accessibilityIdentifier("benchmark-result-search")
        if !filter.query.isEmpty {
          Button("Clear search", systemImage: "xmark.circle.fill") { filter.query = "" }
            .labelStyle(.iconOnly).buttonStyle(.borderless)
        }
      }
      HStack {
        Text("Outcome").foregroundStyle(.secondary)
        Spacer()
        Picker("Outcome", selection: $filter.outcome) {
          Text("All outcomes").tag(BenchmarkResultsFilter.Outcome.all)
          Text("Published").tag(BenchmarkResultsFilter.Outcome.published)
          Text("Insufficient evidence").tag(BenchmarkResultsFilter.Outcome.insufficientEvidence)
          Text("Error").tag(BenchmarkResultsFilter.Outcome.error)
        }
        .labelsHidden()
        .fixedSize()
        .accessibilityIdentifier("benchmark-result-outcome")
      }
    }
    .padding(10)
  }

  private func resultRow(_ row: ResultRow) -> some View {
    VStack(alignment: .leading, spacing: 4) {
      Text(row.question.query).lineLimit(2, reservesSpace: true)
      Text(verbatim: row.question.referenceLabel ?? suite?.title ?? "")
        .font(.caption).foregroundStyle(.secondary).lineLimit(1)
      ZStack(alignment: .leading) {
        if row.question.available {
          outcome(row)
        } else {
          Text("Source unavailable").foregroundStyle(.secondary)
        }
      }
      .font(.caption)
      .frame(height: 14, alignment: .leading)
    }
    .padding(.vertical, 4)
    .tag(row.id)
  }

  private func run(only index: Int? = nil) {
    if let suite { store.send(.runBenchmark(suite, only: index)) }
  }
}

struct BenchmarkResultsFilter: Equatable {
  enum Outcome: Hashable { case all, published, insufficientEvidence, error }

  var query = ""
  var outcome = Outcome.all

  func matches(_ row: PipelineExecution.BenchmarkResult, source: String) -> Bool {
    let term = query.trimmingCharacters(in: .whitespacesAndNewlines)
    let fields = [
      row.question.query, row.question.referenceLabel, row.question.referenceURL?.path, source,
    ]
    guard term.isEmpty || fields.contains(where: { $0?.localizedStandardContains(term) == true })
    else { return false }
    return switch outcome {
    case .all: true
    case .published: row.response?.answer.outcome == .answered
    case .insufficientEvidence: row.response?.answer.outcome == .insufficientEvidence
    case .error: row.error != nil
    }
  }
}

extension Components.Schemas.AnswerInspectionFailure.stagePayload {
  var title: LocalizedStringKey {
    switch self {
    case .retrieval: "Retrieval"
    case .context: "Model Input"
    case .generation: "Model Output"
    case .verification: "Citation Verification"
    }
  }
}

struct BenchmarkResultComparison: View {
  typealias Result = PipelineExecution.BenchmarkResult

  @Environment(\.locale) private var locale
  let row: Result
  let source: String
  let running: Bool
  let inspect: () -> Void

  var body: some View {
    VStack(alignment: .leading, spacing: 14) {
      HStack(alignment: .top, spacing: 10) {
        Text(row.question.query).font(.title3.bold()).textSelection(.enabled)
          .accessibilityAddTraits(.isHeader)
        Spacer(minLength: 8)
        if let response = row.response {
          Button(action: inspect) {
            Label(
              response.answer.inspectionFailure?.stage.title ?? "Inspect Result",
              systemImage: "arrow.up.right")
          }
          .fixedSize()
          .disabled(running)
          .accessibilityIdentifier("benchmark-inspect-result")
        }
      }
      HStack {
        Text(verbatim: row.question.referenceLabel ?? source)
          .foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
        Spacer()
        if let url = row.question.referenceURL {
          Link("Reference source", destination: url)
        }
      }
      Divider()
      section("Expected Answer", row.question.expected, empty: "No expected answer")
      if let error = row.error {
        section("Error", error)
      } else if let answer = row.response?.answer {
        section("Model Answer", answer.text, empty: "No answer was published")
        if let draft = answer.evidenceReview?.pipeline?.draft?.answer, answer.outcome != .answered {
          section("Captured Draft", draft)
        }
        if let review = answer.evidenceReview, answer.outcome != .answered {
          Text(verbatim: review.explanation(in: locale))
            .font(.callout).foregroundStyle(.secondary).textSelection(.enabled)
        }
        PipelineResultCitations(answer: answer)
      } else {
        section("Model Answer", nil, empty: "Run this question to see an answer.")
      }
      if let trace = row.response?.traceID {
        Text(verbatim: trace).font(.caption.monospaced()).lineLimit(1).truncationMode(.middle)
          .foregroundStyle(.secondary).textSelection(.enabled)
      }
    }
    .frame(maxWidth: .infinity, alignment: .leading)
  }

  private func section(
    _ title: LocalizedStringKey, _ content: String?, empty: LocalizedStringKey = ""
  ) -> some View {
    VStack(alignment: .leading, spacing: 6) {
      Text(title).font(.headline).accessibilityAddTraits(.isHeader)
      if let content {
        Text(verbatim: content).textSelection(.enabled)
      } else {
        Text(empty).foregroundStyle(.secondary)
      }
    }
    .frame(maxWidth: .infinity, alignment: .leading)
    .padding(12)
    .background(.quaternary.opacity(0.55), in: .rect(cornerRadius: 8))
  }
}

struct PipelineResultCitations: View {
  let answer: Components.Schemas.LocalAnswer

  var body: some View {
    if !answer.citations.isEmpty {
      VStack(alignment: .leading, spacing: 8) {
        Text("Verified Citations").font(.headline).accessibilityAddTraits(.isHeader)
        ForEach(Array(answer.citations.enumerated()), id: \.offset) { _, citation in
          let link = citation.lineUrl ?? citation.evidence.location?.fileUrl
          if let link, let url = URL(string: link), url.scheme == "https", url.host == "github.com",
            url.user == nil, url.password == nil, url.port == nil
          {
            Link(citation.evidence.title, destination: url)
          } else {
            Text(verbatim: citation.evidence.title).font(.callout.weight(.medium))
          }
          quote(citation.quote)
        }
      }
    }
    if let proposed = answer.inspectionFailure?.proposedCitations, !proposed.isEmpty {
      VStack(alignment: .leading, spacing: 8) {
        Text("Proposed Citations").font(.headline).accessibilityAddTraits(.isHeader)
        ForEach(Array(proposed.enumerated()), id: \.offset) { _, citation in
          VStack(alignment: .leading, spacing: 6) {
            Text("Proposed citation · slot \(citation.passage)").font(.callout.weight(.medium))
            if let reference = citation.reference {
              Text(verbatim: reference).font(.caption.monospaced()).textSelection(.enabled)
            }
            if let start = citation.startLine, let end = citation.endLine {
              Text("Lines \(start)–\(end)").font(.caption.monospaced())
            }
            if !citation.quote.isEmpty { quote(citation.quote) }
            if let excerpt = citation.excerpt {
              Text("Source excerpt").font(.caption).foregroundStyle(.secondary)
              quote(excerpt)
            }
          }
        }
      }
      .accessibilityIdentifier("pipeline-proposed-citations")
    }
  }

  private func quote(_ text: String) -> some View {
    Text(verbatim: text).font(.callout.monospaced()).textSelection(.enabled)
      .frame(maxWidth: .infinity, alignment: .leading)
      .padding(8).background(.quaternary, in: .rect(cornerRadius: 6))
  }
}
