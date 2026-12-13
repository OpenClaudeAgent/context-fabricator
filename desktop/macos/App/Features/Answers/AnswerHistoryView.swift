import ComposableArchitecture
import DesktopFeature
import LocalAPI
import SwiftUI

struct AnswerHistoryView: View {
  @Environment(\.locale) private var locale
  @Environment(\.dismiss) private var dismiss
  enum Pane: Hashable { case session, saved }

  let store: StoreOf<AnswerHistory>
  let answers: StoreOf<Answers>
  let showSettings: () -> Void
  let showTrace: (String) -> Void
  @State private var pane: Pane
  @State private var sessionID: String?
  @State private var savedID: Int64?

  init(
    store: StoreOf<AnswerHistory>, answers: StoreOf<Answers>, initialPane: Pane? = nil,
    showSettings: @escaping () -> Void, showTrace: @escaping (String) -> Void
  ) {
    self.store = store
    self.answers = answers
    self.showSettings = showSettings
    self.showTrace = showTrace
    let preferred: Pane =
      !answers.sessionQuestions.isEmpty && store.confirmed?.enabled != true
      ? .session : .saved
    _pane = State(initialValue: initialPane ?? preferred)
    _sessionID = State(initialValue: answers.sessionQuestions.first?.id)
    _savedID = State(initialValue: store.selected?.id)
  }

  private var sheetSize: CGSize {
    let visible = NSScreen.main?.visibleFrame.size ?? CGSize(width: 1024, height: 768)
    return CGSize(width: min(840, visible.width - 40), height: min(580, visible.height - 40))
  }

