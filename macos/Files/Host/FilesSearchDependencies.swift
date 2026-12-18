import Foundation

protocol FilesCacheAccess: Sendable {
  func read() throws -> FilesSnapshot?
  func readAccount() throws -> FilesAccountBinding?
  func readHome(now: Date) throws -> FilesSnapshot?
  func activateHome(now: Date) throws -> FilesSnapshot?
  func lookup(request: FilesRequest, smart: Bool, now: Date) throws -> FilesSnapshot?
  func activate(request: FilesRequest, smart: Bool, now: Date) throws -> FilesSnapshot?
  func beginRefresh(account: String?) throws -> RefreshTicket
  func write(_ value: FilesSnapshot, for ticket: RefreshTicket) throws
  func detailTicket(account: String, matching predicate: (FilesSnapshot) -> Bool) throws
    -> RefreshTicket
  func isCurrent(_ ticket: RefreshTicket) throws -> Bool
  func clear(for ticket: RefreshTicket) throws
  func clear() throws
}

extension FilesStore: FilesCacheAccess {}

struct FilesCacheOrigin {
  let store: any FilesCacheAccess
  let ticket: RefreshTicket

  func clear() throws { try store.clear(for: ticket) }
}

struct FilesSearchDependencies: Sendable {
  var store: @Sendable () throws -> any FilesCacheAccess
  var exchange: @Sendable (WorkerRequest, String, Data) throws -> Data
  var now: @Sendable () -> Date
  var peopleResources: @Sendable (String) throws -> FilesPeopleResources? = {
    try FilesPeopleCache.resources(account: $0)
  }
  var peopleExchange: @Sendable (WorkerRequest, String, Data?) throws -> Data = {
    try $0.runFrame(arguments: [$1], requestBody: $2)
  }
  var refreshPeople: @Sendable (String, WorkerRequest) throws -> SharedPeopleResources? = {
    _, _ in nil
  }

  static let live = Self(
    store: { try FilesStore.configured() },
    exchange: { worker, mode, body in
      try worker.runFrame(arguments: [mode], requestBody: body)
    },
    now: { Date() },
    refreshPeople: { try PeopleRefreshCoordinator.refreshShared(account: $0, worker: $1) })
}

enum FilesSearchTrigger {
  case user
  case automatic
}
