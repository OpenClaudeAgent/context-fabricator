import ComposableArchitecture
import DesktopFeature
import LocalAPI
import SwiftUI

struct AnswerScopePicker: View {
  @Environment(\.locale) private var locale
  let store: StoreOf<Answers>
  let backendReady: Bool

  @State private var presented = false
  @State private var query = ""

  private var selected: CodeSelection? {
    if let actions = store.actionsSelection {
      return .init(repositoryId: actions.repositoryId, branch: actions.branch)
    }
    if let history = store.historySelection {
      return .init(repositoryId: history.repositoryId, branch: history.branch)
    }
    return store.codeSelection
  }

  private func repositoryName(_ scope: CodeSelection) -> String {
    let repositories =
      store.codeRepositories + store.historyRepositories + store.actionsRepositories
    return repositories.first(where: { $0.repository.id == scope.repositoryId })?
      .repository.fullName ?? locale.localized("Repository \(scope.repositoryId)")
  }

  private var selectionLabel: String {
    selected.map { "\(repositoryName($0)) · \($0.branch)" } ?? locale.localized("All sources")
  }

  private var disabled: Bool {
    !backendReady || store.answerBusy || store.actionsBusy || store.historyBusy
  }

  var body: some View {
    HStack(spacing: 12) {
      Text("Search in").font(.callout.weight(.medium))
      Spacer(minLength: 4)
      Button {
        query = ""
        presented = true
      } label: {
        HStack(spacing: 7) {
          if let selected {
            Text(verbatim: repositoryName(selected))
              .lineLimit(1)
              .truncationMode(.middle)
            Text(verbatim: "·").foregroundStyle(.secondary).accessibilityHidden(true)
            Text(verbatim: selected.branch)
              .foregroundStyle(.secondary)
              .lineLimit(1)
              .truncationMode(.middle)
              .layoutPriority(1)
          } else {
            Text("All sources")
          }
          Image(systemName: "chevron.up.chevron.down")
            .imageScale(.small)
            .foregroundStyle(.secondary)
            .accessibilityHidden(true)
        }
      }
      .buttonStyle(.bordered)
      .disabled(disabled)
      .accessibilityLabel("Search in")
      .accessibilityValue(selectionLabel)
      .accessibilityIdentifier("answers-branch")
      .help(selectionLabel)
      .popover(isPresented: $presented, arrowEdge: .bottom) {
        AnswerScopeOptions(store: store, selected: selected, query: $query) { choice in
          store.send(.selectCode(choice))
          presented = false
        }
      }
    }
    .task(id: backendReady) {
      if backendReady { await store.send(.loadRepositories).finish() }
    }
    .onChange(of: disabled) { _, disabled in
      if disabled { presented = false }
    }
  }
}

struct AnswerScopeOptions: View {
  @Environment(\.locale) private var locale
  let store: StoreOf<Answers>
  let selected: CodeSelection?
  @Binding var query: String
  let choose: (CodeSelection?) -> Void

  @FocusState private var focused: Bool
  @State private var loading = true
  @State private var reload = 0

  private var terms: [String] { query.split(whereSeparator: \.isWhitespace).map(String.init) }

  var matches: [Components.Schemas.GitHubConfiguredRepository] {
    store.codeRepositories.filter { repository in
      let text = "\(repository.repository.fullName) \(repository.branch)"
      return terms.allSatisfy { text.localizedStandardContains($0) }
    }
  }

  var showsAll: Bool {
    let label = locale.localized("All sources")
    return terms.allSatisfy { label.localizedStandardContains($0) }
  }

  var body: some View {
    VStack(spacing: 8) {
      HStack(spacing: 8) {
        Image(systemName: "magnifyingglass")
          .foregroundStyle(.secondary)
          .accessibilityHidden(true)
        TextField("Filter repositories and branches", text: $query)
          .textFieldStyle(.plain)
          .focused($focused)
          .accessibilityIdentifier("answer-scope-filter")
          .onSubmit {
            if showsAll && matches.isEmpty {
              choose(nil)
            } else if !showsAll, matches.count == 1, let branch = matches.first {
              choose(selection(for: branch))
            }
          }
      }
      .padding(6)
      Divider()
      if showsAll {
        row(title: Text("All sources"), isSelected: selected == nil) { choose(nil) }
          .accessibilityIdentifier("answer-scope-all")
      }
      if matches.isEmpty {
        VStack(spacing: 8) {
          if loading {
            ProgressView("Loading repositories…").controlSize(.small)
          } else if store.repositoryFeedback != nil {
            Text("Couldn’t load repositories.").foregroundStyle(.secondary)
            Button("Retry") { reload += 1 }
          } else if terms.isEmpty {
            Text("No repositories added").foregroundStyle(.secondary)
          } else {
            Text("No matching branches").foregroundStyle(.secondary)
          }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
      } else {
        ScrollView {
          LazyVStack(spacing: 2) {
            ForEach(matches, id: \.repository.id) { repository in
              let scope = selection(for: repository)
              row(
                title: Text(verbatim: repository.repository.fullName), branch: repository.branch,
                isSelected: selected == scope
              ) { choose(scope) }
              .accessibilityIdentifier("answer-scope-branch-\(repository.repository.id)")
            }
          }
        }
      }
    }
    .padding(12)
    .frame(width: 360, height: 256)
    .defaultFocus($focused, true)
    .task(id: reload) {
      loading = true
      await store.send(.loadRepositories).finish()
      loading = false
    }
  }

  private func selection(for repository: Components.Schemas.GitHubConfiguredRepository)
    -> CodeSelection
  {
    .init(repositoryId: repository.repository.id, branch: repository.branch)
  }

  private func row(
    title: Text, branch: String? = nil, isSelected: Bool, choose: @escaping () -> Void
  ) -> some View {
    Button(action: choose) {
      HStack(spacing: 8) {
        Image(systemName: "checkmark")
          .foregroundStyle(Color.accentColor)
          .opacity(isSelected ? 1 : 0)
          .frame(width: 14)
          .accessibilityHidden(true)
        title.lineLimit(1).truncationMode(.middle)
        Spacer(minLength: 6)
        if let branch {
          Text(verbatim: branch)
            .font(.callout)
            .foregroundStyle(.secondary)
            .lineLimit(1)
            .truncationMode(.middle)
            .layoutPriority(1)
        }
      }
      .padding(8)
      .contentShape(Rectangle())
    }
    .buttonStyle(.plain)
    .accessibilityAddTraits(isSelected ? .isSelected : [])
  }
}
