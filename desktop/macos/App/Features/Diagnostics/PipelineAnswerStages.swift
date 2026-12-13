import AppKit
import DesktopFeature
import LocalAPI
import SwiftUI

struct PipelineModelInputStage: View {
  let answer: Components.Schemas.LocalAnswer
  @Binding var expandedModelSlots: Set<Int>

  var body: some View {
    if let modelContext = answer.modelContext {
      ForEach(modelContext.sources, id: \.slot) { source in
        modelInputSlot(source)
      }
    } else {
      Text("No model input was captured for this request.").foregroundStyle(.secondary)
    }
    if let input = answer.evidenceReview?.pipeline?.completionInput {
      HStack(alignment: .top) {
        DisclosureGroup("Exact completion input") { pipelineExcerpt(input) }
        Button("Copy prompt", systemImage: "document.on.document") {
          NSPasteboard.general.clearContents()
          NSPasteboard.general.setString(input, forType: .string)
        }
        .labelStyle(.iconOnly)
        .help("Copy prompt")
      }
    }
  }

  private func modelInputSlot(_ source: Components.Schemas.AnswerModelSource) -> some View {
    let expanded = expandedModelSlots.contains(source.slot)
    return VStack(alignment: .leading, spacing: 9) {
      Button {
        if expanded {
          expandedModelSlots.remove(source.slot)
        } else {
          expandedModelSlots.insert(source.slot)
        }
      } label: {
        HStack {
          Image(systemName: expanded ? "chevron.down" : "chevron.right")
            .font(.caption2.weight(.semibold))
            .foregroundStyle(.secondary)
            .frame(width: 12)
          Text("Slot \(source.slot)").font(.callout.weight(.semibold))
          if let path = source.parts.first?.path {
            Text(verbatim: pipelineFileName(path))
              .foregroundStyle(.secondary)
              .lineLimit(1)
              .truncationMode(.middle)
          }
          Spacer()
          if let part = source.parts.first, let first = part.startLine, let last = part.endLine {
            Text("L\(first)–\(last)").font(.caption.monospacedDigit()).foregroundStyle(
              .secondary)
          }
        }
        .contentShape(Rectangle())
      }
      .buttonStyle(.plain)
      .accessibilityValue(Text(expanded ? "Expanded" : "Collapsed"))
      .accessibilityIdentifier("answer-pipeline-input-slot-\(source.slot)")

      if expanded {
        ForEach(Array(source.parts.enumerated()), id: \.offset) { _, part in
          if let path = part.path { Text(verbatim: path).textSelection(.enabled) }
          if let first = part.startLine, let last = part.endLine {
            Text("Lines \(first)–\(last)").font(.caption).foregroundStyle(.secondary)
          }
          pipelineExcerpt(part.text).accessibilityIdentifier("answer-pipeline-input-\(source.slot)")
        }
      }
    }
    .padding(12)
    .frame(maxWidth: .infinity, alignment: .leading)
    .background(.quaternary.opacity(0.32), in: .rect(cornerRadius: 8))
    .id(source.slot)
  }
}

struct PipelineGenerationStage: View {
  let answer: Components.Schemas.LocalAnswer
  @Environment(\.locale) private var locale

  var body: some View {
    LabeledContent("Generation profile", value: answer.model)
    if let draft = answer.evidenceReview?.pipeline?.draft {
      Text(
        verbatim: draft.answer.isEmpty
          ? locale.localized("The model returned an empty draft.") : draft.answer
      )
      .textSelection(.enabled)
      .accessibilityIdentifier("answer-pipeline-draft")
      ForEach(Array(draft.citations.enumerated()), id: \.offset) { _, citation in
        Text("Proposed citation · slot \(citation.passage)").font(.headline)
        pipelineExcerpt(citation.quote)
      }
    } else {
      Text("No draft was captured for this request.").foregroundStyle(.secondary)
    }
  }
}

struct PipelineVerificationStage<Reference: View>: View {
  let answer: Components.Schemas.LocalAnswer
  @ViewBuilder let benchmarkReference: Reference
  @Environment(\.locale) private var locale

  var body: some View {
    Text("The backend checks each quote against its indexed source.")
      .foregroundStyle(.secondary)
    benchmarkReference
    PipelineGroup("Outcome", tint: answer.outcome == .answered ? .green : .orange) {
      if answer.outcome == .answered {
        Label("Published", systemImage: "checkmark.circle").foregroundStyle(.green)
        if let text = answer.text { pipelineField("Final answer", text) }
      } else {
        Label("Insufficient evidence", systemImage: "exclamationmark.circle")
          .foregroundStyle(.orange).accessibilityIdentifier("answer-pipeline-withheld")
        if let review = answer.evidenceReview {
          Text(review.explanation(in: locale)).accessibilityIdentifier("answer-pipeline-reason")
        }
      }
    }
    PipelineResultCitations(answer: answer)
  }
}
