import Foundation
import SwiftUI
import WidgetKit

@MainActor
final class CalendarModel: ObservableObject {
  @Published var snapshot: CalendarSnapshot?
  @Published var selectedDay: Date
  @Published var viewMode = CalendarViewMode.day
  @Published var selectedEvent: CalendarEvent?
  @Published var busy = false
  @Published var actionBusy = false
  @Published var message: String?
  @Published var registrationRequired = false
  @Published var now: Date
  @Published private var sharedPeople: SharedPeopleResources?
  private let dependencies: CalendarDependencies
  private var windowWorker: WorkerRequest?
  private var actionWorker: WorkerRequest?
  private var peopleWorker: WorkerRequest?
  private var peopleAccount: String?
  private var windowGeneration = UUID()
  private var actionGeneration = UUID()
  private var photosGeneration = UUID()
  private var suppressAutomaticRefresh = false
  private var priorZone: String

  init(
    cached: CalendarSnapshot? = nil, loadCache: Bool = true,
    dependencies: CalendarDependencies = .live
  ) {
    self.dependencies = dependencies
    now = dependencies.now()
    selectedDay = CalendarDate.calendar(dependencies.zone()).startOfDay(for: dependencies.now())
    priorZone = dependencies.zone().identifier
    snapshot = cached
    if cached == nil && loadCache {
      do { snapshot = try dependencies.store().read() } catch {
        message = "The local calendar cache is unavailable. Clear it to reconnect."
      }
    }
  }

  var timeZone: TimeZone { dependencies.zone() }
  var dayEvents: [CalendarEvent] {
    (snapshot?.events ?? []).filter { $0.occurs(on: selectedDay, zone: timeZone) }
      .sorted { ($0.allDay ? 0 : 1, $0.start, $0.id) < ($1.allDay ? 0 : 1, $1.start, $1.id) }
  }
  var agendaEvents: [CalendarEvent] {
    let first = CalendarDate.calendar(timeZone).startOfDay(for: selectedDay)
    let last = CalendarDate.addingDays(7, to: first, zone: timeZone)
    return (snapshot?.events ?? []).filter {
      guard let interval = $0.interval(zone: timeZone) else { return false }
      return interval.start < last && interval.end > first
    }.sorted { ($0.start, $0.id) < ($1.start, $1.id) }
  }
  var visibleEvents: [CalendarEvent] {
    viewMode == .day ? dayEvents : agendaEvents
  }
  var blockingSearch: Bool { busy && visibleEvents.isEmpty }
  var updatingCachedResults: Bool { busy && !visibleEvents.isEmpty }
  var nextJoinableEvent: CalendarEvent? {
    guard let snapshot, snapshot.covers(now, zone: timeZone) else { return nil }
    return snapshot.events.filter { $0.canJoin(at: now) }
      .min { ($0.start, $0.id) < ($1.start, $1.id) }
  }

  func joinNext() {
    guard let event = nextJoinableEvent else { return }
    perform(.join, event: event)
  }

  func start() {
    guard !suppressAutomaticRefresh else { return }
    loadWindow(force: false)
  }

  func reopen() {
    guard !busy else { return }
    cancelAction()
    selectedEvent = nil
    now = dependencies.now()
    selectedDay = CalendarDate.calendar(timeZone).startOfDay(for: now)
    guard !suppressAutomaticRefresh else { return }
    do {
      snapshot = try dependencies.store().read()
      sharedPeople = nil
      message = nil
      start()
    } catch {
      snapshot = nil
      sharedPeople = nil
      message = "The local calendar cache is unavailable. Clear it to reconnect."
    }
  }

  func refresh() {
    loadWindow(force: true)
  }

  func changeDay(_ date: Date) {
    cancelWindow()
    cancelAction()
    selectedEvent = nil
    selectedDay = CalendarDate.calendar(timeZone).startOfDay(for: date)
    message = nil
    guard !suppressAutomaticRefresh else { return }
    loadWindow(force: false)
  }

