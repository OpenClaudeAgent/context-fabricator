import LocalAPI
import SwiftUI

struct PipelineQuestionPicker: View {
  struct Entry: Identifiable {
    struct ID: Hashable {
      let source: Components.Schemas.BenchmarkReference?
      let query: String
    }

    let question: PipelineBenchmark.Question
    let reference: PipelineBenchmark.Reference?

    var id: ID { ID(source: reference?.source, query: question.query) }

    func matches(_ terms: [String]) -> Bool {
      let searchableText = [
        question.title, question.query, reference?.repository, reference?.title,
      ].compactMap { $0 }.joined(separator: " ")
      return terms.allSatisfy { searchableText.localizedStandardContains($0) }
    }
  }

  let entries: [Entry]
  let select: (Entry) -> Void
  let openReplayCatalog: () -> Void

  @State private var search = ""
  @FocusState private var searchFocused: Bool

  var body: some View {
    let terms = search.split(whereSeparator: \.isWhitespace).map(String.init)
    let matches = terms.isEmpty ? entries : entries.filter { $0.matches(terms) }
    VStack(spacing: 0) {
      TextField("Search questions", text: $search)
        .textFieldStyle(.roundedBorder)
        .focused($searchFocused)
        .onSubmit {
          if matches.count == 1, let entry = matches.first { select(entry) }
        }
        .padding(12)
        .accessibilityIdentifier("pipeline-question-filter")
      Divider()
      if matches.isEmpty {
        ContentUnavailableView("No matching questions", systemImage: "magnifyingglass")
          .frame(maxWidth: .infinity, maxHeight: .infinity)
          .accessibilityIdentifier("pipeline-questions-no-matches")
      } else {
        List(matches) { entry in
          Button {
            select(entry)
          } label: {
            questionLabel(entry)
              .contentShape(Rectangle())
          }
          .buttonStyle(.plain)
          .accessibilityIdentifier("benchmark-case-\(entry.question.title)")
        }
        .listStyle(.inset)
      }
      Divider()
      Button("GitHub Replay Questions…", action: openReplayCatalog)
        .frame(maxWidth: .infinity, alignment: .trailing)
        .padding(12)
    }
    .frame(width: 540, height: 420)
    .defaultFocus($searchFocused, true)
  }

  private func questionLabel(_ entry: Entry) -> some View {
    VStack(alignment: .leading, spacing: 3) {
      HStack {
        Text(verbatim: entry.question.title).fontWeight(.medium)
        Spacer(minLength: 12)
        if let reference = entry.reference {
          Text(verbatim: reference.repository)
            .font(.caption)
            .foregroundStyle(.secondary)
            .truncationMode(.middle)
        }
      }
      Text(verbatim: entry.question.query)
        .font(.callout)
        .foregroundStyle(.secondary)
    }
    .lineLimit(1)
    .frame(maxWidth: .infinity, alignment: .leading)
    .padding(.vertical, 4)
    .help(entry.question.query)
  }
}
