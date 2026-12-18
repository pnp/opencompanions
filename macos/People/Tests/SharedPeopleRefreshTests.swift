import Darwin
import Foundation

private final class RefreshTestCall: @unchecked Sendable {
  private let finished = DispatchSemaphore(value: 0)
  private var result: Result<PeopleRefreshResult, Error>?

  init(_ operation: @escaping @Sendable () throws -> PeopleRefreshResult) {
    DispatchQueue.global(qos: .userInitiated).async {
      self.result = Result { try operation() }
      self.finished.signal()
    }
  }

  func get() throws -> PeopleRefreshResult {
    guard finished.wait(timeout: .now() + 5) == .success, let result else {
      throw NSError(domain: "SharedPeopleRefreshTimeout", code: 1)
    }
    return try result.get()
  }
}

enum SharedPeopleRefreshTests {
  static func run() throws -> Int {
    var checks = 0
    func check(_ condition: Bool, line: Int = #line) throws {
      guard condition else { throw NSError(domain: "SharedPeopleRefreshCheck", code: line) }
      checks += 1
    }
    let now = Date()
    let base = PeopleSnapshot.preview
    func value(age: TimeInterval = 0, owner: String? = nil) -> PeopleSnapshot {
      PeopleSnapshot(
        version: 1, tenant: base.tenant, owner: owner ?? base.owner,
        refreshed: UInt64(now.addingTimeInterval(-age).timeIntervalSince1970),
        people: base.people)
    }
    let fresh = value()
    let stale = value(age: 901)
    let account = fresh.accountKey
    var calls = 0
    func fetch() -> PeopleSnapshot {
      calls += 1
      return fresh
    }
    let store = FixturePeopleStore(fresh, photos: nil)
    let hit = try PeopleRefreshCoordinator.refresh(
      store: store, account: account, now: now, fetch: fetch)
    try check(calls == 0 && !hit.didFetch && hit.outcome == .freshCache)
    _ = try PeopleRefreshCoordinator.refresh(
      store: store, account: account, force: true, now: now, fetch: fetch)
    try check(calls == 1 && store.writes == 1)
    _ = try PeopleRefreshCoordinator.refresh(
      store: store, account: account, force: true, now: now, fetch: fetch)
    try check(calls == 2 && store.writes == 2)

    let expired = FixturePeopleStore(stale, photos: nil)
    let refreshed = try PeopleRefreshCoordinator.refresh(
      store: expired, account: account, now: now, fetch: fetch)
    try check(calls == 3 && refreshed.didFetch && expired.writes == 1)
    _ = try PeopleRefreshCoordinator.refresh(
      store: expired, account: account, now: now, fetch: fetch)
    try check(calls == 3)

    let cancelledStore = FixturePeopleStore(stale, photos: nil)
    let worker = WorkerRequest()
    do {
      _ = try PeopleRefreshCoordinator.refresh(
        store: cancelledStore, account: account, now: now, fetch: { fresh },
        cancelled: { worker.isCancelled },
        publish: { operation in
          worker.cancel()
          try worker.whileActive(operation)
        })
      try check(false)
    } catch WorkerError.cancelled {
      try check(cancelledStore.writes == 0)
    }

    let other = value(owner: "00000000-0000-4000-8000-000000000003")
    do {
      _ = try PeopleRefreshCoordinator.refresh(
        store: expired, account: other.accountKey, now: now, fetch: fetch)
      try check(false)
    } catch PeopleRefreshError.foreignCache { try check(calls == 3) }
    do {
      _ = try PeopleRefreshCoordinator.refresh(
        store: expired, account: account, force: true, now: now, fetch: { other })
      try check(false)
    } catch SnapshotError.accountChanged {
      try check(try expired.read()?.accountKey == account && expired.writes == 1)
    }
    for action in ["clear", "owner", "cancel", "failure"] {
      let pending = FixturePeopleStore(stale, photos: nil)
      let control = PeopleRefreshControl()
      do {
        _ = try PeopleRefreshCoordinator.refresh(
          store: pending, account: account, now: now,
          fetch: {
            switch action {
            case "clear": try pending.clear()
            case "owner":
              try pending.clear()
              try pending.write(other, for: pending.beginRefresh())
            case "cancel": control.cancel()
            default: throw SnapshotError.invalidData
            }
            return fresh
          }, control: control)
        try check(false)
      } catch {
        try check(pending.writes == (action == "owner" ? 1 : 0))
        let persisted = try pending.read()
        try check(
          action == "clear"
            ? persisted == nil
            : persisted?.accountKey == (action == "owner" ? other.accountKey : account))
      }
      let lease = try SnapshotFetchLease(url: pending.peopleFetchLeaseURL())
      try check(try lease.tryAcquire())
    }

    let empty = FixturePeopleStore(nil, photos: nil)
    let beforeClear = try empty.peopleRefreshState()
    try empty.clear()
    do {
      _ = try empty.beginPeopleRefresh(matching: beforeClear)
      try check(false)
    } catch SnapshotError.staleRefresh { try check(true) }

    for action in ["completed", "cleared", "replaced"] {
      let shared = FixturePeopleStore(nil, photos: nil)
      let waiting = DispatchSemaphore(value: 0)
      let follower: RefreshTestCall
      do {
        let leaderLease = try SnapshotFetchLease(url: shared.peopleFetchLeaseURL())
        try check(try leaderLease.tryAcquire())
        follower = RefreshTestCall {
          try PeopleRefreshCoordinator.refresh(
            store: shared, account: nil, now: now,
            fetch: { throw NSError(domain: "UnexpectedColdFollowerFetch", code: 1) },
            cancelled: {
              waiting.signal()
              return false
            })
        }
        try check(waiting.wait(timeout: .now() + 3) == .success)
        try check(waiting.wait(timeout: .now() + 3) == .success)
        try shared.write(fresh, for: shared.beginRefresh())
        try leaderLease.recordCompletion(shared.peopleRefreshState().revision)
        if action != "completed" {
          try shared.clear()
          if action == "replaced" { try shared.write(other, for: shared.beginRefresh()) }
        }
        withExtendedLifetime(leaderLease) {}
      }
      let result = try follower.get()
      if action == "completed" {
        try check(
          result.outcome == .peerRefresh && result.resources?.snapshot.accountKey == account)
      } else {
        try check(result.outcome == .peerUnavailable && result.resources == nil)
      }
    }

    for action in ["completed", "cleared", "replaced"] {
      let shared = FixturePeopleStore(nil, photos: nil)
      let url = try shared.peopleFetchLeaseURL()
      shared.beforeLease {
        let peer = try SnapshotFetchLease(url: url)
        guard try peer.tryAcquire() else { throw SnapshotError.invalidData }
        try shared.write(fresh, for: shared.beginRefresh())
        try peer.recordCompletion(shared.peopleRefreshState().revision)
        if action != "completed" {
          try shared.clear()
          if action == "replaced" { try shared.write(other, for: shared.beginRefresh()) }
        }
        withExtendedLifetime(peer) {}
      }
      do {
        let result = try PeopleRefreshCoordinator.refresh(
          store: shared, account: nil, now: now,
          fetch: { throw NSError(domain: "UnexpectedImmediateFollowerFetch", code: 1) })
        try check(
          action == "completed" && result.outcome == .peerRefresh
            && result.resources?.snapshot.accountKey == account)
      } catch SnapshotError.staleRefresh {
        try check(action != "completed")
      }
    }

    let busy = FixturePeopleStore(stale, photos: nil)
    let lease = try SnapshotFetchLease(url: busy.peopleFetchLeaseURL())
    try check(try lease.tryAcquire())
    let busyResult = try withExtendedLifetime(lease) {
      try PeopleRefreshCoordinator.refresh(
        store: busy, account: account, now: now, fetch: fetch)
    }
    try check(busyResult.inFlight && !busyResult.didFetch && calls == 3)
    try check(busyResult.resources?.snapshot.accountKey == account && busy.writes == 0)
    let cancelled = PeopleRefreshControl()
    cancelled.cancel()
    do {
      _ = try PeopleRefreshCoordinator.refresh(
        store: busy, account: account, now: now, fetch: fetch, control: cancelled)
      try check(false)
    } catch is CancellationError { try check(calls == 3) }

    let path = try empty.peopleFetchLeaseURL()
    let symlink = path.appendingPathExtension("symlink")
    defer { try? FileManager.default.removeItem(at: symlink) }
    try FileManager.default.createSymbolicLink(at: symlink, withDestinationURL: path)
    do {
      _ = try SnapshotFetchLease(url: symlink)
      try check(false)
    } catch SnapshotError.coordination { try check(true) }
    let directory = path.appendingPathExtension("directory")
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false)
    defer { try? FileManager.default.removeItem(at: directory) }
    do {
      _ = try SnapshotFetchLease(url: directory)
      try check(false)
    } catch SnapshotError.coordination { try check(true) }