  func shiftWeek(_ direction: Int) {
    changeDay(CalendarDate.addingDays(direction * 7, to: selectedDay, zone: timeZone))
  }
  func goToday() { changeDay(dependencies.now()) }

  func tick() {
    let old = CalendarDate.dayID(now, zone: timeZone)
    now = dependencies.now()
    if priorZone != timeZone.identifier {
      priorZone = timeZone.identifier
      changeDay(now)
    } else if old != CalendarDate.dayID(now, zone: timeZone),
      CalendarDate.dayID(selectedDay, zone: timeZone) == old
    {
      changeDay(now)
    }
  }

  func select(_ event: CalendarEvent) {
    guard visibleEvents.contains(event) else { return }
    cancelAction()
    selectedEvent = event
    loadPeople()
  }
  func closeDetails() {
    cancelAction()
    selectedEvent = nil
  }

  private func windowRequest(account: CalendarSnapshot? = nil)
    -> CalendarRequest
  {
    let range = CalendarDate.window(selectedDay, zone: timeZone)
    let owner = account ?? snapshot
    return CalendarRequest(
      start: CalendarDate.utc(range.start), end: CalendarDate.utc(range.end),
      timeZone: timeZone.identifier, tenant: owner?.tenant, owner: owner?.owner)
  }

  private func loadWindow(force: Bool) {
    guard !busy else { return }
    if !force, let snapshot, snapshot.covers(selectedDay, zone: timeZone),
      snapshot.covers(CalendarDate.addingDays(6, to: selectedDay, zone: timeZone), zone: timeZone),
      snapshot.isFresh(now: dependencies.now())
    {
      loadPeople()
      return
    }
    cancelAction()
    do {
      let store = try dependencies.store()
      let owner = try snapshot ?? store.read()
      let request = windowRequest(account: owner)
      let data = try request.encoded()
      let ticket = try store.beginRefresh(account: request.accountKey)
      let worker = WorkerRequest(deadline: 90)
      windowWorker = worker
      windowGeneration = UUID()
      let generation = windowGeneration
      let exchange = dependencies.exchange
      let clock = dependencies.now
      busy = true
      message = nil
      registrationRequired = false
      Task { [self] in
        do {
          let reply = try await Task.detached {
            try CalendarSnapshot.decodeReply(
              exchange(worker, "--calendar-window", data), request: request, now: clock())
          }.value
          guard generation == windowGeneration else { return }
          try store.write(reply, for: ticket)
          _ = try store.detailTicket(account: reply.accountKey) {
            $0.start == reply.start && $0.end == reply.end && $0.timeZone == reply.timeZone
              && $0.refreshed == reply.refreshed && $0.events == reply.events
          }
          snapshot = reply
          suppressAutomaticRefresh = false
          selectedEvent = nil
          busy = false
          windowWorker = nil
          WidgetCenter.shared.reloadTimelines(ofKind: "OpenCompanionCalendar")
          loadPeople()
        } catch {
          guard generation == windowGeneration else { return }
          busy = false
          windowWorker = nil
          handle(error, store: store, ticket: ticket)
        }
      }
    } catch { handle(error) }
  }

