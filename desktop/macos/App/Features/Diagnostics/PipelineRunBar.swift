import ComposableArchitecture
import LocalAPI
import SwiftUI

struct PipelineRunBar: View {
  let store: StoreOf<PipelineExecution>
  let benchmarkSelected: Bool

  private var feedback: String? {
    benchmarkSelected ? store.benchmarkFeedback : store.feedback
  }

  private var offersBm25: Bool {
    let mode = benchmarkSelected ? store.benchmarkMode : store.inspectionMode
    return store.run == nil && mode == .hybrid
      && (benchmarkSelected ? store.benchmarkHybridUnavailable : store.hybridUnavailable)
  }

  private var completed: Int { store.rows.count { store.batch.contains($0.id) } }

  var body: some View {
    HStack(spacing: 12) {
      VStack(alignment: .leading, spacing: 2) {
        title.font(.callout.weight(.medium)).lineLimit(1)
        if let message = store.run?.cancellationError {
          Text("Could not stop the run: \(message)")
            .font(.caption).foregroundStyle(.orange).lineLimit(1).help(message)
        }
      }
      .frame(maxWidth: .infinity, alignment: .leading)
      .accessibilityIdentifier("pipeline-run-status")
      ZStack {
        if let progress = store.indexProgress, progress.total > 0 {
          ProgressView(value: Double(progress.indexed), total: Double(progress.total))
        } else if store.benchmarkRunning, case .answering? = store.run?.phase {
          ProgressView(value: Double(completed), total: Double(store.batch.count))
        } else if store.run != nil {
          ProgressView().controlSize(.small)
        }
      }
      .frame(width: 118)
      .accessibilityHidden(store.run == nil)
      ZStack(alignment: .trailing) {
        Text("Use BM25").padding(.horizontal, 10).hidden().accessibilityHidden(true)
        if store.run != nil {
          Button("Stop") { store.send(.stop) }
            .disabled(store.stopping)
            .accessibilityIdentifier("answer-pipeline-cancel")
        } else if offersBm25 {
          Button("Use BM25") {
            store.send(
              benchmarkSelected ? .benchmarkModeChanged(.bm25) : .inspectionModeChanged(.bm25))
          }
        }
      }
    }
    .padding(.horizontal, 22)
    .frame(height: 46)
  }

  @ViewBuilder private var title: some View {
    if store.stopping {
      Text("Stopping…")
    } else if let progress = store.indexProgress, progress.total > 0 {
      Text("Indexing embeddings · \(progress.indexed) of \(progress.total) passages")
    } else if case .preparing? = store.run?.phase {
      Text("Preparing benchmark embeddings…")
    } else if case .connecting? = store.run?.phase {
      Text("Connecting to local backend…")
    } else if store.benchmarkRunning {
      Text("\(completed) of \(store.batch.count) questions completed")
    } else if store.inspecting {
      Text("Running local Answers…")
    } else if let feedback {
      Text(verbatim: feedback).foregroundStyle(.secondary).help(feedback)
    } else if benchmarkSelected && !store.batch.isEmpty {
      Text("\(completed) of \(store.batch.count) questions completed")
    } else {
      Text("").accessibilityHidden(true)
    }
  }
}
