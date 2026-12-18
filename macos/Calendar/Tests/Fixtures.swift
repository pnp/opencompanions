import Foundation

enum CalendarFixtures {
  static func snapshot(
    _ source: CalendarSnapshot = .preview, owner: String? = nil, query: String? = nil,
    refreshed: Date? = nil, events: [CalendarEvent]? = nil
  ) -> CalendarSnapshot {
    CalendarSnapshot(
      version: source.version, tenant: source.tenant, owner: owner ?? source.owner,
      refreshed: refreshed.map { UInt64($0.timeIntervalSince1970) } ?? source.refreshed,
      start: source.start, end: source.end, timeZone: source.timeZone,
      query: query ?? source.query, partial: source.partial, events: events ?? source.events)
  }

  static func event(
    start: String, end: String, allDay: Bool = false, cancelled: Bool = false,
    joinFrom: Int64? = nil
  ) -> CalendarEvent {
    CalendarEvent(
      id: "fixture-time", uid: "", subject: "Synthetic meeting", start: start, end: end,
      allDay: allDay, cancelled: cancelled, recurring: false, location: "", availability: "busy",
      organizer: "", organizerAddress: "", attendees: [], moreAttendees: 0,
      joinURL: "https://teams.microsoft.com/l/meetup-join/synthetic",
      webURL: "https://outlook.office.com/calendar/item/synthetic", joinAvailableFrom: joinFrom)
  }
}

final class FixtureCalendarStore: CalendarCacheAccess, @unchecked Sendable {
  private let lock = NSLock()
  private var value: CalendarSnapshot?
  private var revision = UUID()
  private var clock = CalendarSnapshot.previewDate
  private var calls: [String: Int] = [:]
  private var launches = 0
  private var copies = 0
  private var gate: DispatchSemaphore?
  private var failure = false
  private var brokerFailure: WorkerFailure?
  private var ownerOverride: String?
  private var completed = 0
  private var deniedClear = false

  init(_ value: CalendarSnapshot? = .preview) { self.value = value }

  func read() throws -> CalendarSnapshot? {
    lock.lock()
    defer { lock.unlock() }
    return value
  }
  func beginRefresh(account: String?) throws -> RefreshTicket {
    lock.lock()
    defer { lock.unlock() }
    guard value?.accountKey == account else { throw SnapshotError.staleRefresh }
    revision = UUID()
    return RefreshTicket(store: "calendar-fixture", revision: revision, account: value?.accountKey)
  }
  func write(_ value: CalendarSnapshot, for ticket: RefreshTicket) throws {
    lock.lock()
    defer { lock.unlock() }
    _ = try value.validated(now: clock)
    guard ticket.store == "calendar-fixture", ticket.revision == revision else {
      throw SnapshotError.staleRefresh
    }
    guard self.value?.accountKey == ticket.account,
      self.value == nil || self.value?.accountKey == value.accountKey
    else { throw SnapshotError.accountChanged }
    self.value = value
    revision = UUID()
  }
  func detailTicket(account: String, matching predicate: (CalendarSnapshot) -> Bool) throws
    -> RefreshTicket
  {
    lock.lock()
    defer { lock.unlock() }
    guard let value, value.accountKey == account, predicate(value) else {
      throw SnapshotError.staleRefresh
    }
    return RefreshTicket(store: "calendar-fixture", revision: revision, account: account)
  }
  func isCurrent(_ ticket: RefreshTicket) throws -> Bool {
    lock.lock()
    defer { lock.unlock() }
    return ticket.store == "calendar-fixture" && ticket.revision == revision
      && ticket.account == value?.accountKey
  }
  func clear() throws {
    lock.lock()
    defer { lock.unlock() }
    guard !deniedClear else { throw SnapshotError.coordination(13) }
    value = nil
    revision = UUID()
  }
  func clear(for ticket: RefreshTicket) throws {
    lock.lock()
    defer { lock.unlock() }
    guard ticket.store == "calendar-fixture", ticket.revision == revision,
      ticket.account == value?.accountKey
    else { throw SnapshotError.staleRefresh }
    guard !deniedClear else { throw SnapshotError.coordination(13) }
    value = nil
    revision = UUID()
  }
  func replace(_ value: CalendarSnapshot?) {
    lock.lock()
    defer { lock.unlock() }
    self.value = value
    revision = UUID()
  }
  func setFailure(_ enabled: Bool) {
    lock.lock()
    defer { lock.unlock() }
    failure = enabled
  }
  func setBrokerFailure(_ value: WorkerFailure?) {
    lock.lock()
    defer { lock.unlock() }
    brokerFailure = value
  }
  func denyClear(_ enabled: Bool) {
    lock.lock()
    defer { lock.unlock() }
    deniedClear = enabled
  }
  func setOwner(_ owner: String?) {
    lock.lock()
    defer { lock.unlock() }
    ownerOverride = owner
  }
  func advance(_ seconds: TimeInterval) {
    lock.lock()
    defer { lock.unlock() }
    clock = clock.addingTimeInterval(seconds)
  }
  func now() -> Date {
    lock.lock()
    defer { lock.unlock() }
    return clock
  }
  func block() -> DispatchSemaphore {
    lock.lock()
    defer { lock.unlock() }
    let value = DispatchSemaphore(value: 0)
    gate = value
    return value
  }
  func count(_ mode: String) -> Int {
    lock.lock()
    defer { lock.unlock() }
    return calls[mode] ?? 0
  }
  var effects: (launches: Int, copies: Int, completed: Int) {
    lock.lock()
    defer { lock.unlock() }
    return (launches, copies, completed)
  }
  private func launch(copy: Bool) -> Bool {
    lock.lock()
    defer { lock.unlock() }
    if copy { copies += 1 } else { launches += 1 }
    return true
  }

