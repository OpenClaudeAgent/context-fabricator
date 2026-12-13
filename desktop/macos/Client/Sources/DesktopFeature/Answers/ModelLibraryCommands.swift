import ComposableArchitecture
import Foundation
import LocalAPI

extension ModelLibrary {
  static func reduceCommands(
    _ state: inout State, _ action: Action, client: ModelLibraryClient
  ) -> EffectOf<Self> {
    switch action {
    case .install(let profile):
      return beginDownload(&state, profile: profile, client: client)
    case .pause(let profile):
      guard
        state.profiles?.contains(where: { $0.profile == profile && $0.state == .installing })
          == true
      else { return .none }
      return sendControl(&state, profile: profile, action: client.pause)
    case .resume(let profile):
      return controlPartial(&state, profile: profile, action: client.resume)
    case .discardPartial(let profile):
      return controlPartial(&state, profile: profile, action: client.discard)
    case .installationRejected(let profile, let message):
      guard state.pendingProfile == profile else { return .none }
      state.pendingProfile = nil
      state.feedbackProfile = profile
      state.feedback = message
      return .none
    case .deletionRejected(let profile, let message):
      guard state.pendingProfile == profile else { return .none }
      state.pendingProfile = nil
      state.feedbackProfile = nil
      state.feedback = message
      return .none
    default:
      return reduceRemoval(&state, action, client: client)
    }
  }

  private static func beginDownload(
    _ state: inout State, profile: String, client: ModelLibraryClient
  ) -> EffectOf<Self> {
    guard
      let model = state.profiles?.first(where: {
        $0.profile == profile
      }), model.state == .notInstalled || model.state == .failed
    else { return .none }
    return sendControl(&state, profile: profile, action: client.install)
  }

  private static func controlPartial(
    _ state: inout State, profile: String, action: @escaping ModelLibraryClient.Install
  ) -> EffectOf<Self> {
    guard
      state.profiles?.contains(where: {
        $0.profile == profile && ($0.state == .paused || $0.state == .interrupted)
      }) == true
    else { return .none }
    return sendControl(&state, profile: profile, action: action)
  }

  private static func sendControl(
    _ state: inout State, profile: String, action: @escaping ModelLibraryClient.Install
  ) -> EffectOf<Self> {
    guard state.pendingProfile == nil else { return .none }
    state.pendingProfile = profile
    state.feedback = nil
    state.feedbackProfile = nil
    return control(profile, action: action)
  }

  private static func reduceRemoval(
    _ state: inout State, _ action: Action, client: ModelLibraryClient
  ) -> EffectOf<Self> {
    switch action {
    case .prepareRemoval(let profile):
      return prepareRemoval(&state, profile: profile, client: client)
    case .removalPlanLoaded(let plan):
      guard state.pendingProfile == plan.profile else { return .none }
      state.pendingProfile = nil
      state.removalPlan = plan
      return .none
    case .cancelRemoval:
      state.removalPlan = nil
      state.feedback = nil
      state.feedbackProfile = nil
      return .none
    case .confirmRemoval:
      return confirmRemoval(&state, client: client)
    case .removalConflict(let profile):
      state.pendingProfile = nil
      state.feedbackProfile = nil
      state.feedback = "The model changed. Review the updated removal plan."
      return .send(.prepareRemoval(profile))
    case .delete(let profile):
      guard state.pendingProfile == nil,
        let model = state.profiles?.first(where: { $0.profile == profile }),
        model.state == .installed, model.deletionBlock == nil
      else { return .none }
      state.pendingProfile = profile
      state.feedback = nil
      state.feedbackProfile = nil
      return delete(profile, client: client)
    default:
      return .none
    }
  }

  private static func prepareRemoval(
    _ state: inout State, profile: String, client: ModelLibraryClient
  ) -> EffectOf<Self> {
    guard state.pendingProfile == nil,
      let model = state.profiles?.first(where: { $0.profile == profile }),
      model.state == .installed, model.deletionBlock == nil,
      let plan = client.removalPlan
    else { return .none }
    state.pendingProfile = profile
    return .run { send in
      do { await send(.removalPlanLoaded(try await plan(profile))) } catch {
        await send(.deletionRejected(profile, error.localizedDescription))
      }
    }
  }

  private static func confirmRemoval(_ state: inout State, client: ModelLibraryClient) -> EffectOf<
    Self
  > {
    guard let plan = state.removalPlan, state.pendingProfile == nil,
      let delete = client.deleteConfirmed
    else { return .none }
    state.removalPlan = nil
    state.feedback = nil
    state.feedbackProfile = nil
    state.pendingProfile = plan.profile
    return .run { send in
      do {
        try await delete(plan.profile, plan.identity)
        await send(.deletionCompleted(plan.profile))
      } catch is ModelRemovalConflict {
        await send(.removalConflict(plan.profile))
      } catch {
        await send(.deletionRejected(plan.profile, error.localizedDescription))
      }
    }
  }

  private static func control(_ profile: String, action: @escaping ModelLibraryClient.Install)
    -> EffectOf<
      Self
    >
  {
    .run { send in
      do {
        try await action(profile)
        await send(.installationAccepted(profile))
      } catch {
        await send(.installationRejected(profile, error.localizedDescription))
      }
    }
  }

  private static func delete(_ profile: String, client: ModelLibraryClient) -> EffectOf<Self> {
    .run { send in
      do {
        try await client.delete(profile)
        await send(.deletionCompleted(profile))
      } catch {
        await send(.deletionRejected(profile, error.localizedDescription))
      }
    }
  }
}
