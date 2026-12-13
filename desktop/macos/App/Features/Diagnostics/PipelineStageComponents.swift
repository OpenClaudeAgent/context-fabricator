import SwiftUI

struct PipelineHeadingStyle: LabelStyle {
  var tint: Color

  func makeBody(configuration: Configuration) -> some View {
    HStack(spacing: 8) {
      configuration.icon.foregroundStyle(tint)
      configuration.title
    }
  }
}

struct PipelineGroup<Content: View>: View {
  var title: LocalizedStringKey
  var tint: Color
  var content: Content

  init(_ title: LocalizedStringKey, tint: Color, @ViewBuilder content: () -> Content) {
    self.title = title
    self.tint = tint
    self.content = content()
  }

  var body: some View {
    VStack(alignment: .leading, spacing: 9) {
      Text(title).font(.headline).foregroundStyle(tint).accessibilityAddTraits(.isHeader)
      content
    }
    .labeledContentStyle(PipelineMetadataStyle())
    .padding(14)
    .frame(maxWidth: .infinity, alignment: .leading)
    .background(.quaternary.opacity(0.36), in: .rect(cornerRadius: 9))
  }
}

private struct PipelineMetadataStyle: LabeledContentStyle {
  func makeBody(configuration: Configuration) -> some View {
    HStack(alignment: .firstTextBaseline, spacing: 12) {
      configuration.label
        .foregroundStyle(.secondary)
        .frame(width: 190, alignment: .leading)
      configuration.content
      Spacer(minLength: 0)
    }
  }
}

func pipelineField(_ name: LocalizedStringKey, _ value: String) -> some View {
  VStack(alignment: .leading, spacing: 4) {
    Text(name).font(.headline)
    Text(verbatim: value).textSelection(.enabled)
  }
}

func pipelineExcerpt(_ text: String) -> some View {
  Text(verbatim: text)
    .font(.callout.monospaced())
    .textSelection(.enabled)
    .frame(maxWidth: .infinity, alignment: .leading)
    .padding(9)
    .background(.quaternary.opacity(0.35), in: .rect(cornerRadius: 6))
}

func pipelineFileName(_ path: String) -> String {
  path.split(separator: "/").last.map(String.init) ?? path
}
