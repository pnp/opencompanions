import Foundation

/// Signed, synthetic cross-process probe. Never uses the production People namespace.
@main
enum PeopleRefreshProbe {
  static func emit(_ text: String) throws {
    try FileHandle.standardOutput.write(contentsOf: Data((text + "\n").utf8))
  }

  static func main() {
    DispatchQueue.global(qos: .userInitiated).async {
      run()
      exit(0)
    }
    dispatchMain()
  }

  static func run() {
    do {
      let mode = CommandLine.arguments.dropFirst().first ?? "read"
      if mode == "lease-lock" || mode == "lease-try" {
        guard CommandLine.arguments.count == 3 else { throw SnapshotError.invalidData }
        let url = URL(fileURLWithPath: CommandLine.arguments[2])
        guard url.lastPathComponent == "storage-probe-people-refresh.fetch-lock" else {
          throw SnapshotError.invalidData
        }
        let lease = try SnapshotFetchLease(url: url)
        try withExtendedLifetime(lease) {
          let acquired = try lease.tryAcquire()
          try emit("{\"acquired\":\(acquired)}")
          if acquired && mode == "lease-lock" {
            _ = try FileHandle.standardInput.read(upToCount: 1)
          }
        }
        return
      }
      var store = try SharedStore.configured()
      store.namespace = "storage-probe-people-refresh"
      let base = PeopleSnapshot.preview
      let fresh = PeopleSnapshot(
        version: 1, tenant: base.tenant, owner: base.owner,
        refreshed: UInt64(Date().timeIntervalSince1970), people: base.people)
      switch mode {
      case "stale", "fresh", "other":
        try store.clear()
        let fixture = PeopleSnapshot(
          version: 1, tenant: fresh.tenant,
          owner: mode == "other" ? "00000000-0000-4000-8000-000000000003" : fresh.owner,
          refreshed: fresh.refreshed - (mode == "stale" ? 901 : 0), people: fresh.people)
        try store.write(fixture, for: store.beginRefresh())
        try emit("{\"seeded\":true}")
      case "clear", "cleanup":
        try store.clear()
        if mode == "cleanup" { try store.removeTestKey() }
        try emit("{\"cleared\":true}")
      case "read":
        let state = try store.peopleRefreshState()
        try emit("{\"present\":\(state.snapshot != nil)}")
      case "lock":
        let lease = try SnapshotFetchLease(url: store.peopleFetchLeaseURL())
        guard try lease.tryAcquire() else { throw SnapshotError.coordination(EBUSY) }
        try withExtendedLifetime(lease) {
          try emit("{\"locked\":true}")
          _ = try FileHandle.standardInput.read(upToCount: 1)
        }
      case "try-lock":
        let lease = try SnapshotFetchLease(url: store.peopleFetchLeaseURL())
        try emit("{\"acquired\":\(try lease.tryAcquire())}")
      case "refresh", "force", "pending", "pending-failure", "pending-cancel":
        let control = PeopleRefreshControl()
        var fetches = 0
        let result = try PeopleRefreshCoordinator.refresh(
          store: store, account: fresh.accountKey, force: mode != "refresh",
          fetch: {
            fetches += 1
            if mode.hasPrefix("pending") {
              try emit("{\"fetch\":\"ready\"}")
              guard try FileHandle.standardInput.read(upToCount: 1)?.count == 1 else {
                throw SnapshotError.invalidData
              }
              if mode == "pending-failure" { throw SnapshotError.invalidData }
              if mode == "pending-cancel" { control.cancel() }
            }
            return fresh
          }, control: control)
        try emit(
          "{\"fetches\":\(fetches),\"did_fetch\":\(result.didFetch),"
            + "\"in_flight\":\(result.inFlight),\"outcome\":\"\(result.outcome)\","
            + "\"resources\":\(result.resources != nil)}")
      default: throw SnapshotError.invalidData
      }
    } catch SnapshotError.staleRefresh {
      try? emit("{\"rejected\":\"stale\"}")
    } catch SnapshotError.accountChanged {
      try? emit("{\"rejected\":\"owner\"}")
    } catch is CancellationError {
      try? emit("{\"rejected\":\"cancelled\"}")
    } catch {
      try? emit("{\"rejected\":\"failed\"}")
      exit(2)
    }
  }
}
