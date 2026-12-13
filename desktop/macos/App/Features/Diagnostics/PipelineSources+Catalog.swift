import Foundation
import LocalAPI

extension PipelineSources.State {
  var managedReferences: [PipelineBenchmark.Reference] {
    var result = PipelineBenchmark.Reference.bundled
    let saved = savedCorpora.values.sorted {
      ($0.repository, $0.revision) < ($1.repository, $1.revision)
    }.map {
      PipelineBenchmark.Reference(
        title: $0.repository, repository: $0.repository, revision: $0.revision, suite: nil,
        questions: [])
    }
    for reference in (importedReference.map { [$0] } ?? [])
      + PipelineBenchmark.Catalog.bundled.references + saved
    {
      if !result.contains(where: { $0.source == reference.source }) { result.append(reference) }
    }
    return result
  }

  func benchmarkSuites(locale: Locale) -> [PipelineBenchmarkSuite] {
    var suites = repositorySuites()
    if importedReference == nil, !customQuestions.isEmpty, !documents.isEmpty {
      suites.append(
        .init(
          id: "temporary", title: locale.localized("Temporary files"), ready: true, reference: nil,
          questions: customQuestions.map {
            .init(query: $0.query, expected: $0.expected, action: nil, sourceURL: $0.source)
          },
          documents: documents))
    }
    suites += workflowSuites(locale: locale)
    return suites.filter { !$0.questions.isEmpty }
  }

  private func repositorySuites() -> [PipelineBenchmarkSuite] {
    let references =
      PipelineBenchmark.Reference.bundled + PipelineBenchmark.Catalog.bundled.references
      + (importedReference.map { [$0] } ?? [])
    let groups = Dictionary(grouping: references, by: \.source)
    return groups.keys.sorted {
      ($0.repository, $0.revision) < ($1.repository, $1.revision)
    }.map { reference in
      var seen: Set<String> = []
      let questions = (groups[reference] ?? []).flatMap(\.questions).filter {
        seen.insert(
          $0.query.lowercased().split(whereSeparator: \.isWhitespace).joined(separator: " ")
        )
        .inserted
      }
      return PipelineBenchmarkSuite(
        id: "code-\(reference.repository)-\(reference.revision)",
        title: "\(reference.repository) · \(reference.revision.prefix(8))",
        ready: loadedCorpora[reference] != nil,
        reference: reference,
        questions: questions.map {
          .init(query: $0.query, expected: $0.expected, action: nil, sourceURL: $0.source)
        })
    }
  }

  private func workflowSuites(locale: Locale) -> [PipelineBenchmarkSuite] {
    var suites: [PipelineBenchmarkSuite] = []
    let recorded = PipelineBenchmark.Catalog.bundled.fixtureCases.filter { $0.action != nil }
    let recordedQuestions: [PipelineBenchmarkQuestion] = recorded.compactMap { item in
      guard let action = item.action else { return nil }
      let workflow = recordedWorkflows.all.first {
        $0.repository == action.repository && $0.runID == action.runID
          && $0.attempt == action.attempt
      }
      return .init(
        query: item.query, expected: item.expected,
        action: .init(repository: action.repository, runId: action.runID, attempt: action.attempt),
        sourceLabel: workflow.map { "\($0.repository) · \($0.name) · \($0.branch)" }
          ?? action.repository,
        available: workflow.map(recordedWorkflows.isActive) ?? false)
    }
    if !recordedQuestions.isEmpty {
      suites.append(
        .init(
          id: "recorded-actions", title: locale.localized("Bundled Runs"),
          ready: recordedQuestions.contains(where: \.available), reference: nil,
          questions: recordedQuestions))
    }
    let activeDownloads = Set(downloadedWorkflows.active.map(\.id))
    let downloads = actionDownloads.values.sorted {
      ($0.reference.repository, $0.reference.revision) < (
        $1.reference.repository, $1.reference.revision
      )
    }
    for download in downloads {
      let repo = download.reference.repository
      let questions = downloadedActionQuestions(download, active: activeDownloads)
      if !questions.isEmpty {
        suites.append(
          .init(
            id: "download-\(repo)-\(download.reference.revision)",
            title: "\(repo) · Actions · \(download.reference.revision.prefix(8))", ready: true,
            reference: nil, questions: questions))
      }
    }
    return suites
  }

  private func downloadedActionQuestions(
    _ download: Components.Schemas.BenchmarkActionDownload, active: Set<String>
  ) -> [PipelineBenchmarkQuestion] {
    let prompts = PipelineBenchmark.Catalog.bundled.workflowQuestionTemplates ?? [:]
    return download.snapshots.flatMap { snapshot in
      let names = Dictionary(
        snapshot.workflows.map { ($0.id, $0.name) }, uniquingKeysWith: { first, _ in first })
      return snapshot.runs.flatMap { run -> [PipelineBenchmarkQuestion] in
        let id = "\(snapshot.repositoryId)/\(snapshot.branch)/\(run.id)/\(run.attempt)"
        guard active.contains(id) else { return [] }
        let action = Components.Schemas.BenchmarkAction(
          repository: snapshot.repository, runId: run.id, attempt: run.attempt, downloaded: true)
        let source = [
          names[run.workflowId] ?? snapshot.repository, snapshot.branch,
          run.createdAt.formatted(date: .abbreviated, time: .shortened),
        ].joined(separator: " · ")
        let fields = [
          ("event", run.event),
          (run.conclusion == nil ? "status" : "conclusion", run.conclusion ?? run.status),
          ("branch", run.headBranch),
        ]
        return fields.compactMap { field, expected in
          guard let query = prompts[field], let expected, !expected.isEmpty else { return nil }
          return .init(query: query, expected: expected, action: action, sourceLabel: source)
        }
      }
    }
  }
}
