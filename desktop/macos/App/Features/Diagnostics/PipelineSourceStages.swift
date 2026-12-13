import DesktopFeature
import LocalAPI
import SwiftUI

struct PipelineCorpusStage<Reference: View>: View {
  let sources: PipelineSources.State
  let execution: PipelineExecution.State
  let referenceCorpus: PipelineBenchmark.Reference?
  @ViewBuilder let benchmarkReference: Reference

  var body: some View {
    let loaded = execution.response == nil ? sources.readyReference : execution.inspection?.corpus
    let files =
      execution.response == nil
      ? (sources.scope == .temporary ? sources.documents.map(\.path) : [])
      : (execution.inspection?.files.map(\.path) ?? [])
    let bytes =
      execution.response == nil
      ? sources.documents.reduce(0) { $0 + $1.text.utf8.count }
      : (execution.inspection?.files.reduce(0) { $0 + $1.text.utf8.count } ?? 0)
    let repository =
      execution.response == nil ? sources.selectedRepository : execution.inspection?.repository
    let workflow =
      execution.response == nil ? sources.selectedWorkflow : execution.inspection?.workflow
    return VStack(alignment: .leading, spacing: 16) {
      PipelineGroup("Source Scope", tint: .indigo) {
        if let workflow {
          LabeledContent("Repository", value: workflow.repository)
          LabeledContent("Commit", value: workflow.commit).textSelection(.enabled)
          workflowLabel(workflow, recorded: sources.workflowOrigin != .connected)
        } else if let loaded {
          LabeledContent("Repository", value: loaded.repository)
          LabeledContent("Commit", value: loaded.revision).textSelection(.enabled)
          LabeledContent("Indexed files", value: loaded.files.formatted())
            .accessibilityIdentifier("benchmark-loaded-file-count")
          LabeledContent("Source text", value: formattedBytes(loaded.bytes))
          LabeledContent("Storage") { Text("SQLite on this Mac") }
        } else if let referenceCorpus, execution.response == nil {
          LabeledContent("Repository", value: referenceCorpus.repository)
          LabeledContent("Commit", value: referenceCorpus.revision).textSelection(.enabled)
        } else if !files.isEmpty {
          LabeledContent("Scope", value: "Temporary corpus")
          LabeledContent("Source text", value: formattedBytes(bytes))
          LabeledContent("Storage") { Text("In-memory SQLite") }
        } else if let repository {
          LabeledContent("Repository", value: repository.repository.fullName)
          LabeledContent("Tracked branch", value: repository.branch)
          if let publication = repository.codeCollection {
            if let commit = publication.commit {
              LabeledContent("Published commit when loaded", value: commit)
            }
            if let files = publication.publishedFiles {
              LabeledContent("Published files when loaded", value: files.formatted())
            }
          }
        } else {
          LabeledContent("Scope", value: "All sources")
        }
      }
      benchmarkReference
      if let traceID = execution.response?.traceID {
        PipelineGroup("Trace ID", tint: .indigo) {
          Text(verbatim: traceID).font(.caption.monospaced()).textSelection(.enabled)
        }
      }
      if !files.isEmpty {
        PipelineGroup("Imported Files", tint: .indigo) {
          ForEach(files, id: \.self) { path in
            Text(verbatim: path).font(.callout.monospaced()).textSelection(.enabled)
          }
        }
      }
    }
  }

  private func formattedBytes<T: BinaryInteger>(_ bytes: T) -> String {
    ByteCountFormatter.string(fromByteCount: Int64(bytes), countStyle: .file)
  }

  private func workflowMatchesBenchmark(_ workflow: PipelineWorkflow) -> Bool {
    (PipelineBenchmark.Reference.bundled + PipelineBenchmark.Catalog.bundled.references)
      .contains { $0.repository == workflow.repository && $0.revision == workflow.commit }
  }

  private func workflowLabel(
    _ workflow: PipelineWorkflow, recorded: Bool = false, showRepository: Bool = true
  ) -> some View {
    VStack(alignment: .leading, spacing: 3) {
      Text(verbatim: showRepository ? "\(workflow.repository) · \(workflow.name)" : workflow.name)
      Text("Run \(workflow.runID) · Attempt \(workflow.attempt)")
        .font(.caption.monospaced()).foregroundStyle(.secondary)
      if recorded {
        HStack(spacing: 5) {
          if workflowMatchesBenchmark(workflow) {
            Text("Pinned commit")
          } else {
            Text("Other commit")
          }
          Text(verbatim: String(workflow.commit.prefix(8))).monospaced()
        }
        .font(.caption).foregroundStyle(.secondary)
      }
    }
  }
}

struct PipelineIndexStage: View {
  let lexicalOnly: Bool

  var body: some View {
    PipelineGroup("Index Layout", tint: .indigo) {
      LabeledContent("Passages", value: "Local SQLite · documents")
      LabeledContent("Keyword index", value: "SQLite FTS5")
      LabeledContent("Chunk boundaries") { Text("Consecutive lines · up to 2,048 bytes") }
      if lexicalOnly {
        LabeledContent("Search mode", value: "BM25")
      } else {
        LabeledContent("Embedding storage", value: "Local SQLite · document_vectors")
      }
      Text(
        "Open a candidate in Ranking or a passage in Model Input to read its source and line range."
      )
      .foregroundStyle(.secondary)
    }
  }
}
