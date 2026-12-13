import DesktopFeature
import LocalAPI
import SwiftUI

struct PipelineEmbeddingStage: View {
  let capture: Components.Schemas.AnswerPipeline?
  let inspection: PipelineInspection?
  let showRetrieval: () -> Void

  var body: some View {
    if let embedding = capture?.embedding {
      PipelineGroup("Query Embedding", tint: .blue) {
        LabeledContent("Embedding profile", value: embedding.profile)
        LabeledContent("Indexed passages", value: "\(embedding.indexed)/\(embedding.total)")
        embeddingInput(embedding.input, vector: embedding.vector)
        neighbors(embedding.nearest)
      }
      if let alternate = embedding.reformulation {
        PipelineGroup("Reformulated query", tint: .blue) {
          embeddingInput(alternate.input, vector: alternate.vector)
          neighbors(alternate.nearest)
        }
      }
    } else if let fallback = capture?.fallback {
      PipelineGroup("BM25 fallback", tint: .blue) {
        Text(verbatim: fallback).foregroundStyle(.secondary)
        Button("View Retrieval") { showRetrieval() }
      }
    } else if (inspection?.usesBenchmarkBM25 ?? false)
      || !(inspection?.files.map(\.path) ?? []).isEmpty
    {
      PipelineGroup("BM25 only", tint: .blue) {
        Text("This run used keyword search. BM25 does not calculate a query embedding.")
          .foregroundStyle(.secondary)
        Button("View Retrieval") { showRetrieval() }
      }
    } else if inspection?.workflow != nil {
      PipelineGroup("Exact workflow attempt", tint: .blue) {
        Text("The run and attempt identify the recorded evidence directly.")
          .foregroundStyle(.secondary)
      }
    } else {
      Text("No query embedding was captured for this request.").foregroundStyle(.secondary)
    }
  }

  private func embeddingInput<T: BinaryFloatingPoint>(_ input: String, vector: [T]) -> some View {
    VStack(alignment: .leading, spacing: 8) {
      pipelineField("Embedding input", input)
      DisclosureGroup("Query vector · \(vector.count) dimensions") {
        pipelineExcerpt(vector.map { String(describing: $0) }.joined(separator: ", "))
      }
    }
  }

  @ViewBuilder
  private func neighbors(_ matches: [Components.Schemas.AnswerVectorMatch]) -> some View {
    if !matches.isEmpty {
      HStack {
        Text("Nearest passages").font(.headline)
        Spacer()
        Text("Similarity").font(.caption).foregroundStyle(.secondary)
      }
      .accessibilityAddTraits(.isHeader)
      Text("Similarity is the dot product of the normalized query and passage vectors.")
        .font(.caption).foregroundStyle(.secondary)
      VStack(alignment: .leading, spacing: 0) {
        ForEach(Array(matches.enumerated()), id: \.offset) { index, match in
          if index > 0 { Divider() }
          neighborRow(match, rank: index + 1)
        }
      }
    }
  }

  private func neighborRow(_ match: Components.Schemas.AnswerVectorMatch, rank: Int) -> some View {
    let location = match.evidence.location
    let path = location?.path ?? match.evidence.title
    return DisclosureGroup {
      VStack(alignment: .leading, spacing: 8) {
        if let location {
          Text("Lines \(location.startLine)–\(location.endLine) · \(match.evidence.revision)")
            .font(.caption).foregroundStyle(.secondary).textSelection(.enabled)
          if let url = URL(string: location.fileUrl), url.host != "benchmark.invalid" {
            Link("Open source", destination: url)
          }
        }
        pipelineExcerpt(match.text)
        DisclosureGroup("Stored vector · \(match.vector.count) dimensions") {
          pipelineExcerpt(match.vector.map { String(describing: $0) }.joined(separator: ", "))
        }
      }
      .frame(maxWidth: .infinity, alignment: .leading)
      .padding(.bottom, 8)
    } label: {
      HStack(alignment: .firstTextBaseline, spacing: 8) {
        Text("#\(rank)")
          .font(.callout.monospacedDigit()).foregroundStyle(.secondary)
          .frame(width: 32, alignment: .trailing)
        VStack(alignment: .leading, spacing: 2) {
          Text(verbatim: path).lineLimit(1).truncationMode(.middle).help(path)
          if let location {
            Text("Lines \(location.startLine)–\(location.endLine)")
              .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
          }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        Text(match.similarity.formatted(.number.precision(.fractionLength(5))))
          .font(.callout.monospacedDigit())
          .frame(width: 68, alignment: .trailing)
      }
      .frame(maxWidth: .infinity, minHeight: 38, alignment: .leading)
    }
  }
}
