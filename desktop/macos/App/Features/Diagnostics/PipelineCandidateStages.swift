import DesktopFeature
import LocalAPI
import SwiftUI

struct PipelineCandidateStages: View {
  enum Mode { case retrieval, ranking }
  private typealias Candidate = Components.Schemas.AnswerEvidenceCandidate

  let mode: Mode
  let answer: Components.Schemas.LocalAnswer
  let query: String
  @Binding var expandedRetrievalCandidate: Int?
  @Binding var selectedCandidate: Int?
  let showRanking: () -> Void
  let openModelSlot: (Int) -> Void
  @Environment(\.locale) private var locale

  private var review: Components.Schemas.AnswerEvidenceReview? { answer.evidenceReview }
  private var capture: Components.Schemas.AnswerPipeline? { review?.pipeline }

  var body: some View {
    switch mode {
    case .retrieval: retrieval
    case .ranking: ranking
    }
  }

  @ViewBuilder private var retrieval: some View {
    PipelineGroup("Request", tint: .blue) {
      pipelineField("Question", query)
      LabeledContent("Search mode", value: answer.mode.rawValue.uppercased())
      if let fallback = capture?.fallback {
        LabeledContent("BM25 fallback", value: fallback)
      }
    }
    if let review {
      PipelineGroup("Sources searched", tint: .blue) {
        ForEach(Array(review.searches.enumerated()), id: \.offset) { _, search in
          HStack(alignment: .center) {
            VStack(alignment: .leading, spacing: 2) {
              switch search.source {
              case .localPassages: Text("Local source passages")
              case .githubHistory: Text("GitHub history")
              case .githubActions: Text("GitHub Actions")
              }
              if let selection = search.selection {
                Text(verbatim: selection).font(.caption).foregroundStyle(.secondary)
              }
            }
            .lineLimit(1)
            Spacer()
            Text("\(search.candidateCount) candidates")
              .monospacedDigit().foregroundStyle(.secondary)
          }
          .frame(height: 39)
        }
      }
      retrievedCandidates(review)
    }
  }

