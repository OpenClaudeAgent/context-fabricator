import DesktopFeature
import SwiftUI

struct PipelineWorkflowTable: View {
  struct Repository: Identifiable {
    let id: String
    let name: String
    var revision: String?
    let runs: [PipelineWorkflow]
    var action: LocalizedStringKey?
    var refresh: (() -> Void)?
  }

  let repositories: [Repository]
  let emptyMessage: LocalizedStringKey
  let activity: (PipelineWorkflow) -> Binding<Bool>
  @State private var selection: Repository.ID?

  private var selectedRepository: Repository? {
    repositories.first { $0.id == selection } ?? repositories.first
  }

  var body: some View {
    HSplitView {
      List(
        selection: Binding<Repository.ID?>(
          get: { selectedRepository?.id }, set: { selection = $0 })
      ) {
        ForEach(repositories) { repository in
          VStack(alignment: .leading, spacing: 3) {
            Text(verbatim: repository.name).truncationMode(.middle)
            if let revision = repository.revision {
              Text(verbatim: revision).font(.caption.monospaced()).foregroundStyle(.secondary)
            }
          }
          .lineLimit(1)
          .padding(.vertical, 3)
          .tag(repository.id)
          .help(repository.name)
        }
      }
      .listStyle(.inset)
      .frame(minWidth: 144, idealWidth: 170, maxWidth: 198)

      if let repository = selectedRepository {
        VStack(spacing: 0) {
          HStack {
            Text(verbatim: repository.name)
              .font(.headline)
              .lineLimit(1)
              .truncationMode(.middle)
            Spacer(minLength: 8)
            if let action = repository.action, let refresh = repository.refresh {
              Button(action, action: refresh)
                .accessibilityIdentifier("pipeline-download-actions-\(repository.id)")
            }
          }
          .padding(12)
          Divider()
          if repository.runs.isEmpty {
            ContentUnavailableView(emptyMessage, systemImage: "play.rectangle")
              .frame(maxWidth: .infinity, maxHeight: .infinity)
          } else {
            runs(repository.runs)
          }
        }
        .frame(minWidth: 310, maxWidth: .infinity, maxHeight: .infinity)
      }
    }
  }

  private func runs(_ workflows: [PipelineWorkflow]) -> some View {
    Table(workflows) {
      TableColumn("Workflow Runs") { (run: PipelineWorkflow) in
        Text(verbatim: run.name).lineLimit(1).help(run.name)
      }
      .width(min: 80, ideal: 112)
      TableColumn("Run / attempt") { (run: PipelineWorkflow) in
        let identifier = "\(run.runID) · \(run.attempt)"
        Text(verbatim: identifier)
          .font(.caption.monospacedDigit())
          .lineLimit(1)
          .help(identifier)
      }
      .width(min: 100, ideal: 117, max: 145)
      TableColumn("Commit") { (run: PipelineWorkflow) in
        Text(verbatim: String(run.commit.prefix(8)))
          .font(.caption.monospaced())
          .help(run.commit)
      }
      .width(62)
      TableColumn("Status") { (run: PipelineWorkflow) in
        Toggle(run.name, isOn: activity(run))
          .toggleStyle(.switch)
          .controlSize(.small)
          .labelsHidden()
          .frame(maxWidth: .infinity, alignment: .trailing)
          .accessibilityLabel(Text(verbatim: "\(run.repository) · \(run.name)"))
          .accessibilityIdentifier("pipeline-active-workflow-\(run.id)")
      }
      .width(58)
    }
    .alternatingRowBackgrounds(.disabled)
    .accessibilityIdentifier("pipeline-workflow-table")
  }
}
