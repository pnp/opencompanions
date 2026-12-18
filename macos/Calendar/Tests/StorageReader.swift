import Foundation

@main
enum CalendarStorageReader {
  static func main() {
    do {
      var checks = 0
      func check(_ value: Bool) throws {
        guard value else { throw SnapshotError.invalidData }
        checks += 1
      }
      var store = try CalendarStore.configured()
      store.namespace = "storage-probe-calendar"
      let fixture = CalendarSnapshot.preview
      func copy(owner: String? = nil, query: String = "") -> CalendarSnapshot {
        CalendarSnapshot(
          version: 1, tenant: fixture.tenant, owner: owner ?? fixture.owner,
          refreshed: fixture.refreshed,
          start: fixture.start, end: fixture.end, timeZone: fixture.timeZone, query: query,
          partial: false, events: fixture.events)
      }
      try check(try store.read()?.events == fixture.events)
      let encrypted = try Data(contentsOf: store.fileURL())
      try check(encrypted.range(of: Data(fixture.events[0].subject.utf8)) == nil)
      let old = try store.beginRefresh()
      let current = try store.beginRefresh()
      do {
        try store.write(fixture, for: old)
        throw SnapshotError.invalidData
      } catch SnapshotError.staleRefresh { checks += 1 }
      try store.write(fixture, for: current)
      let selected = try store.detailTicket(account: fixture.accountKey)
      do {
        try store.write(copy(query: "private search"), for: selected)
        throw SnapshotError.invalidData
      } catch SnapshotError.invalidData { checks += 1 }
      try check(try store.read()?.query.isEmpty == true)
      let other = copy(owner: "00000000-0000-4000-8000-000000000003")
      do {
        try store.write(other, for: selected)
        throw SnapshotError.invalidData
      } catch SnapshotError.accountChanged { checks += 1 }
      try store.clear()
      try store.write(other, for: store.beginRefresh())
      let newer = try store.detailTicket(account: other.accountKey)
      do {
        _ = try store.beginRefresh(account: fixture.accountKey)
        throw SnapshotError.invalidData
      } catch SnapshotError.staleRefresh { checks += 1 }
      try check(try store.isCurrent(newer))
      do {
        try store.clear(for: selected)
        throw SnapshotError.invalidData
      } catch SnapshotError.staleRefresh { checks += 1 }
      try check(try store.read()?.accountKey == other.accountKey)
      let matching = try store.detailTicket(account: other.accountKey)
      try store.clear(for: matching)
      try check(try store.read() == nil)
      do {
        try store.write(other, for: matching)
        throw SnapshotError.invalidData
      } catch SnapshotError.staleRefresh { checks += 1 }
      try store.write(fixture, for: store.beginRefresh())
      print("{\"sandboxed_calendar_cache\":\"passed\",\"checks\":\(checks)}")
    } catch {
      print("{\"sandboxed_calendar_cache\":\"failed\"}")
      exit(2)
    }
  }
}