  @ViewBuilder private func retrievedCandidates(_ review: Components.Schemas.AnswerEvidenceReview)
    -> some View
  {
    let candidates = review.candidates.enumerated().filter { $0.element.contextAdded != true }
    let expectedCount = review.searches.reduce(0) { $0 + $1.candidateCount }
    if expectedCount > 0 || !candidates.isEmpty {
      PipelineGroup("Retrieved Candidates", tint: .blue) {
        if candidates.count < expectedCount {
          Text("Captured \(candidates.count) of \(expectedCount) candidates")
            .font(.caption).foregroundStyle(.secondary)
        }
        LazyVStack(alignment: .leading, spacing: 2) {
          ForEach(candidates, id: \.offset) { index, candidate in
            let expanded = expandedRetrievalCandidate == index
            Button {
              expandedRetrievalCandidate = expanded ? nil : index
            } label: {
              HStack(spacing: 3) {
                Image(systemName: expanded ? "chevron.down" : "chevron.right")
                  .font(.caption2.weight(.semibold)).foregroundStyle(.secondary)
                  .frame(width: 14)
                candidateRow(candidate, selected: expanded)
              }
              .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityValue(Text(expanded ? "Expanded" : "Collapsed"))
            .accessibilityIdentifier("pipeline-retrieval-candidate-\(index)")
            if expanded {
              Button("View in Ranking") {
                selectedCandidate = index
                showRanking()
              }
              .frame(maxWidth: .infinity, alignment: .trailing)
              .accessibilityIdentifier("pipeline-retrieval-view-ranking-\(index)")
              candidateDetail(candidate)
            }
          }
        }
      }
    }
  }

  @ViewBuilder private var ranking: some View {
    if let candidates = review?.candidates, !candidates.isEmpty {
      let selected = selectedCandidate ?? candidates.startIndex
      let added = candidates.count { $0.contextAdded == true }
      if added > 0 {
        Text("\(candidates.count - added) retrieved · \(added) added to context")
          .font(.callout).foregroundStyle(.secondary)
          .accessibilityIdentifier("pipeline-ranking-provenance")
      }
      HStack(spacing: 12) {
        ScrollView {
          LazyVStack(alignment: .leading, spacing: 3) {
            ForEach(Array(candidates.enumerated()), id: \.offset) { index, candidate in
              Button {
                selectedCandidate = index
              } label: {
                candidateRow(candidate, selected: index == selected)
              }
              .buttonStyle(.plain)
              .accessibilityAddTraits(index == selected ? [.isSelected] : [])
              .accessibilityIdentifier("pipeline-ranking-candidate-\(index)")
            }
          }
          .padding(5)
        }
        .frame(minWidth: 260, idealWidth: 325, maxWidth: 365)
        .background(.quaternary.opacity(0.32), in: .rect(cornerRadius: 8))

        ScrollView {
          candidateDetail(candidates[selected])
        }
        .id(selected)
        .frame(maxWidth: .infinity, alignment: .leading)
      }
      .frame(maxHeight: .infinity)
    } else {
      ContentUnavailableView("No ranked candidates were captured.", systemImage: "list.number")
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
  }

  private func candidateRow(_ candidate: Candidate, selected: Bool) -> some View {
    HStack(alignment: .center, spacing: 8) {
      Group {
        if let rank = candidate.rank {
          Text("#\(rank)")
        } else if candidate.contextAdded == true {
          Image(systemName: "plus.circle").accessibilityLabel("Added to context")
        } else {
          Text(verbatim: "–").accessibilityLabel("Unranked")
        }
      }
      .font(.caption.monospacedDigit())
      .foregroundStyle(.secondary)
      .frame(width: 32, alignment: .trailing)
      VStack(alignment: .leading, spacing: 3) {
        Text(verbatim: pipelineFileName(candidate.location?.path ?? candidate.reference))
          .font(.callout.weight(.medium))
          .lineLimit(1)
          .truncationMode(.middle)
        HStack(spacing: 6) {
          candidateDecision(candidate)
            .lineLimit(1)
          if let first = candidate.startLine, let last = candidate.endLine {
            Text("L\(first)–\(last)").monospacedDigit().lineLimit(1)
          }
        }
        .font(.caption)
        .foregroundStyle(.secondary)
      }
      Spacer(minLength: 2)
      if let slot = candidate.slot {
        Text("Slot \(slot)")
          .font(.caption.monospacedDigit())
          .foregroundStyle(.secondary)
          .fixedSize()
      }
    }
    .padding(.horizontal, 7)
    .padding(.vertical, 6)
    .background(selected ? Color.accentColor.opacity(0.15) : .clear, in: .rect(cornerRadius: 6))
    .contentShape(Rectangle())
  }

  private func candidateDecision(_ candidate: Candidate) -> some View {
    let title: LocalizedStringKey
    let icon: String
    let color: Color
    switch candidate.disposition {
    case .candidateLimit: (title, icon, color) = ("Selection limit", "minus.circle", .secondary)
    case .passageUnavailable:
      (title, icon, color) = ("Unavailable", "exclamationmark.circle", .orange)
    case .fixtureExcluded: (title, icon, color) = ("Test fixture", "minus.circle", .secondary)
    case .contextLimit: (title, icon, color) = ("Input budget", "minus.circle", .secondary)
    case .noUsableDraft:
      (title, icon, color) = ("No usable draft", "exclamationmark.circle", .orange)
    case .notCited: (title, icon, color) = ("Uncited", "text.quote", .secondary)
    case .citationUnverified:
      (title, icon, color) = ("Citation rejected", "xmark.circle", .orange)
    case .citationVerified:
      (title, icon, color) = ("Citation verified", "checkmark.circle", .green)
    case .evidenceChanged:
      (title, icon, color) = ("Evidence changed", "exclamationmark.circle", .orange)
    }
    return Label(title, systemImage: icon)
      .labelStyle(PipelineHeadingStyle(tint: color))
  }

  private func candidateDetail(_ candidate: Candidate) -> some View {
    PipelineGroup("Candidate Details", tint: .blue) {
      if candidate.contextAdded == true {
        Label("Added to context", systemImage: "plus.circle")
          .foregroundStyle(.blue)
      }
      candidateDecision(candidate)
      Text(candidate.disposition.explanation(in: locale)).foregroundStyle(.secondary)
      Text(verbatim: candidate.location?.path ?? candidate.reference)
        .font(.callout.monospaced())
        .textSelection(.enabled)
      if let location = candidate.location {
        Text("Lines \(location.startLine)–\(location.endLine)")
          .font(.caption.monospacedDigit())
          .foregroundStyle(.secondary)
      }
      candidateRankingSignals(candidate)
      HStack {
        if let location = candidate.location, let url = URL(string: location.fileUrl),
          url.host != "benchmark.invalid"
        {
          Link("Open source", destination: url)
        }
        if let slot = candidate.slot,
          answer.modelContext?.sources.contains(where: { $0.slot == slot }) == true
        {
          Button("Open model slot \(slot)") {
            openModelSlot(slot)
          }
          .accessibilityIdentifier("pipeline-ranking-open-model-slot")
        }
      }
      if let text = candidate.text ?? candidate.preview { pipelineExcerpt(text) }
      if let revision = candidate.revision {
        Text(verbatim: revision).font(.caption.monospaced()).textSelection(.enabled)
      }
      if let location = candidate.location {
        Text("Bytes \(location.startByte)–\(location.endByte) · blob \(location.blob)")
          .font(.caption).foregroundStyle(.secondary).textSelection(.enabled)
      }
    }
  }

  @ViewBuilder private func candidateRankingSignals(_ candidate: Candidate) -> some View {
    if let fusion = capture?.fusion {
      Text(
        "Reciprocal rank fusion · offset \(fusion.rankOffset) · vector weight \(fusion.denseWeight.formatted())"
      )
      .font(.caption)
      .foregroundStyle(.secondary)
      if let rank = candidate.fusionRank,
        let fused = fusion.candidates.first(where: { $0.finalRank == rank })
      {
        HStack(spacing: 6) {
          if let lexical = fused.lexicalRank { Text("BM25 #\(lexical)") }
          if let dense = fused.denseRank { Text("Vector #\(dense)") }
          Text("Fusion \(fused.score.formatted(.number.precision(.fractionLength(5))))")
          if fused.lexicalPromoted { Text("Keyword promotion") }
        }
        .font(.caption).foregroundStyle(.secondary)
      }
    }
  }
}
