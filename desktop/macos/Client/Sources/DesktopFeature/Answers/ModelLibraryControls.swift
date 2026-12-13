import ComposableArchitecture
import Foundation
import LocalAPI

extension ModelLibrary {
  static func reduceIndex(
    _ state: inout State, _ action: Action, client: ModelLibraryClient
  ) -> EffectOf<Self> {
    switch action {
    case .indexLoaded(let index):
      if !state.indexPending {
        state.index = index
        state.indexStatusFeedback = nil
      }
      return .none
    case .indexFailed(let message):
      if !state.indexPending { state.indexStatusFeedback = message }
      return .none
    default:
      return reduceIndexCommand(&state, action, client: client)
    }
  }

  private static func reduceIndexCommand(
    _ state: inout State, _ action: Action, client: ModelLibraryClient
  ) -> EffectOf<Self> {
    switch action {
    case .setIndexEnabled(let enabled):
      guard !state.indexPending, let index = state.index, index.enabled != enabled,
        let update = client.setIndexEnabled
      else { return .none }
      state.indexPending = true
      state.indexFeedback = nil
      state.indexRemoval = nil
      return .run { send in
        do { await send(.indexUpdated(try await update(enabled))) } catch {
          await send(.indexRequestFailed(error.localizedDescription))
        }
      }
    case .deleteIndex:
      guard !state.indexPending, state.index != nil, let delete = client.deleteIndex else {
        return .none
      }
      state.indexPending = true
      state.indexFeedback = nil
      state.indexRemoval = nil
      return .run { send in
        do { await send(.indexDeleted(try await delete())) } catch {
          await send(.indexRequestFailed(error.localizedDescription))
        }
      }
    default:
      return reduceIndexResult(&state, action)
    }
  }

  private static func reduceIndexResult(_ state: inout State, _ action: Action) -> EffectOf<Self> {
    switch action {
    case .indexUpdated(let index):
      state.indexPending = false
      state.index = index
      return .none
    case .indexDeleted(let deletion):
      state.indexPending = false
      state.index = deletion.value1
      state.indexRemoval = deletion
      return .none
    case .indexRequestFailed(let message):
      state.indexPending = false
      state.indexFeedback = message
      return .none
    default:
      return .none
    }
  }

  static func reduceRuntime(
    _ state: inout State, _ action: Action, client: ModelLibraryClient,
    observe: () -> EffectOf<Self>
  ) -> EffectOf<Self> {
    switch action {
    case .runtimeLoaded(let runtime):
      state.runtime = runtime
      state.runtimeStatusFeedback = nil
      return .none
    case .runtimeFailed(let message):
      state.runtimeStatusFeedback = message
      return .none
    case .runtimeInstallCompleted(let runtime):
      state.runtimeRequestPending = false
      state.runtime = runtime
      state.runtimeFeedback = nil
      return state.isObserving ? observe() : .none
    case .runtimeInstallFailed(let message):
      state.runtimeRequestPending = false
      state.runtimeFeedback = message
      return state.isObserving ? observe() : .none
    default:
      return requestRuntime(&state, action, client: client)
    }
  }

  private static func requestRuntime(
    _ state: inout State, _ action: Action, client: ModelLibraryClient
  ) -> EffectOf<Self> {
    switch action {
    case .installRuntime(let path):
      guard !state.runtimeRequestPending, let runtime = state.runtime,
        runtime.state == .availableForInstall || runtime.state == .failed,
        let install = client.installRuntime
      else { return .none }
      state.runtimeRequestPending = true
      state.runtimeFeedback = nil
      let request: EffectOf<Self> = .run { send in
        do { await send(.runtimeInstallCompleted(try await install(path))) } catch {
          await send(.runtimeInstallFailed(error.localizedDescription))
        }
      }
      return .merge(.cancel(id: Cancellation.runtimeObservation), request)
    case .downloadRuntime:
      guard !state.runtimeRequestPending, let runtime = state.runtime,
        runtime.canDownload == true,
        runtime.state == .availableForInstall || runtime.state == .failed,
        let download = client.downloadRuntime
      else { return .none }
      state.runtimeRequestPending = true
      state.runtimeFeedback = nil
      let request: EffectOf<Self> = .run { send in
        do { await send(.runtimeInstallCompleted(try await download())) } catch {
          await send(.runtimeInstallFailed(error.localizedDescription))
        }
      }
      return .merge(.cancel(id: Cancellation.runtimeObservation), request)
    default:
      return .none
    }
  }
}
