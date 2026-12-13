import Foundation
import LocalAPI

public struct GitHubToken: Sendable, CustomDebugStringConvertible, CustomReflectable {
  let value: String
  public var debugDescription: String { "GitHubToken(redacted)" }
  public var customMirror: Mirror { Mirror(reflecting: debugDescription) }

  public init(_ value: String) {
    self.value = value
  }
}

public enum GitHubCommand: Sendable {
  case load
  case authorize(GitHubToken, revision: Int)
  case disconnect(revision: Int)
  case discover(page: Int)
  case branches(id: Int64, revision: Int, page: Int)
  case save(Components.Schemas.GitHubSelection)
  case verify(id: Int64, revision: Int)
  case remove(id: Int64, revision: Int)
  case refreshCode(Int64)
  case refreshHistory(Int64)
  case graph(Int64, branch: String, root: String?, symbol: String?)
  case actions(Int64, refresh: Bool)
  case setRate(requestsPerMinute: Int, revision: Int)
  case loadStorage
  case setStorage(limitGb: Int, revision: Int)
  case dataState(Int64)
  case repositorySettings(Int64)
  case purgeData(Int64)

  public func perform(using session: SessionClient) async throws -> GitHubResult {
    switch self {
    case .load:
      return .snapshot(try await session.githubState())
    case .authorize(let token, let revision):
      return .credential(try await session.authorizeGitHub(token.value, revision: revision))
    case .disconnect(let revision):
      return .credential(try await session.disconnectGitHub(revision: revision))
    case .discover(let page):
      return .page(try await session.discoverGitHub(page: page), replace: page == 1)
    case .save(let selection):
      return .saved(try await session.saveGitHub(selection))
    case .verify(let id, let revision):
      return .verified(try await session.checkGitHubAccess(id: id, revision: revision))
    case .remove(let id, let revision):
      return .removed(try await session.removeGitHub(id: id, revision: revision))
    case .branches, .refreshCode, .refreshHistory, .graph, .actions:
      return try await repositoryActivityResult(using: session)
    case .loadStorage, .setStorage, .dataState, .repositorySettings, .purgeData:
      return try await storageResult(using: session)
    case .setRate(let requestsPerMinute, let revision):
      return .snapshot(
        try await session.updateGitHubRateLimit(
          requestsPerMinute: requestsPerMinute, revision: revision))
    }
  }

  private func repositoryActivityResult(using session: SessionClient) async throws -> GitHubResult {
    switch self {
    case .branches(let id, let revision, let page):
      return .branches(try await session.githubBranches(id: id, revision: revision, page: page))
    case .refreshCode(let id):
      return .codeRefreshed(id, try await session.refreshGitHubCode(id: id))
    case .refreshHistory(let id):
      _ = try await session.refreshGitHubHistory(id: id)
      return .historyRefreshed(id)
    case .graph(let id, let branch, let root, let symbol):
      return .graph(
        try await session.githubGraph(id: id, branch: branch, root: root, symbol: symbol),
        root: root, symbol: symbol)
    case .actions(let id, let refresh):
      let state =
        try await (refresh ? session.refreshGitHubActions(id: id) : session.gitHubActions(id: id))
      return .actions(id, state)
    default: throw URLError(.badServerResponse)
    }
  }

  private func storageResult(using session: SessionClient) async throws -> GitHubResult {
    switch self {
    case .loadStorage: return .storage(try await session.githubStorage())
    case .setStorage(let limitGb, let revision):
      return .storage(try await session.updateGitHubStorage(limitGb: limitGb, revision: revision))
    case .dataState(let id): return .dataState(id, try await session.githubDataPaused(id: id))
    case .repositorySettings(let id):
      let paused = try await session.githubDataPaused(id: id)
      let actions = try? await session.gitHubActions(id: id)
      return .repositorySettings(id, paused: paused, actions: actions)
    case .purgeData(let id): return .purged(id, try await session.purgeGitHubData(id: id))
    default: throw URLError(.badServerResponse)
    }
  }
}

public enum GitHubResult: Equatable, Sendable {
  case snapshot(Components.Schemas.GitHubState)
  case credential(Components.Schemas.GitHubState)
  case page(Components.Schemas.GitHubDiscovery, replace: Bool)
  case branches(Components.Schemas.GitHubBranchPage)
  case saved(Components.Schemas.GitHubState)
  case verified(Components.Schemas.GitHubState)
  case removed(Components.Schemas.GitHubState)
  case graph(Components.Schemas.GitHubGraph, root: String?, symbol: String?)
  case actions(Int64, Components.Schemas.GitHubActionsState)
  case actionsRechecked(
    Int64, Components.Schemas.GitHubActionsState?, Components.Schemas.GitHubState?, paused: Bool?)
  case codeRefreshed(Int64, Components.Schemas.GitHubState)
  case historyRefreshed(Int64)
  case storage(Components.Schemas.GitHubStorageBudget)
  case dataState(Int64, Bool)
  case repositorySettings(Int64, paused: Bool, actions: Components.Schemas.GitHubActionsState?)
  case purged(Int64, Components.Schemas.GitHubStorageBudget)
}