    for action in ["automatic", "force", "failure", "clear", "owner", "cancel"] {
      let shared = FixturePeopleStore(action == "force" ? fresh : stale, photos: nil)
      let entered = DispatchSemaphore(value: 0)
      let release = DispatchSemaphore(value: 0)
      let leader = RefreshTestCall {
        try PeopleRefreshCoordinator.refresh(
          store: shared, account: account, force: action == "force", now: now,
          fetch: {
            entered.signal()
            guard release.wait(timeout: .now() + 5) == .success else {
              throw SnapshotError.invalidData
            }
            if action == "failure" { throw SnapshotError.invalidData }
            return fresh
          })
      }
      try check(entered.wait(timeout: .now() + 5) == .success)
      defer { release.signal() }
      try check(try shared.read()?.accountKey == account)
      if action == "clear" || action == "owner" {
        try shared.clear()
        if action == "owner" {
          try shared.write(other, for: shared.beginRefresh())
        }
      }
      let cancellation = PeopleRefreshControl()
      if action == "cancel" { cancellation.cancel() }
      let follower = RefreshTestCall {
        try PeopleRefreshCoordinator.refresh(
          store: shared, account: account, force: action == "force", now: now,
          fetch: {
            throw NSError(domain: "UnexpectedFollowerFetch", code: 1)
          }, control: cancellation)
      }
      do {
        let following = try follower.get()
        try check(action != "cancel" && action != "owner" && following.inFlight)
        try check(following.resources != nil || action == "clear")
      } catch is CancellationError {
        try check(action == "cancel")
      } catch PeopleRefreshError.foreignCache {
        try check(action == "owner")
      }
      release.signal()
      do {
        let leading = try leader.get()
        try check(["automatic", "force", "cancel"].contains(action) && leading.didFetch)
      } catch {
        try check(["failure", "clear", "owner"].contains(action))
      }
      try check(shared.writes == (["failure", "clear"].contains(action) ? 0 : 1))
      let after = try shared.read()
      try check(
        action == "clear"
          ? after == nil
          : after?.accountKey == (action == "owner" ? other.accountKey : account))
    }
    return checks
  }
}

#if PEOPLE_REFRESH_TESTS
  @main
  enum SharedPeopleRefreshTestMain {
    static func main() throws {
      let checks = try SharedPeopleRefreshTests.run()
      print("{\"shared_people_refresh_checks\":\(checks),\"result\":\"passed\"}")
    }
  }
#endif
