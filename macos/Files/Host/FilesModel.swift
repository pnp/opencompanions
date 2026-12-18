import Foundation
import SwiftUI
import WidgetKit

@MainActor
final class FilesModel: ObservableObject {
  @Published var query = ""
  @Published var types: [FileKind] = FileKind.documents
  @Published var showAll = false
  @Published var activity: FileActivity = .related
  @Published var people: [String] = []
  @Published var peopleChoices: [FilePerson] = []
  @Published var peopleLoading = false
  @Published var peopleMessage: String?
  @Published var peopleQuery = ""
  @Published private var sharedPeople: FilesPeopleResources?
  @Published var snapshot: FilesSnapshot?
  @Published var selected: String?
  @Published var busy = false
  @Published var message: String?
  @Published var focusRequest = UUID()
  @Published var listReset = UUID()
  @Published var openingFileID: String?
  @Published var paginationFailed = false
  @Published var debouncing = false
  var activeRoute: FilesSearchRoute?
  var loadingPage = false
  @Published var smartSearch: Bool {
    didSet { preferences.set(smartSearch, forKey: "smartSearch") }
  }
  @Published var opening: FileOpenPreference {
    didSet { preferences.set(opening.rawValue, forKey: "opening") }
  }
  private let preferences: UserDefaults
  private let dependencies: FilesSearchDependencies
  private var generation = UUID()
  private var worker: WorkerRequest?
  private var debounce: Task<Void, Never>?
  private var peopleWorker: WorkerRequest?
  private var peopleGeneration = UUID()
  private var peopleAccount: String?
  private var peopleFetched = Date.distantPast
  private var peopleDebounce: Task<Void, Never>?
  private var cachedPeople: [FilePerson] = []
  private var loadedPeopleQuery: String?
  private var lastPageAttempt: Int?
  private var pagingAllowed = false
  private var cacheRejected = false

  init(
    preferences: UserDefaults = .standard, cached: FilesSnapshot? = nil, loadCache: Bool = true,
    dependencies: FilesSearchDependencies = .live
  ) {
    self.preferences = preferences
    self.dependencies = dependencies
    smartSearch = preferences.bool(forKey: "smartSearch")
    opening =
      FileOpenPreference(rawValue: preferences.string(forKey: "opening") ?? "") ?? .automatic
    preferences.removeObject(forKey: "fileTypes")
    preferences.removeObject(forKey: "showAllFileTypes")
    if let cached {
      snapshot = cached
    } else if loadCache {
      do { snapshot = try dependencies.store().readHome(now: dependencies.now()) } catch {
        message = "Cached files are unavailable. Clear the cache to reconnect."
      }
    }
    if snapshot?.isSmart == true { query = snapshot?.query ?? "" }
  }

  var visible: [FileRecord] {
    guard let snapshot else { return [] }
    let anyType = usesWorkIQ || showAll
    let scoped = snapshot.files.filter { anyType || types.contains($0.documentType) }
    if snapshot.query == query { return scoped }
    return scoped.filter { file in
      let matches =
        query.isEmpty || file.name.localizedCaseInsensitiveContains(query)
        || file.location.localizedCaseInsensitiveContains(query)
      return matches
    }
  }

