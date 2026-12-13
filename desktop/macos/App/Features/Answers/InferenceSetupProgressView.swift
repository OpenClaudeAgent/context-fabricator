import Foundation
import LocalAPI
import SwiftUI

struct InferenceSetupProgressView: View {
  @Environment(\.locale) private var locale
  let status: Components.Schemas.InferenceSetupStatus
  let profiles: [Components.Schemas.ModelDownload]
  let fallbackAnswerProfile: String?
  let fallbackEmbeddingProfile: String?
  let inProgress: Bool

  var body: some View {
    let selected = status.selection?.answerProfile ?? fallbackAnswerProfile
    let downloading = status.phase == .answerWeights || status.phase == .embeddingWeights
    let stopped = status.phase == .failed || status.phase == .interrupted
    let isEmbedding =
      status.phase == .embeddingWeights
      || (stopped && status.answerReady && status.selection?.embedding == true)
    let activeProfile =
      isEmbedding
      ? (status.selection?.embeddingProfile ?? fallbackEmbeddingProfile)
      : selected
    let model = profiles.first { $0.profile == activeProfile }
    VStack(alignment: .leading, spacing: 10) {
      Text(modelLabel(activeProfile, model: model)).font(.headline)
        .accessibilityIdentifier("setup-active-model")
      if let model, downloading || (stopped && model.state == .paused) {
        downloadProgress(for: model, isEmbedding: isEmbedding)
      } else if inProgress && status.phase != .waitingForArchive {
        ProgressView(statusText(status)).progressViewStyle(.linear)
      } else {
        Text(statusText(status)).font(.callout).foregroundStyle(.secondary)
      }
    }
  }

  private func downloadProgress(
    for model: Components.Schemas.ModelDownload, isEmbedding: Bool
  ) -> some View {
    VStack(alignment: .leading, spacing: 8) {
      HStack(alignment: .firstTextBaseline) {
        Text(transferLabel(model, isEmbedding: isEmbedding))
        Spacer(minLength: 12)
        if model.showsTransferBytes {
          Text("\(bytes(model.downloadedBytes)) of \(bytes(model.totalBytes))")
            .monospacedDigit()
            .accessibilityIdentifier("setup-progress-bytes")
        }
      }
      .font(.callout)
      if model.state == .installing || model.state == .pausing || model.state == .notInstalled {
        ModelTransferProgress(model: model)
          .accessibilityIdentifier("setup-download-progress")
      }
      if let source = model.source, let url = URL(string: source.url) {
        Link(destination: url) { Label(source.label, systemImage: "globe") }
          .font(.caption)
          .accessibilityIdentifier("setup-download-source")
      }
    }
    .padding(12)
    .background(.quaternary, in: .rect(cornerRadius: 8))
  }

  private func transferLabel(_ model: Components.Schemas.ModelDownload, isEmbedding: Bool) -> String
  {
    switch model.state {
    case .notInstalled: locale.localized("Preparing download…")
    case .installing:
      switch model.installationStage {
      case .verifying: locale.localized("Verifying model file…")
      case .preparing: locale.localized("Preparing download…")
      case .transferring, .none:
        isEmbedding
          ? locale.localized("Downloading embeddings")
          : locale.localized("Downloading answer model")
      }
    case .pausing: locale.localized("Pausing download…")
    case .paused: locale.localized("Download paused")
    case .interrupted: locale.localized("Download interrupted")
    case .failed: locale.localized("Download failed")
    case .installed: locale.localized("Download complete")
    }
  }

  private func modelLabel(
    _ profile: String?, model: Components.Schemas.ModelDownload?
  ) -> String {
    guard let profile, !profile.isEmpty else { return locale.localized("Preparing model…") }
    return model?.label ?? profile
  }

  private func bytes(_ count: Int64) -> String {
    count.formatted(.byteCount(style: .file).locale(locale))
  }

  private func statusText(_ status: Components.Schemas.InferenceSetupStatus) -> String {
    switch status.phase {
    case .waitingForArchive: locale.localized("Choose the runtime ZIP again to continue setup.")
    case .runtime: locale.localized("Setting up the runtime…")
    case .answerWeights: locale.localized("Downloading answer weights…")
    case .activatingAnswer: locale.localized("Activating the answer model…")
    case .embeddingWeights: locale.localized("Downloading embedding weights…")
    case .completed:
      status.answerReady
        ? locale.localized("Setup completed. Answers are ready.")
        : locale.localized("Setup completed.")
    case .failed:
      status.answerReady
        ? locale.localized("Setup stopped. Answers are ready.")
        : locale.localized("Setup failed.")
    case .interrupted:
      status.answerReady
        ? locale.localized("Setup interrupted. Answers are ready.")
        : locale.localized("Setup interrupted.")
    }
  }
}
