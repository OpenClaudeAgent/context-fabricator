import Foundation
import LocalAPI

extension Answers {
  public struct Resume: Equatable, Sendable {
    public enum Phase: Equatable, Sendable {
      case checking
      case chooseSource([Components.Schemas.AnswerReadinessRepository])
      case confirm
      case failed(String)
      case applied
    }

    let id: UUID
    let question: String
    let scope: Components.Schemas.AnswerHistoryScope
    let approvedDraft: String?
    public internal(set) var phase: Phase
  }

  public enum ResumeAction {
    case prepare(String, Components.Schemas.AnswerHistoryScope)
    case chooseSource(CodeSelection?)
    case replaceDraft
    case cancel
    case resolved(UUID, Components.Schemas.AnswerHistoryResumeScope)
    case failed(UUID, String)
  }
}