  var isSearching: Bool { debouncing || (busy && openingFileID == nil) }
  var blockingSearch: Bool { isSearching && visible.isEmpty }
  var updatingCachedResults: Bool { isSearching && !visible.isEmpty }
  var searchRoute: FilesSearchRoute {
    guard smartSearch, !query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
      return .files
    }
    return FilesSearchRoute.suggested(for: query, enabled: smartSearch)
  }
  var usesWorkIQ: Bool { searchRoute == .workIQ }
  var hasTypes: Bool { usesWorkIQ || showAll || !types.isEmpty }
  var selectedFile: FileRecord? { visible.first { $0.id == selected } }
  var showingCachedMatches: Bool {
    snapshot != nil
      && (snapshot?.query != query
        || snapshot?.isSmart != usesWorkIQ
        || (!usesWorkIQ
          && (snapshot?.types != types || snapshot?.showAll != showAll
            || snapshot?.activity != activity || snapshot?.people != people)))
  }

  func edited() {
    cancel()
    selected = nil
    lastPageAttempt = nil
    pagingAllowed = false
    listReset = UUID()
    paginationFailed = false
    message = nil
    guard !usesWorkIQ && hasTypes else { return }
    debouncing = true
    debounce = Task { [weak self] in
      do { try await Task.sleep(nanoseconds: 400_000_000) } catch { return }
      guard !Task.isCancelled else { return }
      self?.search(route: .files, trigger: .automatic)
    }
  }

  func changedMode() {
    cancel()
    lastPageAttempt = nil
    paginationFailed = false
    message = nil
    selected = nil
    if !usesWorkIQ && showingCachedMatches { edited() }
  }

  func updateQuery(_ value: String) {
    guard value != query else { return }
    query = value
    if value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
      myFiles()
    } else {
      edited()
    }
  }

  func myFiles() {
    resetToMyFiles()
    search(forceGraph: true)
  }

  func resetToMyFiles() {
    cancel()
    query = ""
    activity = .related
    people = []
    selected = nil
    types = FileKind.documents
    showAll = false
    focusRequest = UUID()
    listReset = UUID()
    pagingAllowed = false
  }

  func prepareForReopen() -> Bool {
    guard !busy && !debouncing else { return false }
    // Keep an answer available when the user returns from a completed background question.
    guard !usesWorkIQ || snapshot?.isSmart != true || snapshot?.query != query else { return false }
    resetToMyFiles()
    return true
  }

  func reopen() {
    if prepareForReopen() { start() }
  }

  var typeLabel: String {
    if showAll { return "All types" }
    if types == FileKind.documents { return "Type" }
    if types.count == 1 { return types[0].title }
    return "Type (\(types.count))"
  }

  func start() {
    // Reopen never submits a paid question. Verify cached account before opening any document.
    guard !usesWorkIQ else { return }
    search(forceGraph: snapshot == nil, route: .files, trigger: .automatic)
  }

  func cancel() {
    generation = UUID()
    debounce?.cancel()
    debounce = nil
    debouncing = false
    worker?.cancel()
    worker = nil
    busy = false
    loadingPage = false
    openingFileID = nil
    activeRoute = nil
  }

  func stopSearch() {
    let remoteMayContinue = busy && activeRoute == .workIQ
    let stoppedPage = loadingPage
    cancel()
    if stoppedPage {
      lastPageAttempt = snapshot.map { $0.offset + 25 }
      paginationFailed = true
      message = "Loading stopped. Your loaded files are unchanged."
    } else if remoteMayContinue {
      message = "Stopped waiting. Work IQ may still finish remotely. No retry was sent."
    }
  }

  func search(
    nextPage: Bool = false, forceGraph: Bool = false, route: FilesSearchRoute? = nil,
    refresh: Bool = false, trigger: FilesSearchTrigger = .user
  ) {
    guard !nextPage || !busy else { return }
    debounce?.cancel()
    debouncing = false
    let smart = !forceGraph && smartSearch && (route ?? searchRoute) == .workIQ
    guard !smart || trigger == .user else { return }
    guard smart || showAll || !types.isEmpty else {
      cancel()
      message = nil
      return
    }
    guard !smart || !busy else { return }
    guard !smart || !query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
      message = "Describe the document you want to find."
      return
    }

    let offset = nextPage ? (snapshot?.offset ?? 0) + 25 : 0
    guard
      !nextPage
        || (snapshot?.more == true && !smart && !showingCachedMatches
          && (snapshot?.files.count ?? 0) < 100)
    else { return }
    let previous = nextPage ? snapshot : nil
    if !nextPage { lastPageAttempt = nil }
    paginationFailed = false
    let lookupRequest = searchRequest(
      offset: offset, forceGraph: forceGraph, route: smart ? .workIQ : .files)
    let request: FilesRequest
    let store: any FilesCacheAccess
    let ticket: RefreshTicket
    let data: Data
    do {
      _ = try lookupRequest.encoded()
      store = try dependencies.store()
      if !nextPage && !refresh && !cacheRejected {
        let now = dependencies.now()
        if let cached = try store.activate(request: lookupRequest, smart: smart, now: now) {
          cancel()
          snapshot = cached
          if forceGraph {
            query = lookupRequest.query
            activity = lookupRequest.activity
            people = lookupRequest.people
          }
          WidgetCenter.shared.reloadTimelines(ofKind: "OpenCompanionFiles")
          let lifetime: TimeInterval = !smart && cached.files.isEmpty ? 60 : 900
          if now.timeIntervalSince(cached.refreshedDate) < lifetime {
            message = nil
            return
          }
        }
      }
      let account =
        try snapshot.map { try FilesAccountBinding(tenant: $0.tenant, owner: $0.owner) }
        ?? (cacheRejected ? nil : store.readAccount())
      request = searchRequest(
        offset: offset, forceGraph: forceGraph, route: smart ? .workIQ : .files, account: account)
      data = try request.encoded()
      ticket = try store.beginRefresh(account: account?.accountKey)
      guard ticket.account == account?.accountKey else { throw SnapshotError.accountChanged }
    } catch {
      paginationFailed = nextPage
      if case SnapshotError.accountChanged = error {
        handle(error)
        return
      }
      if case SnapshotError.staleRefresh = error {
        cancel()
        if !cacheRejected {
          clearPeople()
          snapshot = nil
          selected = nil
        }
        handle(error)
        return
      }
      message = "Cannot start search. Check the query length and local cache access."
      return
    }
    cancel()
    let id = generation
    let worker = WorkerRequest(deadline: smart ? 355 : 85)
    self.worker = worker
    loadingPage = nextPage
    activeRoute = smart ? .workIQ : .files
    busy = true
    message = nil
    let exchange = dependencies.exchange
    Task { [self] in
      do {
        let reply = try await Task.detached(priority: .userInitiated) {
          let bytes = try exchange(worker, smart ? "--files-smart" : "--files-search", data)
          return try FilesSnapshot.decodePage(bytes, request: request, smart: smart)
        }.value
        guard generation == id else { return }
        let value = try previous.map { try $0.appending(reply) } ?? reply
        try store.write(value, for: ticket)
        snapshot = value
        cacheRejected = false
        if forceGraph {
          query = reply.query
          activity = reply.activity
          people = reply.people
        }
        busy = false
        loadingPage = false
        self.worker = nil
        activeRoute = nil
        WidgetCenter.shared.reloadTimelines(ofKind: "OpenCompanionFiles")
      } catch {
        guard generation == id else { return }
        busy = false
        loadingPage = false
        self.worker = nil
        activeRoute = nil
        paginationFailed = nextPage
        handle(error, smart: smart, origin: FilesCacheOrigin(store: store, ticket: ticket))
      }
    }
  }

  func searchRequest(
    offset: Int = 0, forceGraph: Bool = false,
    route: FilesSearchRoute? = nil, account: FilesAccountBinding? = nil
  ) -> FilesRequest {
    let smart = !forceGraph && smartSearch && (route ?? searchRoute) == .workIQ
    var request = FilesRequest(
      query: forceGraph ? "" : query, kind: .all,
      offset: offset, tenant: account?.tenant ?? snapshot?.tenant,
      owner: account?.owner ?? snapshot?.owner)
    request.activity = smart || forceGraph ? .related : activity
    request.people = smart || forceGraph ? [] : people
    request.types = smart ? [] : types
    request.showAll = smart || showAll
    return request
  }

  func setType(_ value: FileKind, enabled: Bool) {
    guard value != .all else { return }
    guard types.contains(value) != enabled else { return }
    var selected = Set(types)
    if enabled { selected.insert(value) } else { selected.remove(value) }
    types = FileKind.documents.filter(selected.contains)
    edited()
  }

  func setShowAll(_ enabled: Bool) {
    guard showAll != enabled else { return }
    showAll = enabled
    edited()
  }

  var nextPageOffset: Int? {
    guard pagingAllowed, !busy, !usesWorkIQ, !showingCachedMatches,
      let snapshot, snapshot.more, snapshot.files.count < 100,
      lastPageAttempt != snapshot.offset + 25
    else { return nil }
    return snapshot.offset + 25
  }

  func reachedEnd() {
    guard let offset = nextPageOffset else { return }
    lastPageAttempt = offset
    search(nextPage: true)
  }

  func allowPaging() { pagingAllowed = true }

  func retryMore() {
    guard paginationFailed else { return }
    pagingAllowed = true
    lastPageAttempt = nil
    reachedEnd()
  }

  func selectActivity(_ value: FileActivity) {
    guard activity != value || (value == .all && !people.isEmpty) else { return }
    activity = value
    if value == .all { people = [] }
    edited()
  }

  func togglePerson(_ person: FilePerson) {
    if !cachedPeople.contains(where: { $0.email == person.email }) && cachedPeople.count < 100 {
      cachedPeople.append(person)
    }
    if people.contains(person.email) {
      people.removeAll { $0 == person.email }
    } else if people.count < 5 {
      people.append(person.email)
      people.sort()
    } else {
      return
    }
    if activity == .all { activity = .related }
    edited()
  }

  func removePerson(_ address: String) {
    people.removeAll { $0 == address }
    edited()
  }

  func personName(_ address: String) -> String {
    (peopleChoices + cachedPeople).first { $0.email == address }?.name ?? address
  }

  func personPhoto(_ person: FilePerson) -> Data? {
    guard let snapshot else { return nil }
    return sharedPeople?.photo(for: person, account: snapshot.accountKey, now: dependencies.now())
  }

  func peopleQueryEdited(_ value: String) {
    guard peopleQuery != value else { return }
    peopleQuery = value
    loadedPeopleQuery = nil
    peopleDebounce?.cancel()
    peopleWorker?.cancel()
    peopleGeneration = UUID()
    peopleLoading = false
    peopleMessage = nil
    let query = value.trimmingCharacters(in: .whitespacesAndNewlines)
    peopleChoices = cachedPeople.filter {
      query.isEmpty || $0.name.localizedCaseInsensitiveContains(query)
        || $0.email.localizedCaseInsensitiveContains(query)
    }
    guard query.isEmpty || query.count >= 2 else { return }
    peopleLoading = true
    peopleDebounce = Task { [weak self] in
      do { try await Task.sleep(nanoseconds: 300_000_000) } catch { return }
      guard !Task.isCancelled else { return }
      self?.loadPeople()
    }
  }

  func loadPeople() {
    guard let snapshot else { return }
    let query = peopleQuery.trimmingCharacters(in: .whitespacesAndNewlines)
    guard query.isEmpty || (query.count >= 2 && query.utf8.count <= 256) else {
      peopleLoading = false
      peopleMessage = "Use between 2 and 256 characters for people search."
      return
    }
    if peopleAccount != snapshot.accountKey {
      cachedPeople = []
      peopleChoices = []
      sharedPeople = nil
    }
    peopleDebounce?.cancel()
    peopleWorker?.cancel()
    let id = UUID()
    peopleGeneration = id
    peopleLoading = true
    peopleMessage = nil
    let worker = WorkerRequest(deadline: 85)
    peopleWorker = worker
    let readPeople = dependencies.peopleResources
    let exchange = dependencies.peopleExchange
    let refreshPeople = dependencies.refreshPeople
    Task {
      var origin: FilesCacheOrigin?
      do {
        let cached = await Task.detached {
          try? readPeople(snapshot.accountKey)
        }.value
        guard peopleGeneration == id, self.snapshot?.accountKey == snapshot.accountKey else {
          return
        }
        let changed =
          sharedPeople?.shared.ticket.revision != cached?.shared.ticket.revision
          || sharedPeople?.shared.ticket.store != cached?.shared.ticket.store
        sharedPeople = cached
        if changed {
          cachedPeople = cached?.people ?? []
          loadedPeopleQuery = nil
          peopleChoices = cachedPeople.filter {
            query.isEmpty || $0.name.localizedCaseInsensitiveContains(query)
              || $0.email.localizedCaseInsensitiveContains(query)
          }
        }
        if !query.isEmpty,
          peopleAccount == snapshot.accountKey && loadedPeopleQuery == query
            && dependencies.now().timeIntervalSince(peopleFetched) < 900
        {
          peopleLoading = false
          peopleWorker = nil
          return
        }
        peopleAccount = snapshot.accountKey
        if let cached { cachedPeople = cached.people }
        if query.isEmpty, let cached,
          PeopleCachePolicy.isFresh(cached.shared.snapshot, now: dependencies.now())
        {
          peopleChoices = cached.people
          loadedPeopleQuery = ""
          peopleFetched = dependencies.now()
          peopleLoading = false
          peopleWorker = nil
          return
        }
        let store = try dependencies.store()
        let ticket = try store.detailTicket(account: snapshot.accountKey) { _ in true }
        origin = FilesCacheOrigin(store: store, ticket: ticket)
        if query.isEmpty {
          let refreshed = try await Task.detached { () throws -> FilesPeopleResources? in
            if let shared = try refreshPeople(snapshot.accountKey, worker) {
              return try FilesPeopleResources(shared, account: snapshot.accountKey)
            }
            return try readPeople(snapshot.accountKey)
          }.value
          guard peopleGeneration == id, self.snapshot?.accountKey == snapshot.accountKey else {
            return
          }
          guard try store.isCurrent(ticket) else { throw SnapshotError.staleRefresh }
          // A peer may still hold the lease. Keep stale data without dispatching a second fetch.
          sharedPeople = refreshed
          cachedPeople = sharedPeople?.people ?? []
          peopleChoices = cachedPeople
          loadedPeopleQuery = ""
          peopleLoading = false
          peopleWorker = nil
          return
        }
        let choices = try await Task.detached {
          let request = try JSONEncoder().encode(
            FilesPeopleRequest(query: query, tenant: snapshot.tenant, owner: snapshot.owner))
          let bytes = try exchange(worker, "--files-people", request)
          return try FilesPeopleReply.decode(
            bytes, account: snapshot.accountKey, query: query)
        }.value
        guard peopleGeneration == id, self.snapshot?.accountKey == snapshot.accountKey else {
          return
        }
        guard try store.isCurrent(ticket) else { throw SnapshotError.staleRefresh }
        peopleChoices = choices
        loadedPeopleQuery = query
        peopleAccount = snapshot.accountKey
        peopleFetched = dependencies.now()
        peopleLoading = false
        peopleWorker = nil
      } catch {
        guard peopleGeneration == id else { return }
        peopleLoading = false
        peopleWorker = nil
        if case SnapshotError.accountChanged = error {
          handle(error, origin: origin)
          return
        }
        if case WorkerError.diagnostic(let failure) = error, failure.ownerChanged {
          handle(error, origin: origin)
          return
        }
        let latest = await Task.detached { try? readPeople(snapshot.accountKey) }.value
        guard peopleGeneration == id else { return }
        sharedPeople = latest
        if query.isEmpty {
          cachedPeople = sharedPeople?.people ?? []
          peopleChoices = cachedPeople
        }
        if case PeopleRefreshError.inFlight = error {
          peopleMessage = "People is updating in another companion."
        } else if case PeopleRefreshError.foreignCache = error {
          peopleMessage = "Shared contacts belong to another account. Search by name."
        } else {
          peopleMessage = "Could not search people. Check People read access."
        }
      }
    }
  }

  private func clearPeople() {
    peopleGeneration = UUID()
    peopleDebounce?.cancel()
    peopleDebounce = nil
    peopleWorker?.cancel()
    peopleWorker = nil
    peopleLoading = false
    peopleAccount = nil
    peopleChoices = []
    cachedPeople = []
    sharedPeople = nil
    peopleQuery = ""
    loadedPeopleQuery = nil
    people = []
  }

  static func diagnosticMessage(_ failure: WorkerFailure, smart: Bool) -> String {
    if smart && !failure.ownerChanged
      && ![WorkerFailure.Stage.broker, .brokerDeadline].contains(failure.stage)
    {
      return
        "Work IQ Ask did not complete (\(failure.stage.rawValue), \(failure.code)). Work IQ may still finish remotely. Another submission may incur charges using Copilot Credits; no retry was sent."
    }
    return failure.message
  }

  private func rejectAccount(_ origin: FilesCacheOrigin?) {
    cacheRejected = true
    cancel()
    clearPeople()
    query = ""
    snapshot = nil
    selected = nil
    try? origin?.clear()
    WidgetCenter.shared.reloadTimelines(ofKind: "OpenCompanionFiles")
  }

  private func handle(
    _ error: Error, smart: Bool = false, origin: FilesCacheOrigin? = nil
  ) {
    if case WorkerError.diagnostic(let failure) = error {
      if failure.ownerChanged {
        rejectAccount(origin)
      }
      message = Self.diagnosticMessage(failure, smart: smart)
    } else if case SnapshotError.accountChanged = error {
      rejectAccount(origin)
      message = "The account changed. Search again to reconnect."
    } else if case SnapshotError.staleRefresh = error {
      message = "Another window updated or cleared the cache. Search again."
    } else if case WorkerError.timedOut = error {
      message =
        "Search stopped waiting. Work IQ Ask may still be running remotely. No retry was sent."
    } else {
      message = "Search could not complete. Check Company Portal, permissions and your connection."
    }
  }

  func clear() {
    cacheRejected = true
    cancel()
    clearPeople()
    paginationFailed = false
    snapshot = nil
    selected = nil
    do {
      try dependencies.store().clear()
      message = "Cached files cleared."
      WidgetCenter.shared.reloadTimelines(ofKind: "OpenCompanionFiles")
    } catch {
      message = "Could not clear the shared cache. Try again."
    }
  }

  func shutdown() {
    cancel()
    clearPeople()
  }

  func copyLink(_ file: FileRecord) {
    guard let snapshot, snapshot.files.contains(file), openingFileID != file.id else { return }
    verifyAndOpen(file, snapshot: snapshot, browser: false, copy: true)
  }

  func route(_ url: URL) {
    guard let route = FilesRoute(url) else {
      message = "This Files link is not supported."
      return
    }
    switch route {
    case .search:
      reopen()
      focusRequest = UUID()
    case .file(let key):
      resolveFileRoute(key)
    }
  }

  private func resolveFileRoute(_ key: String) {
    cancel()
    guard !cacheRejected else {
      message = "This cached document is no longer available. Search again."
      return
    }
    do {
      guard let latest = try dependencies.store().activateHome(now: dependencies.now()),
        let file = latest.files.first(where: { $0.key(account: latest.accountKey) == key })
      else {
        message = "This widget item is no longer available. Search for the file again."
        return
      }
      if snapshot?.accountKey != latest.accountKey { clearPeople() }
      snapshot = latest
      query = latest.query
      types = latest.types.isEmpty && latest.showAll ? FileKind.documents : latest.types
      showAll = latest.showAll
      activity = latest.activity
      people = latest.people
      selected = file.id
      open(file)
    } catch {
      message = "This widget item cannot be read. Search for the file again."
    }
  }

  func open(_ file: FileRecord, browser: Bool = false) {
    guard openingFileID != file.id else { return }
    guard let snapshot, snapshot.files.contains(file) else { return }
    guard let current = try? dependencies.store().read(),
      current.accountKey == snapshot.accountKey,
      current.files.contains(where: {
        $0.key(account: current.accountKey) == file.key(account: snapshot.accountKey)
      })
    else {
      message = "This cached document is no longer available. Search again."
      return
    }
    verifyAndOpen(file, snapshot: snapshot, browser: browser)
  }

  private func verifyAndOpen(
    _ file: FileRecord, snapshot: FilesSnapshot, browser: Bool,
    copy: Bool = false
  ) {
    lastPageAttempt = nil
    cancel()
    let id = generation
    do {
      let store = try dependencies.store()
      let ticket = try store.detailTicket(account: snapshot.accountKey) {
        $0.files.contains(file)
      }
      let request = FilesRequest(
        query: "", kind: .all, offset: 0,
        tenant: snapshot.tenant, owner: snapshot.owner)
      let body = try request.encoded()
      let worker = WorkerRequest(deadline: 85)
      self.worker = worker
      busy = true
      openingFileID = file.id
      message = nil
      let exchange = dependencies.exchange
      Task { [self] in
        do {
          let reply = try await Task.detached {
            try FilesSnapshot.decode(exchange(worker, "--files-verify", body))
          }.value
          guard generation == id else { return }
          guard reply.matches(request, smart: false), try store.isCurrent(ticket) else {
            throw SnapshotError.staleRefresh
          }
          busy = false
          self.worker = nil
          message = nil
          if copy {
            openingFileID = nil
            NSPasteboard.general.clearContents()
            message =
              NSPasteboard.general.setString(file.webURL, forType: .string)
              ? "Link copied." : "Could not copy the document link."
            return
          }
          FileOpening().open(file, preference: browser ? .browser : opening) { [weak self] error in
            guard self?.generation == id else { return }
            self?.openingFileID = nil
            self?.message = error
          }
        } catch {
          guard generation == id else { return }
          busy = false
          self.worker = nil
          openingFileID = nil
          handle(error, origin: FilesCacheOrigin(store: store, ticket: ticket))
        }
      }
    } catch { handle(error) }
  }
}