  func perform(_ action: CalendarAction, event: CalendarEvent) {
    guard !actionBusy, let snapshot,
      selectedEvent == event || visibleEvents.contains(event)
        || (action == .join && nextJoinableEvent == event)
    else {
      return
    }
    let target: String?
    switch action {
    case .join, .copyLink:
      guard event.canJoin(at: dependencies.now()) else { return }
      target = CalendarLink.url(event.joinURL, kind: .join)?.absoluteString
    case .outlook:
      target = CalendarLink.url(event.webURL, kind: .outlook)?.absoluteString
    case .emailOrganizer:
      let address = event.organizerAddress
      let link = "https://outlook.office.com/mail/deeplink/compose?to=" + address
      target = PeopleSnapshot.isAllowedAction(link) ? link : nil
    }
    guard let target else { return }
    cancelAction()
    do {
      let store = try dependencies.store()
      let ticket = try store.detailTicket(account: snapshot.accountKey) {
        $0.events.contains(event)
      }
      let worker = WorkerRequest(deadline: 40)
      actionWorker = worker
      actionBusy = true
      let generation = actionGeneration
      let exchange = dependencies.exchange
      message = nil
      Task { [self] in
        do {
          let owner = try await Task.detached {
            try PeopleSnapshot.decode(exchange(worker, "--verify-owner", nil))
          }.value
          guard generation == actionGeneration else { return }
          guard owner.accountKey == snapshot.accountKey else { throw SnapshotError.accountChanged }
          guard try store.isCurrent(ticket) else { throw SnapshotError.staleRefresh }
          if action == .join || action == .copyLink {
            guard event.canJoin(at: dependencies.now()) else {
              throw SnapshotError.staleRefresh
            }
          }
          actionBusy = false
          actionWorker = nil
          let accepted =
            action == .copyLink
            ? dependencies.copy(target) : URL(string: target).map(dependencies.open) ?? false
          if !accepted {
            message = "Could not open or copy this meeting link."
          } else if action == .copyLink {
            message = "Meeting link copied."
          }
        } catch {
          guard generation == actionGeneration else { return }
          actionBusy = false
          actionWorker = nil
          handle(error, store: store, ticket: ticket)
        }
      }
    } catch { handle(error) }
  }

  func route(_ url: URL) {
    guard let route = CalendarRoute(url) else { return }
    if route == .home {
      reopen()
      return
    }
    guard case .event(let key) = route else { return }
    cancelWindow()
    cancelAction()
    selectedEvent = nil
    guard !suppressAutomaticRefresh else {
      message = "Refresh Calendar to reconnect before opening this widget item."
      return
    }
    do {
      guard let latest = try dependencies.store().read(),
        let event = latest.events.first(where: { $0.key(account: latest.accountKey) == key })
      else { throw SnapshotError.staleRefresh }
      if snapshot?.accountKey != latest.accountKey {
        sharedPeople = nil
      }
      snapshot = latest
      selectedDay = event.interval(zone: timeZone)?.start ?? event.startDate
      selectedEvent = event
      loadPeople()
    } catch { message = "This widget meeting is no longer available. Refresh Calendar." }
  }

  func photo(address: String) -> Data? {
    guard let snapshot, let sharedPeople, sharedPeople.snapshot.accountKey == snapshot.accountKey,
      dependencies.now().timeIntervalSince(sharedPeople.snapshot.refreshedDate) < 48 * 3600,
      !address.isEmpty
    else { return nil }
    let matching = sharedPeople.snapshot.people.filter {
      $0.email.caseInsensitiveCompare(address) == .orderedSame
    }
    guard matching.count == 1, let person = matching.first else { return nil }
    return sharedPeople.photos?.photo(
      for: person, in: sharedPeople.snapshot, now: dependencies.now())
  }

