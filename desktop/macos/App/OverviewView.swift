import AppKit
import ComposableArchitecture
import DesktopFeature
import LocalAPI
import SwiftUI

struct OverviewView: View {
  @Environment(\.locale) private var locale
  let store: StoreOf<Dashboard>

  private var readiness: Components.Schemas.AnswerReadiness? {
    guard store.connection == .ready else { return nil }
    return store.answers.currentReadiness
  }

  private var checking: Bool {
    store.connection == .connecting
      || (store.connection == .ready && readiness == nil && !store.answers.readinessUnavailable)
  }

  var body: some View {
    WorkspacePage {
      HStack(spacing: 12) {
        WorkspaceHeading(title: "Overview")
        Spacer(minLength: 8)
        primaryAction
          .buttonStyle(.borderedProminent)
          .fixedSize()
      }
      status
      if let repositories = readiness?.searchableRepositories, !repositories.isEmpty {
        searchableBranches(repositories)
      }
      if store.connection == .ready, let status = store.snapshot?.status {
        localStatus(status)
      }
    }
    .labeledContentStyle(WorkspaceRowStyle())
    .task(id: store.connection == .ready) {
      if store.connection == .ready { await store.send(.observeOverview).finish() }
    }
    .task(id: store.connection == .ready) {
      guard store.connection == .ready else { return }
      while !Task.isCancelled {
        await store.send(.answers(.readOverviewReadiness)).finish()
        do {
          try await Task.sleep(
            for: .seconds(store.answers.currentReadiness?.canAsk == true ? 8 : 2))
        } catch { return }
      }
    }
  }

  @ViewBuilder private var primaryAction: some View {
    switch store.connection {
    case .connecting, .ready:
      if store.answers.readinessUnavailable && store.connection == .ready {
        Button("Retry") { store.send(.answers(.readOverviewReadiness)) }
      } else {
        Button(resumeTitle) {
          store.send(.resumeOverview)
        }
        .disabled(readiness == nil)
        .accessibilityIdentifier("overview-resume-answers")
      }
    case .dataDirectoryInUse:
      if let app = otherInstance {
        Button("Show Running App") { _ = app.activate() }
      } else {
        restart
      }
    case .unavailable:
      restart
    }
  }

  private var resumeTitle: LocalizedStringKey {
    readiness?.canAsk == true ? "Ask a question" : "Continue in Answers"
  }

  private var status: some View {
    GroupBox {
      HStack(alignment: .center, spacing: 14) {
        Group {
          if checking || readiness?.waiting == true && readiness?.downloadProgress == nil {
            ProgressView().controlSize(.small)
          } else {
            Image(
              systemName: readiness?.canAsk == true
                ? "checkmark.circle.fill" : "exclamationmark.circle"
            )
            .foregroundStyle(readiness?.canAsk == true ? Color.green : Color.orange)
            .font(.title2)
          }
        }
        .frame(width: 28)
        .accessibilityHidden(true)
        VStack(alignment: .leading, spacing: 6) {
          title
            .font(.headline)
            .fixedSize(horizontal: false, vertical: true)
            .accessibilityIdentifier(
              store.connection.failureMessage == nil
                ? "overview-answer-status" : "backend-unavailable")
          if let repository = readiness?.repository {
            Text(verbatim: "\(repository.name) · \(repository.branch)")
              .foregroundStyle(.secondary)
              .lineLimit(1)
              .truncationMode(.middle)
          }
          if let count = readiness?.filesStaged {
            Text("Files collected: \(count)").foregroundStyle(.secondary)
          }
          if let detail = readiness?.detail ?? store.connection.failureMessage {
            Text(locale.localizedKey(detail)).foregroundStyle(.secondary)
          }
          if let progress = readiness?.downloadProgress {
            ProgressView(value: progress)
              .accessibilityLabel("Download progress")
          }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
      }
      .padding(10)
    }
  }

  private var title: Text {
    switch store.connection {
    case .connecting: Text("Connecting to the local backend")
    case .dataDirectoryInUse: Text("Context Fabricator is already open")
    case .unavailable: Text("Backend unavailable")
    case .ready:
      if let readiness {
        readiness.canAsk
          ? Text("Ready to answer") : Text(verbatim: locale.localizedKey(readiness.message ?? ""))
      } else {
        store.answers.readinessUnavailable
          ? Text("Couldn’t check answer readiness.") : Text("Checking answer readiness…")
      }
    }
  }

  private func searchableBranches(_ repositories: [Components.Schemas.AnswerReadinessRepository])
    -> some View
  {
    WorkspaceGroup(title: "Searchable branches") {
      VStack(spacing: 8) {
        ForEach(Array(repositories.enumerated()), id: \.element.id) { index, repository in
          if index > 0 { Divider() }
          HStack(spacing: 8) {
            Image(systemName: "arrow.triangle.branch").accessibilityHidden(true)
            Text(verbatim: repository.name).lineLimit(1).truncationMode(.middle)
            Spacer(minLength: 8)
            Text(verbatim: repository.branch)
              .foregroundStyle(.secondary)
              .lineLimit(1)
              .truncationMode(.middle)
          }
          .accessibilityElement(children: .combine)
          .accessibilityIdentifier("overview-branch-\(repository.id)")
        }
      }
    }
  }

  private func localStatus(_ status: Components.Schemas.Status) -> some View {
    WorkspaceGroup(title: "Local corpus") {
      VStack(spacing: 8) {
        LabeledContent("Searchable documents", value: status.indexedDocuments.formatted())
          .accessibilityIdentifier("searchable-documents")
        if let collected = status.collectedDocuments {
          Divider()
          LabeledContent("Collected documents", value: collected.formatted())
            .accessibilityIdentifier("collected-documents")
        }
        Divider()
        LabeledContent("Local backend") {
          Label("Connected", systemImage: "checkmark.circle")
            .foregroundStyle(.secondary)
            .accessibilityIdentifier("backend-ready")
        }
      }
    }
  }

  private var otherInstance: NSRunningApplication? {
    guard let id = Bundle.main.bundleIdentifier else { return nil }
    return NSRunningApplication.runningApplications(withBundleIdentifier: id).first {
      !$0.isTerminated && $0.processIdentifier != NSRunningApplication.current.processIdentifier
    }
  }

  private var restart: some View {
    Button("Restart backend") { store.send(.restart) }
  }
}