  private func exchange(mode: String, body: Data?) throws -> Data {
    lock.lock()
    calls[mode, default: 0] += 1
    let now = clock
    let shouldFail = failure
    let brokerError = brokerFailure
    let owner = ownerOverride
    let held = gate
    gate = nil
    lock.unlock()
    defer {
      lock.lock()
      completed += 1
      lock.unlock()
    }
    if let held, held.wait(timeout: .now() + 5) != .success { throw WorkerError.timedOut }
    if let brokerError { throw WorkerError.diagnostic(brokerError) }
    if shouldFail { throw WorkerError.timedOut }
    let fixture = CalendarSnapshot.preview
    if mode == "--verify-owner" {
      return try JSONEncoder().encode(
        PeopleSnapshot(
          version: 1, tenant: fixture.tenant, owner: owner ?? fixture.owner,
          refreshed: UInt64(now.timeIntervalSince1970), people: []))
    }
    guard mode == "--calendar-window", let body else { throw WorkerError.invalidFrame }
    let request = try JSONDecoder().decode(CalendarRequest.self, from: body)
    guard request.query.isEmpty else { throw SnapshotError.invalidData }
    let events = fixture.events.filter {
      $0.startDate < CalendarDate.parse(request.end)!
        && $0.endDate > CalendarDate.parse(request.start)!
    }
    return try JSONEncoder().encode(
      CalendarSnapshot(
        version: 1, tenant: fixture.tenant, owner: owner ?? fixture.owner,
        refreshed: UInt64(now.timeIntervalSince1970), start: request.start, end: request.end,
        timeZone: request.timeZone, query: request.query,
        partial: false, events: events))
  }

  var dependencies: CalendarDependencies {
    CalendarDependencies(
      store: { self }, exchange: { _, mode, body in try self.exchange(mode: mode, body: body) },
      now: { self.now() }, zone: { TimeZone(identifier: "Europe/Oslo")! }, people: { _ in nil },
      open: { _ in self.launch(copy: false) }, copy: { _ in self.launch(copy: true) })
  }
}
