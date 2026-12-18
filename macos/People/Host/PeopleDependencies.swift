import AppKit
import Foundation
import WidgetKit

protocol PeopleStore: PeopleRefreshStorage {
  func read() throws -> PeopleSnapshot?
  func beginRefresh() throws -> RefreshTicket
  func write(_ value: PeopleSnapshot, for ticket: RefreshTicket) throws
  func peopleTicket(for snapshot: PeopleSnapshot) throws -> RefreshTicket
  func isCurrent(_ ticket: RefreshTicket) throws -> Bool
  func readPhotos(account: String) throws -> PhotoCache?
  func writePhoto(_ photo: CachedPhoto, person: PersonRecord, for ticket: RefreshTicket) throws
    -> PhotoCache
  func clear() throws
  func clear(for ticket: RefreshTicket) throws
}

extension SnapshotStore: PeopleStore where Value == PeopleSnapshot {
  func peopleTicket(for snapshot: PeopleSnapshot) throws -> RefreshTicket {
    try detailTicket(account: snapshot.accountKey) {
      $0.refreshed == snapshot.refreshed && $0.people == snapshot.people
    }
  }
}

protocol PeopleWorker: Sendable {
  func run() throws -> PeopleSnapshot
  func verifyOwner() throws -> PeopleSnapshot
  func runDetails(_ request: PersonaRequest, section: PersonaSection) throws -> PersonaReply
  func run(loginHint: String?) throws -> PeopleSnapshot
  func verifyOwner(loginHint: String?) throws -> PeopleSnapshot
  func runDetails(_ request: PersonaRequest, section: PersonaSection, loginHint: String?) throws
    -> PersonaReply
  func discoverAccounts() throws -> [DiscoveredAccount]
  var isCancelled: Bool { get }
  func whileActive(_ operation: () throws -> Void) throws
  func cancel(dueToTimeout: Bool)
}

extension PeopleWorker {
  func run(loginHint: String?) throws -> PeopleSnapshot { try run() }
  func verifyOwner(loginHint: String?) throws -> PeopleSnapshot { try verifyOwner() }
  func runDetails(_ request: PersonaRequest, section: PersonaSection, loginHint: String?) throws
    -> PersonaReply
  {
    try runDetails(request, section: section)
  }
  func discoverAccounts() throws -> [DiscoveredAccount] { [] }
  var isCancelled: Bool { false }
  func whileActive(_ operation: () throws -> Void) throws { try operation() }
}

extension WorkerRequest: PeopleWorker {}

struct PeopleDependencies {
  var store: (any PeopleStore)?
  var worker: @Sendable () -> any PeopleWorker = { WorkerRequest() }
  var now: () -> Date = { Date() }
  var open: (URL) -> Void = { NSWorkspace.shared.open($0) }
  var reloadWidgets: () -> Void = {
    WidgetCenter.shared.reloadTimelines(ofKind: "OpenCompanionPeople")
  }
  var authentication = PeopleAuthentication()

  static func live() -> Self {
    Self(store: try? SharedStore.configured(), authentication: .live())
  }
}
