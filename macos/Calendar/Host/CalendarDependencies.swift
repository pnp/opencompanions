import AppKit
import Foundation

protocol CalendarCacheAccess: Sendable {
  func read() throws -> CalendarSnapshot?
  func beginRefresh(account: String?) throws -> RefreshTicket
  func write(_ value: CalendarSnapshot, for ticket: RefreshTicket) throws
  func detailTicket(account: String, matching predicate: (CalendarSnapshot) -> Bool) throws
    -> RefreshTicket
  func isCurrent(_ ticket: RefreshTicket) throws -> Bool
  func clear() throws
  func clear(for ticket: RefreshTicket) throws
}

extension SnapshotStore: CalendarCacheAccess where Value == CalendarSnapshot {}

struct CalendarDependencies: Sendable {
  var store: @Sendable () throws -> any CalendarCacheAccess
  var exchange: @Sendable (WorkerRequest, String, Data?) throws -> Data
  var now: @Sendable () -> Date
  var zone: @Sendable () -> TimeZone
  var people: @Sendable (String) throws -> SharedPeopleResources?
  var open: @MainActor @Sendable (URL) -> Bool
  var copy: @MainActor @Sendable (String) -> Bool
  var refreshPeople: @Sendable (String, WorkerRequest) throws -> SharedPeopleResources? = {
    _, _ in nil
  }

  static let live = Self(
    store: { try CalendarStore.configured() },
    exchange: {
      try $0.runFrame(
        arguments: [$1], requestBody: $2,
        maximumReplyBytes: $1 == "--verify-owner" ? 262_144 : CalendarSnapshot.maximumBytes)
    },
    now: { Date() }, zone: { .current },
    people: { try SharedStore.sharedConsumer()?.readResources(account: $0) },
    open: { NSWorkspace.shared.open($0) },
    copy: {
      NSPasteboard.general.clearContents()
      return NSPasteboard.general.setString($0, forType: .string)
    },
    refreshPeople: { try PeopleRefreshCoordinator.refreshShared(account: $0, worker: $1) })
}