  var body: some View {
    VStack(alignment: .leading, spacing: 12) {
      HStack {
        Text("Answer History").font(.title2.bold())
        Spacer()
        Button("Done") { dismiss() }.keyboardShortcut(.cancelAction)
      }
      Picker("History type", selection: $pane) {
        Text("This Session").tag(Pane.session)
        Text("Saved").tag(Pane.saved)
      }
      .pickerStyle(.segmented)
      .labelsHidden()
      .fixedSize()
      .accessibilityIdentifier("answer-history-type")

      Group {
        switch pane {
        case .session: sessionHistory
        case .saved: savedHistory
        }
      }
      .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
    .padding(20)
    .frame(width: sheetSize.width, height: sheetSize.height)
    .task {
      answers.send(.loadRepositories)
      await store.send(.loadSettings).finish()
      if store.confirmed?.enabled != false && store.entries.isEmpty {
        await store.send(.reload).finish()
      }
    }
    .onChange(of: pane) { answers.send(.resume(.cancel)) }
    .onChange(of: answers.sessionQuestions.map(\.id)) {
      if pane == .session, !answers.sessionQuestions.contains(where: { $0.id == sessionID }) {
        sessionID = answers.sessionQuestions.first?.id
        answers.send(.resume(.cancel))
      }
    }
    .onChange(of: store.selected?.id) {
      if pane == .saved, store.selected == nil && !store.loadingDetail {
        answers.send(.resume(.cancel))
      }
    }
    .onChange(of: answers.resume?.phase) {
      if answers.resume?.phase == .applied { dismiss() }
    }
    .onDisappear {
      answers.send(.resume(.cancel))
      store.send(.discardCachedEntries)
    }
  }

  @ViewBuilder private var sessionHistory: some View {
    if answers.sessionQuestions.isEmpty {
      placeholder(
        "No Questions This Session", icon: "bubble.left.and.text.bubble.right",
        description: "Submit a question in Answers to see it here.")
    } else {
      VStack(alignment: .leading, spacing: 10) {
        Text("Recent questions from this app session. They disappear when you quit.")
          .font(.callout).foregroundStyle(.secondary)
        split {
          ForEach(answers.sessionQuestions) { entry in
            row(
              question: entry.text, subtitle: sessionOutcome(entry),
              selected: sessionID == entry.id,
              identifier: "session-question-\(entry.id)"
            ) {
              answers.send(.resume(.cancel))
              sessionID = entry.id
            }
          }
        } detail: {
          if let entry = answers.sessionQuestions.first(where: { $0.id == sessionID }) {
            answerDetail(
              question: entry.text, scope: entry.scope, answer: entry.answer,
              traceID: entry.traceID,
              repositoryName: entry.repositoryName, feedback: entry.feedback)
          } else {
            PanelPrompt()
          }
        }
        if store.confirmed?.enabled == false {
          HStack {
            Text("Saving history is off.").foregroundStyle(.secondary)
            Spacer()
            settingsButton
          }
        }
      }
    }
  }

  @ViewBuilder private var savedHistory: some View {
    if store.confirmed?.enabled == false {
      placeholder(
        "Saving History Is Off", icon: "clock",
        description: "Enable answer history to keep questions and answers after quitting.",
        showsSettings: true)
    } else if let feedback = store.feedback ?? store.settingsFeedback, store.entries.isEmpty,
      store.confirmed == nil || store.feedback != nil
    {
      Label(locale.localizedKey(feedback), systemImage: "exclamationmark.circle")
        .foregroundStyle(.secondary)
    } else if store.confirmed == nil || (store.loading && store.entries.isEmpty) {
      LoadingStateView("Loading history…")
    } else if store.entries.isEmpty {
      placeholder(
        "No saved answers.", icon: "clock", description: "New completed questions will appear here."
      )
    } else {
      split {
        ForEach(store.entries, id: \.id) { entry in
          row(
            question: entry.question, subtitle: date(entry.completedAtMs),
            selected: savedID == entry.id,
            identifier: "saved-answer-\(entry.id)"
          ) {
            answers.send(.resume(.cancel))
            savedID = entry.id
            store.send(.select(entry.id))
          }
        }
        if store.nextBeforeId != nil {
          Button("Load More") { store.send(.loadMore) }
            .disabled(store.loading)
            .frame(maxWidth: .infinity)
        }
      } detail: {
        if store.loadingDetail {
          LoadingStateView("Loading saved answer…")
        } else if let entry = store.selected {
          answerDetail(
            question: entry.question, scope: entry.scope, answer: entry.answer,
            traceID: entry.traceId,
            completedAt: entry.completedAtMs, identifier: "saved-answer-question")
        } else if let feedback = store.feedback {
          Label(locale.localizedKey(feedback), systemImage: "exclamationmark.circle")
            .foregroundStyle(.secondary)
        } else {
          PanelPrompt()
        }
      }
    }
  }

  private func split<ListContent: View, Detail: View>(
    @ViewBuilder rows: () -> ListContent, @ViewBuilder detail: () -> Detail
  ) -> some View {
    HSplitView {
      ScrollView {
        LazyVStack(alignment: .leading, spacing: 4, content: rows).padding(6)
      }
      .frame(minWidth: 165, idealWidth: 225, maxWidth: 265)
      detail().frame(minWidth: 305, maxWidth: .infinity, maxHeight: .infinity)
    }
    .background(.quaternary.opacity(0.24), in: .rect(cornerRadius: 8))
  }

  private func row(
    question: String, subtitle: String, selected: Bool, identifier: String,
    choose: @escaping () -> Void
  ) -> some View {
    Button(action: choose) {
      VStack(alignment: .leading, spacing: 4) {
        Text(verbatim: question).lineLimit(2)
        Text(verbatim: subtitle).font(.caption).foregroundStyle(.secondary)
      }
      .frame(maxWidth: .infinity, alignment: .leading)
      .padding(8)
      .background(selected ? Color.accentColor.opacity(0.18) : .clear, in: .rect(cornerRadius: 6))
      .contentShape(.rect)
    }
    .buttonStyle(.plain)
    .accessibilityLabel(Text(verbatim: question))
    .accessibilityValue(Text(verbatim: subtitle))
    .accessibilityIdentifier(identifier)
  }

  private func answerDetail(
    question: String, scope: Components.Schemas.AnswerHistoryScope,
    answer: Components.Schemas.LocalAnswer?, traceID: String?,
    repositoryName: String? = nil, completedAt: Int64? = nil, feedback: String? = nil,
    identifier: String = "session-answer-question"
  ) -> some View {
    VStack(alignment: .leading, spacing: 0) {
      resumeControls(question, scope: scope)
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
      Divider()
      ScrollView {
        VStack(alignment: .leading, spacing: 10) {
          Text(verbatim: question)
            .font(.title3.bold())
            .textSelection(.enabled)
            .accessibilityIdentifier(identifier)
          Text(verbatim: sourceLabel(scope: scope, repositoryName: repositoryName))
            .font(.callout).foregroundStyle(.secondary)
          if let completedAt {
            Text(verbatim: date(completedAt)).font(.caption).foregroundStyle(.secondary)
          }
          if let answer {
            AnswerResult(answer: answer, viewTrace: traceID.map { id in { showTrace(id) } })
          } else {
            Text(feedback.map { locale.localizedKey($0) } ?? locale.localized("Request ended"))
              .foregroundStyle(.secondary)
            if let traceID { Button("View Trace") { showTrace(traceID) } }
          }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(12)
      }
    }
  }

  private var confirmDraftReplacement: some View {
    HStack {
      Text("Replace the current draft?").font(.callout)
        .frame(maxWidth: .infinity, alignment: .leading)
      historyButton("Keep Draft") { answers.send(.resume(.cancel)) }
        .accessibilityIdentifier("history-keep-draft")
      historyButton("Replace Draft") { answers.send(.resume(.replaceDraft)) }
        .buttonStyle(.borderedProminent)
        .accessibilityIdentifier("history-replace-draft")
    }
  }

  private func resumeControls(_ question: String, scope: Components.Schemas.AnswerHistoryScope)
    -> some View
  {
    VStack(alignment: .leading, spacing: 6) {
      switch answers.resume?.phase {
      case .checking:
        HStack {
          Spacer()
          ProgressView().controlSize(.small).accessibilityLabel("Checking source…")
          historyButton("Cancel") { answers.send(.resume(.cancel)) }
        }
      case .chooseSource(let alternatives):
        HStack {
          Text("The original source is no longer available.")
            .font(.callout).foregroundStyle(.secondary)
            .frame(maxWidth: .infinity, alignment: .leading)
          historyButton("Cancel") { answers.send(.resume(.cancel)) }
          Menu {
            Button("All sources") { answers.send(.resume(.chooseSource(nil))) }
            ForEach(alternatives, id: \.id) { repository in
              Button("\(repository.name) · \(repository.branch)") {
                answers.send(
                  .resume(
                    .chooseSource(.init(repositoryId: repository.id, branch: repository.branch))))
              }
            }
          } label: {
            Text("Choose Source…")
              .lineLimit(1)
              .frame(maxWidth: .infinity)
          }
          .menuStyle(.borderlessButton)
          .frame(width: historyActionWidth, height: 24)
          .background(.quaternary, in: RoundedRectangle(cornerRadius: 6))
          .accessibilityIdentifier("history-choose-source")
        }
      case .confirm:
        confirmDraftReplacement
      default:
        if case .failed(let message) = answers.resume?.phase {
          Text(locale.localizedKey(message)).font(.callout).foregroundStyle(.red)
        }
        HStack {
          Spacer()
          historyButton("Resume Question") { answers.send(.resume(.prepare(question, scope))) }
            .buttonStyle(.borderedProminent)
            .disabled(answers.answerBusy || answers.historyBusy || answers.actionsBusy)
            .accessibilityIdentifier("history-resume-question")
        }
      }
    }
    .frame(minHeight: 32)
    .controlSize(.regular)
  }

  private var historyActionWidth: CGFloat {
    let labels = [
      locale.localized("Resume Question"), locale.localized("Choose Source…"),
      locale.localized("Keep Draft"), locale.localized("Replace Draft"), locale.localized("Cancel"),
    ]
    let font = NSFont.systemFont(ofSize: NSFont.systemFontSize, weight: .medium)
    let textWidth =
      labels.map { ($0 as NSString).size(withAttributes: [.font: font]).width }
      .max() ?? 0
    return max(144, (textWidth + 44).rounded(.up))
  }

  private func historyButton(
    _ title: LocalizedStringKey, action: @escaping () -> Void
  ) -> some View {
    Button(action: action) {
      Text(title).lineLimit(1).frame(maxWidth: .infinity)
    }
    .frame(width: historyActionWidth)
  }

  private func sourceLabel(
    scope: Components.Schemas.AnswerHistoryScope, repositoryName: String?
  ) -> String {
    guard let id = scope.repositoryId else { return locale.localized("All sources") }
    let repositories =
      answers.codeRepositories + answers.historyRepositories + answers.actionsRepositories
    let name =
      repositoryName ?? repositories.first { $0.repository.id == id }?.repository.fullName
      ?? locale.localized("Repository \(id)")
    var parts = [name, scope.branch].compactMap { $0 }
    if let commit = scope.historyCommit {
      parts.append(locale.localized("Commit: \(String(commit.prefix(10)))"))
    }
    if let run = scope.actionsRunId { parts.append(locale.localized("Actions run: \(run)")) }
    if let attempt = scope.actionsRunAttempt {
      parts.append(locale.localized("Attempt: \(attempt)"))
    }
    return parts.joined(separator: " · ")
  }

  private func date(_ milliseconds: Int64) -> String {
    Date(timeIntervalSince1970: Double(milliseconds) / 1_000).formatted(
      .dateTime.year().month().day().locale(locale))
  }

  private func placeholder(
    _ title: LocalizedStringKey, icon: String, description: LocalizedStringKey,
    showsSettings: Bool = false
  ) -> some View {
    VStack(spacing: 8) {
      Image(systemName: icon).font(.title2).foregroundStyle(.secondary).accessibilityHidden(true)
      Text(title).font(.headline).accessibilityAddTraits(.isHeader)
      Text(description).font(.callout).foregroundStyle(.secondary)
      if showsSettings { settingsButton.padding(.top, 4) }
    }
    .multilineTextAlignment(.center)
    .frame(maxWidth: .infinity, maxHeight: .infinity)
  }

  private var settingsButton: some View {
    Button("History Settings…", systemImage: "gearshape", action: showSettings)
      .accessibilityIdentifier("open-answer-history-settings")
  }

  private func sessionOutcome(_ entry: Answers.SessionQuestion) -> String {
    switch entry.outcome {
    case .answered: locale.localized("Answered")
    case .insufficientEvidence: locale.localized("Insufficient evidence")
    case nil: locale.localized("Request ended")
    }
  }

  private struct PanelPrompt: View {
    var body: some View {
      Text("Select an answer to view it.").foregroundStyle(.secondary)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
  }
}
