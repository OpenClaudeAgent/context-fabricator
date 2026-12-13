import Foundation

extension SessionClient {
  public func startBenchmarkPreparation(
    _ reference: Components.Schemas.BenchmarkReference
  ) async throws -> Components.Schemas.BenchmarkPreparation {
    switch try await longRequestClient.startBenchmarkPreparation(body: .json(reference)) {
    case .accepted(let response): return try response.body.json
    case .default(_, let response): throw try Self.preparationRejection(response.body.json)
    default: throw URLError(.badServerResponse)
    }
  }

  public func readBenchmarkPreparation(_ id: String) async throws
    -> Components.Schemas.BenchmarkPreparation
  {
    switch try await longRequestClient.readBenchmarkPreparation(path: .init(id: id)) {
    case .ok(let response): return try response.body.json
    case .default(_, let response): throw try Self.preparationRejection(response.body.json)
    default: throw URLError(.badServerResponse)
    }
  }

  public func cancelBenchmarkPreparation(_ id: String) async throws
    -> Components.Schemas.BenchmarkPreparation
  {
    switch try await longRequestClient.cancelBenchmarkPreparation(path: .init(id: id)) {
    case .ok(let response): return try response.body.json
    case .default(_, let response): throw try Self.preparationRejection(response.body.json)
    default: throw URLError(.badServerResponse)
    }
  }

  private static func preparationRejection(_ problem: Components.Schemas.Problem) -> AnswerRejection
  {
    AnswerRejection(message: problem.message, problemCode: problem.code)
  }
}
