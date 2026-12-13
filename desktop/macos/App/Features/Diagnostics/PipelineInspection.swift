import DesktopFeature
import Foundation
import LocalAPI

struct PipelineInspection: Sendable {
  typealias Repository = Components.Schemas.GitHubConfiguredRepository
  typealias Corpus = Components.Schemas.BenchmarkCorpus
  typealias Reference = Components.Schemas.BenchmarkReference
  typealias Retrieval = Components.Schemas.BenchmarkQuestion.retrievalPayload

  enum Destination: Sendable {
    case connected(Repository?)
    case connectedWorkflow(PipelineWorkflow)
    case reference(Reference, Retrieval)
    case documents([PipelineBenchmark.Document])
    case replay(Components.Schemas.BenchmarkAction)

    var reference: Reference? {
      if case .reference(let reference, _) = self { return reference }
      return nil
    }

    var hybridReference: Reference? {
      if case .reference(let reference, .hybrid) = self { return reference }
      return nil
    }

  }

  let query: String
  let destination: Destination
  var repository: Repository?
  var corpus: Corpus?
  var workflow: PipelineWorkflow?
  var files: [PipelineBenchmark.Document] = []

  var usesBenchmarkBM25: Bool {
    if case .reference(_, .bm25) = destination { return true }
    return false
  }
}

struct PipelineBenchmarkQuestion: Equatable, Sendable {
  let query: String
  let expected: String?
  let action: Components.Schemas.BenchmarkAction?
  var sourceLabel: String?
  var available = true
  var sourceURL: URL?

  var referenceURL: URL? {
    guard let sourceURL, sourceURL.scheme == "https", sourceURL.host == "github.com",
      sourceURL.user == nil, sourceURL.password == nil, sourceURL.port == nil
    else { return nil }
    return sourceURL
  }

  var referenceLabel: String? {
    if let url = referenceURL {
      let parts = url.pathComponents.dropFirst()
      if parts.count > 4, parts.dropFirst(2).first == "blob" {
        return parts.dropFirst(4).joined(separator: "/")
      }
    }
    return sourceLabel
  }
}

struct PipelineBenchmarkSuite: Identifiable, Sendable {
  let id: String
  let title: String
  let ready: Bool
  let reference: PipelineInspection.Reference?
  let questions: [PipelineBenchmarkQuestion]
  var documents: [PipelineBenchmark.Document]?

  func destination(for question: PipelineBenchmarkQuestion, mode: PipelineInspection.Retrieval)
    -> PipelineInspection.Destination?
  {
    if let reference { return .reference(reference, mode) }
    if let action = question.action { return .replay(action) }
    if let documents { return .documents(documents) }
    return nil
  }
}
