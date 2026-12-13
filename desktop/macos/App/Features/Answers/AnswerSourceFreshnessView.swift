import LocalAPI
import SwiftUI

struct AnswerSourceFreshnessView: View {
  @Environment(\.locale) private var locale
  @State private var showingSources = false

  let freshness: Components.Schemas.AnswerSourceFreshness
  let isScoped: Bool
  let retryPending: Bool
  let feedback: String?
  let showRepositorySettings: (() -> Void)?
  let retry: (Components.Schemas.AnswerReadinessRepository) -> Void

  var body: some View {
    VStack(alignment: .leading, spacing: 4) {
      if freshness.sources.count > 1 {
        HStack(spacing: 10) {
          Label(summary, systemImage: "tray.2")
            .foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)
            .accessibilityIdentifier("answer-source-summary")
          Spacer(minLength: 4)
          Button("Source Details…") { showingSources = true }
            .controlSize(.small)
            .popover(isPresented: $showingSources, arrowEdge: .bottom) {
              ScrollView {
                VStack(alignment: .leading, spacing: 10) {
                  ForEach(freshness.sources, id: \.repository.id) { source in
                    if source.repository.id != freshness.sources.first?.repository.id { Divider() }
                    sourceRow(source, nameVisible: true)
                  }
                }
                .padding(14)
              }
              .frame(width: 480, height: min(300, CGFloat(freshness.sources.count) * 60 + 16))
            }
        }
        .frame(minHeight: 28)
      } else if let source = freshness.sources.first {
        sourceRow(source, nameVisible: !isScoped)
      }
      if let feedback {
        Label(locale.localizedKey(feedback), systemImage: "exclamationmark.circle")
          .foregroundStyle(.red)
      }
    }
    .font(.callout)
  }

  private var summary: String {
    var parts = [locale.localized("GitHub branches") + " · " + freshness.sources.count.formatted()]
    if freshness.updating > 0 {
      parts.append(locale.localized("Refreshing") + " · " + freshness.updating.formatted())
    }
    if freshness.needsAttention > 0 {
      parts.append(
        locale.localized("Needs attention") + " · " + freshness.needsAttention.formatted())
    }
    return parts.joined(separator: " / ")
  }

  private func sourceRow(_ source: Components.Schemas.AnswerSourceStatus, nameVisible: Bool)
    -> some View
  {
    HStack(spacing: 10) {
      Image(systemName: symbol(source.state))
        .foregroundStyle(color(source.state))
        .accessibilityHidden(true)
      VStack(alignment: .leading, spacing: 2) {
        if nameVisible {
          Text(verbatim: "\(source.repository.name) · \(source.repository.branch)")
            .fontWeight(.medium)
            .lineLimit(1)
            .truncationMode(.middle)
        }
        Text(verbatim: title(source.state) + detail(source))
          .foregroundStyle(color(source.state))
          .fixedSize(horizontal: false, vertical: true)
          .accessibilityIdentifier("answer-source-status-\(source.repository.id)")
      }
      Spacer(minLength: 4)
      if source.canRetry {
        Button("Retry") { retry(source.repository) }
          .controlSize(.small)
          .disabled(retryPending)
          .accessibilityIdentifier("answer-source-retry-\(source.repository.id)")
      } else if let showRepositorySettings {
        Button("Repository Settings…", action: showRepositorySettings)
          .controlSize(.small)
      }
    }
    .frame(minHeight: 28)
  }

  private func detail(_ source: Components.Schemas.AnswerSourceStatus) -> String {
    if let commit = source.commit {
      let hash = String(commit.prefix(10))
      if source.state != .ready { return " · " + locale.localized("Using local copy") + " " + hash }
      if let time = source.publishedAtMs {
        let date = Date(timeIntervalSince1970: Double(time) / 1_000)
        let age =
          Date.now.timeIntervalSince(date) < 60
          ? locale.localized("Just now")
          : date.formatted(
            .relative(presentation: .numeric, unitsStyle: .abbreviated).locale(locale))
        return " · " + hash + " · " + age
      }
      return " · " + hash
    }
    if let count = source.stagedFiles, count > 0 {
      return " · " + locale.localized("Files prepared") + " "
        + count.formatted(.number.locale(locale))
    }
    return ""
  }

  private func title(_ state: Components.Schemas.AnswerSourceStatus.statePayload) -> String {
    switch state {
    case .preparing: locale.localized("Preparing local copy")
    case .ready: locale.localized("Local copy indexed")
    case .refreshing: locale.localized("Refreshing")
    case .waiting: locale.localized("Retry scheduled")
    case .failed: locale.localized("Refresh failed")
    case .unavailable: locale.localized("Read access required")
    case .empty: locale.localized("This branch has no searchable files.")
    }
  }

  private func symbol(_ state: Components.Schemas.AnswerSourceStatus.statePayload) -> String {
    switch state {
    case .preparing, .refreshing: "arrow.trianglehead.clockwise"
    case .ready: "checkmark.circle"
    case .waiting: "clock"
    case .failed, .unavailable, .empty: "exclamationmark.circle"
    }
  }

  private func color(_ state: Components.Schemas.AnswerSourceStatus.statePayload) -> Color {
    switch state {
    case .ready: .green
    case .failed, .unavailable, .empty: .orange
    default: .secondary
    }
  }
}
