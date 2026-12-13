import ComposableArchitecture
import DesktopFeature
import Foundation
import LocalAPI
import SwiftUI

struct RootView: View {
  @State private var store: StoreOf<Dashboard>
  private let inferenceDirectory: URL
  @State private var pipeline: StoreOf<PipelineInspectorFeature>
  @Binding var appLanguage: AppLanguage

  init(supervisor: BackendSupervisor, appLanguage: Binding<AppLanguage>) {
    inferenceDirectory = supervisor.inferenceDirectory
    _appLanguage = appLanguage
    let client = DashboardClient.live(supervisor)
    self._store = State(
      initialValue: Store(initialState: Dashboard.State()) { Dashboard(client: client) })
    let connect: @Sendable () async throws -> SessionClient = {
      try await supervisor.connect(startIfNeeded: false)
    }
    let preferencesKey = supervisor.pipelinePreferencesKey
    _pipeline = State(
      initialValue: Store(initialState: PipelineInspectorFeature.State()) {
        PipelineInspectorFeature(
          sourceReducer: PipelineSources(connect: connect, preferencesKey: preferencesKey),
          executionReducer: PipelineExecution(connect: connect))
      })
  }

  var body: some View {
    DashboardView(
      store: store, inferenceDirectory: inferenceDirectory, appLanguage: $appLanguage,
      pipeline: pipeline)
  }
}
