import DesktopFeature
import SwiftUI

struct PipelineFixtureCatalog: View {
  let activeWorkflows: [PipelineWorkflow]
  let close: () -> Void
  let select: (String, PipelineWorkflow) -> Void

  var body: some View {
    let groups = Dictionary(grouping: PipelineBenchmark.Catalog.bundled.fixtureCases, by: \.suite)
    return VStack(alignment: .leading, spacing: 0) {
      HStack {
        Text("GitHub Benchmark Catalog").font(.title2.weight(.semibold))
        Spacer()
        Button("Done") { close() }.keyboardShortcut(.cancelAction)
      }
      .padding(16)
      Divider()
      ScrollView {
        VStack(alignment: .leading, spacing: 12) {
          Text("Replay benchmark runs using data included with the app.")
            .foregroundStyle(.secondary)
          ForEach(groups.keys.sorted(), id: \.self) { title in
            Text(verbatim: title).font(.headline)
            ForEach(groups[title] ?? []) { item in
              DisclosureGroup {
                VStack(alignment: .leading, spacing: 7) {
                  if let expected = item.expected { pipelineField("Expected answer", expected) }
                  Text(verbatim: item.oracle).font(.callout.monospaced()).textSelection(.enabled)
                  if let target = item.action {
                    if let workflow = activeWorkflows.first(where: {
                      $0.repository == target.repository && $0.runID == target.runID
                        && $0.attempt == target.attempt
                    }) {
                      Button("Use in Inspector") {
                        select(item.query, workflow)
                      }
                    } else {
                      Text("Enable the workflow run under Bundled Runs in Manage Sources.")
                        .foregroundStyle(.secondary)
                    }
                  }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
              } label: {
                Text(verbatim: item.query)
              }
              Divider()
            }
          }
        }
        .padding(16)
      }
    }
    .frame(width: 700, height: 550)
  }
}
