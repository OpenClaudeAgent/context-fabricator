import AppKit
import ComposableArchitecture
import DesktopFeature
import Foundation
import SwiftUI
import UniformTypeIdentifiers

struct ModelLibraryRuntimeControls: View {
  @Environment(\.locale) private var locale
  let store: StoreOf<ModelLibrary>
  let backendReady: Bool

  var body: some View {
    if backendReady, let runtime = store.runtime, runtime.state != .unavailable {
      ModelLibrarySection("Local Runtime") {
        VStack(alignment: .leading, spacing: 8) {
          HStack {
            if let engine = runtime.engine {
              HStack(spacing: 8) {
                Image(systemName: "cpu").accessibilityHidden(true)
                Text(verbatim: engine.name)
                  .accessibilityIdentifier("runtime-engine-name")
              }
            } else {
              Label("Inference engine", systemImage: "cpu")
            }
            Spacer()
            if store.runtimeRequestPending || runtime.state == .installing {
              ProgressView().controlSize(.small)
              Text("Installing…").foregroundStyle(.secondary)
            } else if runtime.state == .ready {
              if let engine = runtime.engine {
                Text("Build \(engine.build)")
                  .foregroundStyle(.secondary)
                  .monospacedDigit()
                  .accessibilityIdentifier("runtime-engine-build")
              } else {
                Text("Ready").foregroundStyle(.secondary)
              }
            } else {
              if runtime.canDownload == true {
                Button("Download Runtime") { store.send(.downloadRuntime) }
                  .buttonStyle(.borderedProminent)
              }
              if runtime.archiveBytes != nil {
                Button("Choose ZIP…", action: chooseRuntimeArchive)
              }
            }
          }
          if runtime.state != .ready, runtime.canDownload == true {
            Text("Source: GitHub Releases").font(.caption).foregroundStyle(.secondary)
          }
          if runtime.state == .availableForInstall || runtime.state == .failed,
            let plan = store.storagePlan?.runtime
          {
            if runtime.archiveBytes != nil {
              Text(
                "ZIP import peak: \(bytes(plan.localImport.peakBytes))"
                  + (plan.localImport.fits ? "" : " · Insufficient available space")
              )
              .font(.caption).foregroundStyle(.secondary)
            }
            if runtime.canDownload == true, let hosted = plan.hostedDownload {
              Text(
                "Download peak: \(bytes(hosted.peakBytes))"
                  + (hosted.fits ? "" : " · Insufficient available space")
              )
              .font(.caption).foregroundStyle(.secondary)
            }
          }
          if let archiveBytes = runtime.archiveBytes {
            Text("Runtime archive: \(bytes(archiveBytes))")
              .font(.caption).foregroundStyle(.secondary)
          }
          if let error = store.runtimeFeedback ?? runtime.error {
            Text(error).font(.caption).foregroundStyle(.secondary)
          }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
      }
    } else if backendReady, let error = store.runtimeStatusFeedback {
      Label(error, systemImage: "exclamationmark.circle")
        .font(.caption).foregroundStyle(.secondary)
    }
  }

  private func chooseRuntimeArchive() {
    let panel = NSOpenPanel()
    panel.allowedContentTypes = [.zip]
    panel.allowsMultipleSelection = false
    panel.canChooseDirectories = false
    panel.message = locale.localized("Choose the trusted runtime release ZIP.")
    if panel.runModal() == .OK, let url = panel.url {
      store.send(.installRuntime(url.path))
    }
  }

  private func bytes(_ count: Int64) -> String {
    count.formatted(.byteCount(style: .file).locale(locale))
  }
}

struct ModelLibraryIndexControls: View {
  @Environment(\.locale) private var locale
  let store: StoreOf<ModelLibrary>
  let confirmDeletion: () -> Void

  var body: some View {
    if let index = store.index {
      ModelLibrarySection("Embedding Index") {
        VStack(alignment: .leading, spacing: 10) {
          HStack {
            Text("Semantic indexing").accessibilityHidden(true)
            Spacer()
            Toggle(
              "Semantic indexing",
              isOn: Binding(
                get: { index.enabled },
                set: { store.send(.setIndexEnabled($0)) }
              )
            )
            .toggleStyle(.switch)
            .labelsHidden()
            .accessibilityIdentifier("embedding-index-enabled")
            .disabled(store.indexPending)
          }
          Divider()
          HStack {
            Text("Stored embeddings")
            Spacer()
            Button("Delete Index…", role: .destructive) { confirmDeletion() }
              .accessibilityIdentifier("embedding-index-delete")
              .disabled(store.indexPending)
          }
          if let removal = store.indexRemoval {
            let size = bytes(removal.value2.removedBytes)
            Text(
              "Removed \(removal.value2.removedVectors) vectors (\(size) of logical data). Disk space reclaimed may differ."
            )
            .font(.caption).foregroundStyle(.secondary)
          } else if let feedback = store.indexFeedback ?? store.indexStatusFeedback {
            Text(feedback).font(.caption).foregroundStyle(.secondary)
          }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
      }
    } else if let feedback = store.indexStatusFeedback ?? store.indexFeedback {
      Label(feedback, systemImage: "exclamationmark.circle")
        .font(.caption).foregroundStyle(.secondary)
    }
  }

  private func bytes(_ count: Int64) -> String {
    count.formatted(.byteCount(style: .file).locale(locale))
  }
}

struct ModelLibrarySection<Content: View>: View {
  let title: LocalizedStringKey
  let headingID: String?
  let content: Content

  init(_ title: LocalizedStringKey, headingID: String? = nil, @ViewBuilder content: () -> Content) {
    self.title = title
    self.headingID = headingID
    self.content = content()
  }

  var body: some View {
    VStack(alignment: .leading, spacing: 6) {
      Text(title)
        .font(.headline)
        .accessibilityAddTraits(.isHeader)
        .accessibilityIdentifier(headingID ?? "")
      content
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.background, in: .rect(cornerRadius: 8))
        .overlay {
          RoundedRectangle(cornerRadius: 8).strokeBorder(.quaternary)
            .allowsHitTesting(false)
        }
    }
  }
}
