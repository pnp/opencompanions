import Foundation
import WidgetKit

extension PeopleRefreshCoordinator {
  static func refreshShared(account: String, worker: WorkerRequest) throws
    -> SharedPeopleResources?
  {
    let result = try refreshConsumer(account: account, worker: worker)
    switch result.outcome {
    case .inFlight: throw PeopleRefreshError.inFlight
    case .peerUnavailable: throw PeopleRefreshError.peerUnavailable
    default: return result.resources
    }
  }

  static func refreshConsumer(
    account: String, worker: WorkerRequest, force: Bool = false, now: Date = Date(),
    control: PeopleRefreshControl = PeopleRefreshControl()
  ) throws -> PeopleRefreshResult {
    guard let store = SharedStore.sharedConsumer() else {
      throw SnapshotError.missingConfiguration
    }
    let result = try refresh(
      store: store, account: account, force: force, now: now,
      fetch: {
        try PeopleSnapshot.decode(worker.runFrame(arguments: ["--snapshot"], requestBody: nil))
      }, cancelled: { worker.isCancelled }, control: control,
      publish: { try worker.whileActive($0) })
    if result.didFetch {
      WidgetCenter.shared.reloadTimelines(ofKind: "OpenCompanionPeople")
    }
    return result
  }
}
