import Foundation

@MainActor
enum CalendarModelTests {
  static func run() throws -> Int {
    var checks = 0
    func check(_ condition: @autoclosure () throws -> Bool, line: Int = #line) throws {
      guard try condition() else { throw NSError(domain: "CalendarModelCheck", code: line) }
      checks += 1
    }
    func until(_ condition: () -> Bool) throws {
      let end = Date().addingTimeInterval(4)
      while !condition() && Date() < end {
        RunLoop.main.run(until: Date().addingTimeInterval(0.01))
      }
      try check(condition())
    }
    func wait(_ model: CalendarModel) throws {
      try until { !model.busy && !model.actionBusy }
    }
    let cache = FixtureCalendarStore()
    let model = CalendarModel(dependencies: cache.dependencies)
    model.start()
    try check(!model.busy && cache.count("--calendar-window") == 0)
    try check(!model.dayEvents.isEmpty)
    model.reopen()
    try check(cache.count("--calendar-window") == 0 && cache.count("--verify-owner") == 0)
    let restarted = CalendarModel(dependencies: cache.dependencies)
    restarted.start()
    try check(cache.count("--calendar-window") == 0)
    restarted.shutdown()
    try check(try cache.read()?.query.isEmpty == true)
    model.refresh()
    try wait(model)
    try check(cache.count("--calendar-window") == 1)
    cache.advance(301)
    model.reopen()
    try check(model.busy && !model.dayEvents.isEmpty && model.updatingCachedResults)
    try wait(model)
    try check(cache.count("--calendar-window") == 2)
    cache.setFailure(true)
    cache.advance(301)
    model.reopen()
    try wait(model)
    try check(model.snapshot != nil && model.message != nil && !model.dayEvents.isEmpty)
    cache.setFailure(false)
    model.refresh()
    try wait(model)
    let event = model.dayEvents.first { $0.canJoin(at: cache.now()) }!
    model.select(event)
    model.perform(.copyLink, event: event)
    try wait(model)
    try check(cache.count("--verify-owner") == 1 && cache.effects.copies == 1)
    model.perform(.outlook, event: event)
    try wait(model)
    try check(cache.count("--verify-owner") == 2 && cache.effects.launches == 1)

    let hold = cache.block()
    model.perform(.outlook, event: event)
    try until { cache.count("--verify-owner") == 3 }
    try cache.clear()
    hold.signal()
    try wait(model)
    try check(cache.effects.launches == 1 && model.message != nil)
    try check(model.snapshot == nil && model.selectedEvent == nil)
    model.reopen()
    try wait(model)
    try check(model.snapshot != nil)
    let selected = model.dayEvents.first!
    model.select(selected)
    cache.setOwner("00000000-0000-4000-8000-000000000003")
    model.perform(.outlook, event: selected)
    try wait(model)
    try check(model.snapshot == nil && model.selectedEvent == nil)
    try check(try cache.read() == nil)
    let fetches = cache.count("--calendar-window")
    model.reopen()
    try check(cache.count("--calendar-window") == fetches && model.snapshot == nil)
    cache.setOwner(nil)
    model.refresh()
    try wait(model)
    try check(model.snapshot != nil)
    model.clear()
    model.reopen()
    try check(model.snapshot == nil && !model.busy)
    model.shutdown()

    let pendingCache = FixtureCalendarStore(nil)
    let pending = CalendarModel(dependencies: pendingCache.dependencies)
    let blocked = pendingCache.block()
    pending.start()
    try until { pendingCache.count("--calendar-window") == 1 }
    pending.clear()
    blocked.signal()
    try until { pendingCache.effects.completed == 1 }
    RunLoop.main.run(until: Date().addingTimeInterval(0.05))
    try check(pending.snapshot == nil && (try pendingCache.read()) == nil)
    pending.shutdown()

    let rejectedCache = FixtureCalendarStore()
    let rejected = CalendarModel(dependencies: rejectedCache.dependencies)
    rejectedCache.denyClear(true)
    rejectedCache.setOwner("00000000-0000-4000-8000-000000000003")
    let rejectedEvent = rejected.dayEvents.first!
    rejected.perform(.outlook, event: rejectedEvent)
    try wait(rejected)
    try check(rejected.snapshot == nil && (try rejectedCache.read()) != nil)
    rejectedCache.setFailure(true)
    rejected.refresh()
    try wait(rejected)
    rejected.reopen()
    try check(rejected.snapshot == nil && !rejected.busy)
    rejected.route(
      CalendarRoute.url(event: rejectedEvent, account: CalendarSnapshot.preview.accountKey))
    try check(rejected.selectedEvent == nil && rejected.snapshot == nil)
    rejected.shutdown()

    let replacedCache = FixtureCalendarStore()
    let replaced = CalendarModel(dependencies: replacedCache.dependencies)
    let newer = CalendarFixtures.snapshot(owner: "00000000-0000-4000-8000-000000000003")
    replacedCache.replace(newer)
    replacedCache.setOwner(newer.owner)
    let newerTicket = try replacedCache.detailTicket(account: newer.accountKey) { _ in true }
    replaced.refresh()
    try wait(replaced)
    try check(try replacedCache.read()?.accountKey == newer.accountKey)
    try check(try replacedCache.isCurrent(newerTicket))
    try check(replacedCache.count("--calendar-window") == 0)
    replaced.reopen()
    try check(replaced.snapshot?.accountKey == newer.accountKey)
    replaced.shutdown()

    let restoredCache = FixtureCalendarStore()
    let restored = CalendarModel(loadCache: false, dependencies: restoredCache.dependencies)
    restored.refresh()
    try wait(restored)
    try check(restored.snapshot?.accountKey == CalendarSnapshot.preview.accountKey)
    try check(restoredCache.count("--calendar-window") == 1)
    restored.shutdown()

    let empty = CalendarFixtures.snapshot(events: [])
    let emptyCache = FixtureCalendarStore(empty)
    let emptyModel = CalendarModel(dependencies: emptyCache.dependencies)
    emptyModel.start()
    try check(emptyCache.count("--calendar-window") == 0 && emptyModel.visibleEvents.isEmpty)
    emptyModel.shutdown()

    let setupCache = FixtureCalendarStore(nil)
    setupCache.setBrokerFailure(WorkerFailure(stage: .broker, code: -51410, aadsts: 65002))
    let setup = CalendarModel(dependencies: setupCache.dependencies)
    setup.start()
    try wait(setup)
    try check(setup.registrationRequired && setup.snapshot == nil)
    try check(setup.message?.contains("65002") == true)
    setup.clear()
    try check(!setup.registrationRequired)
    setupCache.setBrokerFailure(nil)
    setup.refresh()
    try wait(setup)
    try check(setup.snapshot != nil && !setup.registrationRequired)
    setup.shutdown()

    let navigationCache = FixtureCalendarStore()
    let navigation = CalendarModel(dependencies: navigationCache.dependencies)
    navigation.changeDay(CalendarDate.day("2027-01-15", zone: navigation.timeZone)!)
    try wait(navigation)
    try check(navigationCache.count("--calendar-window") == 1)
    try check(
      navigation.snapshot?.covers(navigation.selectedDay, zone: navigation.timeZone) == true)
    navigation.shutdown()

    let joinCache = FixtureCalendarStore()
    let joining = CalendarModel(dependencies: joinCache.dependencies)
    let next = joining.nextJoinableEvent!
    joining.changeDay(CalendarDate.addingDays(1, to: joining.selectedDay, zone: joining.timeZone))
    try check(!joining.visibleEvents.contains(next) && joining.nextJoinableEvent == next)
    joining.joinNext()
    try wait(joining)
    try check(joinCache.effects.launches == 1 && joinCache.count("--verify-owner") == 1)
    try check(joining.selectedEvent == nil)
    joinCache.advance(6 * 3600)
    joining.tick()
    try check(joining.nextJoinableEvent == nil)
    joining.joinNext()
    try check(joinCache.effects.launches == 1)
    let future = CalendarDate.window(
      CalendarDate.day("2027-01-15", zone: joining.timeZone)!, zone: joining.timeZone)
    joining.snapshot = CalendarSnapshot(
      version: 1, tenant: CalendarSnapshot.preview.tenant, owner: CalendarSnapshot.preview.owner,
      refreshed: CalendarSnapshot.preview.refreshed, start: CalendarDate.utc(future.start),
      end: CalendarDate.utc(future.end), timeZone: joining.timeZone.identifier,
      query: "", partial: false, events: [next])
    try check(joining.nextJoinableEvent == nil)
    joining.shutdown()

    let people = PhotoFixtures.people()
    let photoHome = PeopleSnapshot(
      version: 1, tenant: people.tenant, owner: people.owner,
      refreshed: CalendarSnapshot.preview.refreshed, people: people.people)
    let person = photoHome.people[0]
    let image = try PhotoFixtures.image()
    let resources = SharedPeopleResources(
      snapshot: photoHome,
      photos: PhotoCache(
        version: 1, tenant: photoHome.tenant, owner: photoHome.owner,
        entries: [
          person.key(in: photoHome): CachedPhoto(
            address: person.email, fetched: photoHome.refreshed, data: image)
        ]),
      ticket: RefreshTicket(
        store: "people-fixture", revision: UUID(), account: photoHome.accountKey))
    let photoStore = FixtureCalendarStore()
    var photoDependencies = photoStore.dependencies
    photoDependencies.people = { _ in resources }
    let photoModel = CalendarModel(dependencies: photoDependencies)
    photoModel.start()
    try until { photoModel.photo(address: person.email) != nil }
    try check(photoModel.photo(address: person.email.uppercased()) == image)
    try check(photoModel.photo(address: "unknown@example.invalid") == nil)
    try check(photoStore.count("--calendar-window") == 0 && photoStore.count("--verify-owner") == 0)
    photoModel.snapshot = CalendarFixtures.snapshot(owner: "00000000-0000-4000-8000-000000000003")
    try check(photoModel.photo(address: person.email) == nil)
    photoModel.snapshot = .preview
    photoStore.advance(48 * 3600)
    try check(photoModel.photo(address: person.email) == nil)
    photoModel.shutdown()
    checks += try CalendarPeopleRefreshTests.run()
    return checks
  }
}
