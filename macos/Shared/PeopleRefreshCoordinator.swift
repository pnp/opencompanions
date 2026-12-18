import Foundation

enum PeopleRefreshError: Error {
  case inFlight
  case peerUnavailable
  case foreignCache
}

struct PeopleRefreshState: Sendable {
  let snapshot: PeopleSnapshot?
  let revision: UUID?
}

protocol PeopleRefreshStorage: Sendable {
  func peopleRefreshState() throws -> PeopleRefreshState
  func beginPeopleRefresh(matching state: PeopleRefreshState) throws -> RefreshTicket
  func peopleFetchLeaseURL() throws -> URL
  func readResources(account: String, now: Date) throws -> SharedPeopleResources?
  func write(_ value: PeopleSnapshot, for ticket: RefreshTicket) throws
}

struct PeopleRefreshResult: Sendable {
  enum Outcome: Sendable {
    case freshCache, fetched, peerRefresh, peerUnavailable, inFlight
  }
  let resources: SharedPeopleResources?
  let outcome: Outcome
  var didFetch: Bool { outcome == .fetched }
  var inFlight: Bool { outcome == .inFlight }
}

final class PeopleRefreshControl: @unchecked Sendable {
  private let lock = NSLock()
  private var stopped = false
  private var transaction: RefreshTicket?

  var ticket: RefreshTicket? {
    lock.lock()
    defer { lock.unlock() }
    return transaction
  }

  var isCancelled: Bool {
    lock.lock()
    defer { lock.unlock() }
    return stopped
  }

  func cancel() {
    lock.lock()
    stopped = true
    lock.unlock()
  }

  func began(_ ticket: RefreshTicket) {
    lock.lock()
    transaction = ticket
    lock.unlock()
  }

  func publish(_ operation: () throws -> Void) throws {
    lock.lock()
    defer { lock.unlock() }
    guard !stopped else { throw CancellationError() }
    try operation()
  }
}

enum PeopleRefreshCoordinator {
  /// Call on a background queue. A follower waits at most two seconds, then reports in-flight.
  static func refresh(
    store: any PeopleRefreshStorage, account: String?, force: Bool = false,
    now: Date = Date(), fetch: () throws -> PeopleSnapshot,
    cancelled: () -> Bool = { false }, control: PeopleRefreshControl = PeopleRefreshControl(),
    publish: (_ operation: () throws -> Void) throws -> Void = { try $0() }
  ) throws -> PeopleRefreshResult {
    func stopped() -> Bool { control.isCancelled || cancelled() }
    guard !stopped() else { throw CancellationError() }
    let initial = try store.peopleRefreshState()
    let expectedAccount = account ?? initial.snapshot?.accountKey
    if let owner = initial.snapshot?.accountKey, owner != expectedAccount {
      throw PeopleRefreshError.foreignCache
    }
    if !force, let snapshot = initial.snapshot, PeopleCachePolicy.isFresh(snapshot, now: now) {
      return PeopleRefreshResult(
        resources: try store.readResources(account: snapshot.accountKey, now: now),
        outcome: .freshCache)
    }
    let lease = try SnapshotFetchLease(url: store.peopleFetchLeaseURL())
    func completedResources(_ state: PeopleRefreshState) throws -> SharedPeopleResources? {
      guard let completed = try lease.completedRevision(), state.revision == completed,
        let owner = state.snapshot?.accountKey,
        expectedAccount == nil || expectedAccount == owner,
        let candidate = try store.readResources(account: owner, now: now),
        candidate.ticket.revision == completed,
        PeopleCachePolicy.isFresh(candidate.snapshot, now: now)
      else { return nil }
      return candidate
    }
    return try withExtendedLifetime(lease) {
      if try !lease.tryAcquire() {
        let deadline = DispatchTime.now().uptimeNanoseconds + 2_000_000_000
        var acquired = false
        while !acquired && !Thread.isMainThread
          && DispatchTime.now().uptimeNanoseconds < deadline
        {
          guard !stopped() else { throw CancellationError() }
          Thread.sleep(forTimeInterval: 0.01)
          acquired = try lease.tryAcquire()
        }
        // A follower never turns a failed, cancelled or cleared leader into a second request.
        var resources = try expectedAccount.flatMap {
          try store.readResources(account: $0, now: now)
        }
        let completed = acquired ? try lease.completedRevision() : nil
        if expectedAccount == nil, acquired {
          resources = try completedResources(store.peopleRefreshState())
        }
        return PeopleRefreshResult(
          resources: resources,
          outcome: !acquired
            ? .inFlight
            : resources.map {
              $0.ticket.revision == completed && PeopleCachePolicy.isFresh($0.snapshot, now: now)
            } == true
              ? .peerRefresh : .peerUnavailable)
      }
      guard !stopped() else { throw CancellationError() }
      let current = try store.peopleRefreshState()
      if current.revision != initial.revision,
        let resources = try completedResources(current)
      {
        return PeopleRefreshResult(resources: resources, outcome: .peerRefresh)
      }
      guard current.snapshot?.accountKey == initial.snapshot?.accountKey else {
        throw SnapshotError.staleRefresh
      }
      if let snapshot = current.snapshot, PeopleCachePolicy.isFresh(snapshot, now: now),
        !force || current.revision != initial.revision
      {
        return PeopleRefreshResult(
          resources: try store.readResources(account: snapshot.accountKey, now: now),
          outcome: .freshCache)
      }
      guard current.revision == initial.revision else { throw SnapshotError.staleRefresh }
      try lease.recordCompletion(nil)
      let ticket = try store.beginPeopleRefresh(matching: current)
      control.began(ticket)
      let value = try fetch()
      guard !stopped() else { throw CancellationError() }
      if let expectedAccount, value.accountKey != expectedAccount {
        throw SnapshotError.accountChanged
      }
      try control.publish {
        guard !cancelled() else { throw CancellationError() }
        try publish { try store.write(value, for: ticket) }
      }
      guard !stopped() else { throw CancellationError() }
      let resources = try store.readResources(account: value.accountKey, now: now)
      guard let resources else { throw SnapshotError.staleRefresh }
      try lease.recordCompletion(resources.ticket.revision)
      return PeopleRefreshResult(resources: resources, outcome: .fetched)
    }
  }
}

extension SnapshotStore: PeopleRefreshStorage where Value == PeopleSnapshot {
  func peopleFetchLeaseURL() throws -> URL { try fileURL("fetch-lock") }

  func peopleRefreshState() throws -> PeopleRefreshState {
    try coordinated(exclusive: false) {
      try PeopleRefreshState(snapshot: readSnapshot(), revision: revision())
    }
  }

  func beginPeopleRefresh(matching state: PeopleRefreshState) throws -> RefreshTicket {
    try coordinated(exclusive: true) {
      guard try revision() == state.revision,
        try readSnapshot()?.accountKey == state.snapshot?.accountKey
      else { throw SnapshotError.staleRefresh }
      // Compare and advance together: even an empty-cache clear invalidates old work.
      let revision = UUID()
      let url = try fileURL("revision")
      try Data(revision.uuidString.utf8).write(to: url, options: [.atomic])
      try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
      return RefreshTicket(store: identity, revision: revision, account: state.snapshot?.accountKey)
    }
  }
}
