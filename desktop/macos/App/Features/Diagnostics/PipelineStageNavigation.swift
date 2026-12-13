import ComposableArchitecture
import LocalAPI
import SwiftUI

enum PipelineStage: String, CaseIterable {
  case corpus, index, retrieval, embedding, ranking, context, generation, verification

  init(failure: Components.Schemas.AnswerInspectionFailure.stagePayload?) {
    self =
      switch failure {
      case .retrieval, nil: .retrieval
      case .context: .context
      case .generation: .generation
      case .verification: .verification
      }
  }

  var title: LocalizedStringKey {
    switch self {
    case .corpus: "Corpus"
    case .index: "Search Index"
    case .retrieval: "Retrieval"
    case .embedding: "Embeddings"
    case .ranking: "Ranking"
    case .context: "Model Input"
    case .generation: "Model Output"
    case .verification: "Citation Verification"
    }
  }

  var icon: String {
    switch self {
    case .corpus: "tray.full"
    case .index: "cylinder.split.1x2"
    case .retrieval: "magnifyingglass"
    case .embedding: "point.3.connected.trianglepath.dotted"
    case .ranking: "list.number"
    case .context: "text.alignleft"
    case .generation: "sparkles"
    case .verification: "checkmark.seal"
    }
  }

  var tint: Color {
    switch self {
    case .corpus, .index: .indigo
    case .retrieval, .embedding, .ranking: .blue
    case .context, .generation: .purple
    case .verification: .teal
    }
  }
}

struct PipelineStageNavigation: View {
  let execution: StoreOf<PipelineExecution>
  let sourcesBusy: Bool
  @Binding var stage: PipelineStage
  @Binding var benchmarkSelected: Bool
  @Environment(\.locale) private var locale

  var body: some View {
    List {
      Button {
        benchmarkSelected = true
      } label: {
        HStack(spacing: 9) {
          Image(systemName: "play.rectangle").foregroundStyle(.indigo).frame(width: 24)
          Text("Benchmarks").font(.callout.weight(.medium))
          Spacer(minLength: 0)
        }
        .padding(.vertical, 4)
        .contentShape(Rectangle())
      }
      .buttonStyle(.plain)
      .disabled(sourcesBusy || execution.inspecting)
      .listRowBackground(
        RoundedRectangle(cornerRadius: 7)
          .fill(benchmarkSelected ? Color.indigo.opacity(0.15) : .clear)
          .padding(.horizontal, 4)
      )
      .accessibilityAddTraits(benchmarkSelected ? [.isSelected] : [])
      .accessibilityIdentifier("answer-pipeline-benchmarks")
      Section("Sources") { stageRows([.corpus, .index]) }
      Section("Search") { stageRows([.retrieval, .embedding, .ranking]) }
      Section("Answer") { stageRows([.context, .generation, .verification]) }
    }
    .listStyle(.sidebar)
  }

  private func stageRows(_ items: [PipelineStage]) -> some View {
    ForEach(items, id: \.self) { item in
      Button {
        stage = item
        benchmarkSelected = false
      } label: {
        HStack(spacing: 9) {
          Image(systemName: item.icon)
            .foregroundStyle(item.tint)
            .frame(width: 24)
          VStack(alignment: .leading, spacing: 2) {
            Text(item.title).font(.callout.weight(.medium))
            stageSummary(item).font(.caption).foregroundStyle(.secondary)
              .lineLimit(1).frame(height: 14, alignment: .leading)
          }
          Spacer(minLength: 0)
        }
        .padding(.vertical, 4)
        .contentShape(Rectangle())
      }
      .buttonStyle(.plain)
      .disabled(execution.benchmarkRunning)
      .listRowBackground(
        RoundedRectangle(cornerRadius: 7)
          .fill(!benchmarkSelected && stage == item ? item.tint.opacity(0.15) : Color.clear)
          .padding(.horizontal, 4)
      )
      .accessibilityAddTraits(!benchmarkSelected && stage == item ? [.isSelected] : [])
      .accessibilityIdentifier("answer-pipeline-stage-\(item.rawValue)")
    }
  }

  @ViewBuilder private func stageSummary(_ item: PipelineStage) -> some View {
    if execution.inspecting {
      Text("Running…")
    } else if let answer = execution.response?.answer {
      switch item {
      case .corpus:
        corpusSummary
      case .index: Text("SQLite FTS5")
      case .retrieval: Text(answer.mode.rawValue.uppercased())
      case .embedding:
        embeddingSummary(answer)
      case .ranking:
        let count = answer.evidenceReview?.candidates.count ?? 0
        Text(count == 1 ? "1 candidate" : "\(count) candidates")
      case .context:
        let count = answer.modelContext?.sources.count ?? 0
        Text(count == 1 ? "1 passage" : "\(count) passages")
      case .generation:
        Text(
          answer.evidenceReview?.pipeline?.draft == nil ? "No draft captured" : "Draft available")
      case .verification:
        Text(answer.outcome == .answered ? "Published" : "Insufficient evidence")
      }
    }
  }

  @ViewBuilder private var corpusSummary: some View {
    if let workflow = execution.inspection?.workflow {
      Text(verbatim: workflow.repository)
    } else if let corpus = execution.inspection?.corpus {
      Text(verbatim: corpus.repository)
    } else if (execution.inspection?.files.map(\.path) ?? []).isEmpty {
      Text(execution.inspection?.repository?.repository.fullName ?? locale.localized("All sources"))
    } else {
      Text("Temporary corpus")
    }
  }

  @ViewBuilder private func embeddingSummary(_ answer: Components.Schemas.LocalAnswer) -> some View
  {
    if let embedding = answer.evidenceReview?.pipeline?.embedding {
      Text("\(embedding.vector.count) dimensions")
    } else if answer.mode == .bm25 {
      Text("BM25 only")
    } else {
      Text("Unavailable")
    }
  }
}