  private func loadPeople() {
    guard let snapshot else {
      sharedPeople = nil
      return
    }
    let read = dependencies.people
    let refreshPeople = dependencies.refreshPeople
    if peopleWorker != nil, peopleAccount == snapshot.accountKey { return }
    peopleWorker?.cancel()
    let worker = WorkerRequest(deadline: 85)
    peopleWorker = worker
    peopleAccount = snapshot.accountKey
    photosGeneration = UUID()
    let generation = photosGeneration
    Task { [weak self] in
      let resources = await Task.detached { try? read(snapshot.accountKey) }.value
      guard let self, photosGeneration == generation,
        self.snapshot?.accountKey == snapshot.accountKey
      else { return }
      sharedPeople = resources
      defer {
        if photosGeneration == generation { peopleWorker = nil }
      }
      if let resources,
        PeopleCachePolicy.isFresh(resources.snapshot, now: dependencies.now())
      {
        return
      }
      var origin: (store: any CalendarCacheAccess, ticket: RefreshTicket)?
      do {
        let store = try dependencies.store()
        let ticket = try store.detailTicket(account: snapshot.accountKey) { _ in true }
        origin = (store, ticket)
        let updated = try await Task.detached {
          let refreshed = try refreshPeople(snapshot.accountKey, worker)
          return try refreshed ?? read(snapshot.accountKey)
        }.value
        guard photosGeneration == generation, self.snapshot?.accountKey == snapshot.accountKey
        else {
          return
        }
        guard try store.isCurrent(ticket) else { throw SnapshotError.staleRefresh }
        sharedPeople = updated
      } catch {
        guard photosGeneration == generation, self.snapshot?.accountKey == snapshot.accountKey
        else {
          return
        }
        if case SnapshotError.accountChanged = error {
          handle(error, store: origin?.store, ticket: origin?.ticket)
          return
        }
        if case WorkerError.diagnostic(let failure) = error, failure.ownerChanged {
          handle(error, store: origin?.store, ticket: origin?.ticket)
          return
        }
        let latest = await Task.detached { try? read(snapshot.accountKey) }.value
        guard photosGeneration == generation, self.snapshot?.accountKey == snapshot.accountKey
        else {
          return
        }
        sharedPeople = latest
      }
    }
  }

  private func handle(
    _ error: Error, store: (any CalendarCacheAccess)? = nil, ticket: RefreshTicket? = nil
  ) {
    if case WorkerError.diagnostic(let failure) = error {
      registrationRequired = failure.stage == .broker && failure.aadsts == 65002
    } else {
      registrationRequired = false
    }
    let ownerChanged: Bool
    if case SnapshotError.accountChanged = error {
      ownerChanged = true
    } else if case WorkerError.diagnostic(let failure) = error {
      ownerChanged = failure.ownerChanged
    } else {
      ownerChanged = false
    }
    if ownerChanged {
      shutdown()
      if let store, let ticket { try? store.clear(for: ticket) }
      snapshot = nil
      sharedPeople = nil
      selectedEvent = nil
      suppressAutomaticRefresh = true
      message = "The work account changed. Refresh Calendar to reconnect."
      WidgetCenter.shared.reloadTimelines(ofKind: "OpenCompanionCalendar")
    } else if case WorkerError.diagnostic(let failure) = error {
      message = failure.message
    } else if case SnapshotError.staleRefresh = error {
      if suppressAutomaticRefresh {
        snapshot = nil
      } else if let store {
        snapshot = try? store.read()
      } else {
        snapshot = try? dependencies.store().read()
      }
      selectedEvent = nil
      sharedPeople = nil
      message = "The calendar cache changed. Refresh Calendar."
    } else if case WorkerError.timedOut = error {
      message = "Calendar stopped waiting. Your cached events are unchanged."
    } else {
      message =
        "Calendar could not complete the request. Check Company Portal, permissions and the connection."
    }
  }

  func clear() {
    shutdown()
    registrationRequired = false
    snapshot = nil
    selectedEvent = nil
    sharedPeople = nil
    suppressAutomaticRefresh = true
    do {
      try dependencies.store().clear()
      message = "Calendar cache cleared. Refresh to reconnect."
      WidgetCenter.shared.reloadTimelines(ofKind: "OpenCompanionCalendar")
    } catch { message = "Could not clear the calendar cache. Try again." }
  }

  private func cancelWindow() {
    windowGeneration = UUID()
    windowWorker?.cancel()
    windowWorker = nil
    busy = false
  }
  private func cancelAction() {
    actionGeneration = UUID()
    actionWorker?.cancel()
    actionWorker = nil
    actionBusy = false
  }
  func shutdown() {
    cancelWindow()
    cancelAction()
    photosGeneration = UUID()
    peopleWorker?.cancel()
    peopleWorker = nil
    peopleAccount = nil
  }
}
