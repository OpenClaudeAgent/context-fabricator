import ComposableArchitecture

@Reducer
struct PipelineInspectorFeature {
  @ObservableState
  struct State {
    var sources = PipelineSources.State()
    var execution = PipelineExecution.State()
  }

  enum Action {
    case sources(PipelineSources.Action)
    case execution(PipelineExecution.Action)
  }

  let sourceReducer: PipelineSources
  let executionReducer: PipelineExecution

  var body: some ReducerOf<Self> {
    Scope(state: \.sources, action: \.sources) { sourceReducer }
    Scope(state: \.execution, action: \.execution) { executionReducer }
    Reduce { state, action in
      switch action {
      case .sources(.open):
        if state.execution.run == nil { state.execution = .init() }
      case .execution(.releaseCorpus(let reference)):
        return .send(.sources(.corpusUnavailable(reference)))
      default:
        break
      }
      return .none
    }
  }
}
