import Foundation

private final class CalendarPeopleSource: @unchecked Sendable {
  private let lock = NSLock()
  private var resource: SharedPeopleResources?
  private var requests = 0
  private var finished = false
  private var cancelled = false
  let gate = DispatchSemaphore(value: 0)
  let failure: Error?

  init(_ resource: SharedPeopleResources, failure: Error? = nil) {
    self.resource = resource
    self.failure = failure
  }

  func read() -> SharedPeopleResources? {
    lock.lock()
    defer { lock.unlock() }
    return resource
  }

  var status: (count: Int, finished: Bool, cancelled: Bool) {
    lock.lock()
    defer { lock.unlock() }
    return (requests, finished, cancelled)
  }

  func refresh(_ worker: WorkerRequest) throws -> SharedPeopleResources? {
    lock.lock()
    requests += 1
    lock.unlock()
    guard gate.wait(timeout: .now() + 4) == .success else { throw WorkerError.timedOut }
    lock.lock()
    defer { lock.unlock() }
    finished = true
    cancelled = worker.isCancelled
    if let failure { throw failure }
    resource = nil
    return nil
  }
}

@MainActor
enum CalendarPeopleRefreshTests {
  static func run() throws -> Int {
    var checks = 0
    func check(_ condition: Bool, line: Int = #line) throws {
      guard condition else { throw NSError(domain: "CalendarPeopleRefresh", code: line) }
      checks += 1
    }
    func until(_ condition: () -> Bool) throws {
      let end = Date().addingTimeInterval(3)
      while !condition() && Date() < end {
        RunLoop.main.run(until: Date().addingTimeInterval(0.01))
      }
      try check(condition())
    }
    let people = PhotoFixtures.people()
    let image = try PhotoFixtures.image()
    let person = people.people[0]
    for mode in [
      "fresh", "clear", "cancel", "failure", "owner", "owner-diagnostic", "owner-replaced",
      "foreign",
    ] {
      let cache = FixtureCalendarStore()
      let home = PeopleSnapshot(
        version: 1, tenant: people.tenant, owner: people.owner,
        refreshed: UInt64(cache.now().timeIntervalSince1970) - (mode == "fresh" ? 0 : 901),
        people: people.people)
      let resources = SharedPeopleResources(
        snapshot: home,
        photos: PhotoCache(
          version: 1, tenant: home.tenant, owner: home.owner,
          entries: [
            person.key(in: home): CachedPhoto(
              address: person.email, fetched: home.refreshed, data: image)
          ]),
        ticket: RefreshTicket(store: "people-fixture", revision: UUID(), account: home.accountKey))
      let failure: Error? =
        mode == "failure"
        ? WorkerError.timedOut
        : mode == "owner-diagnostic"
          ? WorkerError.diagnostic(WorkerFailure(stage: .ownerMismatch, code: 0))
          : mode.hasPrefix("owner")
            ? SnapshotError.accountChanged
            : mode == "foreign" ? PeopleRefreshError.foreignCache : nil
      let source = CalendarPeopleSource(resources, failure: failure)
      defer { source.gate.signal() }
      var dependencies = cache.dependencies
      if mode == "foreign" {
        let otherOwner = "00000000-0000-4000-8000-000000000003"
        cache.replace(CalendarFixtures.snapshot(owner: otherOwner))
        cache.setOwner(otherOwner)
      }
      dependencies.people = { account in
        let value = source.read()
        return value?.snapshot.accountKey == account ? value : nil
      }
      dependencies.refreshPeople = { _, worker in try source.refresh(worker) }
      let model = CalendarModel(dependencies: dependencies)
      model.start()
      if mode != "foreign" { try until { model.photo(address: person.email) == image } }
      if mode == "fresh" {
        try check(source.status.count == 0)
      } else {
        try until { source.status.count == 1 }
        try check(!model.busy && !model.dayEvents.isEmpty)
        model.select(model.dayEvents[0])
        try check(source.status.count == 1)
        if mode == "cancel" { model.clear() }
        let replacement = CalendarFixtures.snapshot(owner: "00000000-0000-4000-8000-000000000003")
        if mode == "owner-replaced" { cache.replace(replacement) }
        source.gate.signal()
        try until { source.status.finished }
        if mode == "failure" {
          RunLoop.main.run(until: Date().addingTimeInterval(0.05))
          try check(model.photo(address: person.email) == image && model.message == nil)
        } else if mode == "foreign" {
          RunLoop.main.run(until: Date().addingTimeInterval(0.05))
          let account = try cache.read()?.accountKey
          try check(account != nil && account != home.accountKey)
          try check(model.snapshot?.accountKey == account && model.message == nil)
          try check(model.photo(address: person.email) == nil)
          source.gate.signal()
          model.refresh()
          try until { !model.busy && source.status.count == 2 }
          RunLoop.main.run(until: Date().addingTimeInterval(0.05))
          try check(model.snapshot?.accountKey == account)
          try check(try cache.read()?.accountKey == account)
        } else {
          try until { model.photo(address: person.email) == nil }
          if mode == "cancel" { try check(source.status.cancelled && model.snapshot == nil) }
          if mode.hasPrefix("owner") {
            try until { model.snapshot == nil }
            try check(model.selectedEvent == nil)
            if mode == "owner-replaced" {
              try check(try cache.read()?.accountKey == replacement.accountKey)
            } else {
              try check(try cache.read() == nil)
            }
            model.reopen()
            try check(model.snapshot == nil && !model.busy)
          }
        }
      }
      model.shutdown()
    }
    return checks
  }
}
