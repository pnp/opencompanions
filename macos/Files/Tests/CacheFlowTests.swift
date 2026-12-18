import Foundation

final class FixtureSearchCache: FilesCacheAccess, @unchecked Sendable {
  private let lock = NSLock()
  private var entries: [FilesSnapshot]
  private var current: FilesSnapshot?
  private var revision = UUID()
  private var graphRequests = 0
  private var smartRequests = 0
  private let failExchange: Bool
  private let detailError: Error?
  private let clearError: Error?
  let now: Date

  init(
    _ entries: [FilesSnapshot], current: FilesSnapshot?, now: Date,
    failExchange: Bool = false, detailError: Error? = nil, clearError: Error? = nil
  ) {
    self.entries = entries
    self.current = current
    self.now = now
    self.failExchange = failExchange
    self.detailError = detailError
    self.clearError = clearError
  }

  func counts() -> (Int, Int) {
    lock.lock()
    defer { lock.unlock() }
    return (graphRequests, smartRequests)
  }

  func read() throws -> FilesSnapshot? {
    lock.lock()
    defer { lock.unlock() }
    guard let current, FilesCacheEntry(current).usable(now: now) else { return nil }
    return current
  }

  func readAccount() throws -> FilesAccountBinding? {
    lock.lock()
    defer { lock.unlock() }
    return try current.map { try FilesAccountBinding(tenant: $0.tenant, owner: $0.owner) }
  }

  func readHome(now: Date) throws -> FilesSnapshot? {
    lock.lock()
    defer { lock.unlock() }
    return entries.first {
      $0.query.isEmpty && !$0.isSmart && $0.types == FileKind.documents
        && !$0.showAll && $0.activity == .related && $0.people.isEmpty
        && FilesCacheEntry($0).usable(now: now)
    }
  }

  func activateHome(now: Date) throws -> FilesSnapshot? {
    guard let home = try readHome(now: now) else { return nil }
    lock.lock()
    defer { lock.unlock() }
    current = home
    revision = UUID()
    return home
  }

  private func match(_ request: FilesRequest, smart: Bool, now: Date) -> FilesSnapshot? {
    entries.first { candidate in
      var adjusted = FilesRequest(
        query: request.query, kind: request.kind, offset: candidate.offset,
        tenant: request.tenant, owner: request.owner)
      adjusted.activity = request.activity
      adjusted.people = request.people
      adjusted.types = request.types
      adjusted.showAll = request.showAll
      return candidate.matches(adjusted, smart: smart)
        && FilesCacheEntry(candidate).usable(now: now)
    }
  }

  func lookup(request: FilesRequest, smart: Bool, now: Date) throws -> FilesSnapshot? {
    lock.lock()
    defer { lock.unlock() }
    return match(request, smart: smart, now: now)
  }

  func activate(request: FilesRequest, smart: Bool, now: Date) throws -> FilesSnapshot? {
    lock.lock()
    defer { lock.unlock() }
    guard let hit = match(request, smart: smart, now: now) else { return nil }
    current = hit
    revision = UUID()
    return hit
  }

  func beginRefresh(account: String?) throws -> RefreshTicket {
    lock.lock()
    defer { lock.unlock() }
    guard account == current?.accountKey else { throw SnapshotError.staleRefresh }
    revision = UUID()
    return RefreshTicket(store: "fixture", revision: revision, account: current?.accountKey)
  }

  func write(_ value: FilesSnapshot, for ticket: RefreshTicket) throws {
    lock.lock()
    defer { lock.unlock() }
    guard ticket.store == "fixture", ticket.revision == revision else {
      throw SnapshotError.staleRefresh
    }
    guard ticket.account == current?.accountKey,
      current == nil || current?.accountKey == value.accountKey
    else {
      throw SnapshotError.accountChanged
    }
    entries.removeAll {
      $0.query == value.query && $0.source == value.source && $0.types == value.types
        && $0.showAll == value.showAll && $0.people == value.people && $0.activity == value.activity
    }
    entries.append(value)
    current = value
    revision = UUID()
  }

  func detailTicket(account: String, matching predicate: (FilesSnapshot) -> Bool) throws
    -> RefreshTicket
  {
    lock.lock()
    defer { lock.unlock() }
    if let detailError { throw detailError }
    guard let current, FilesCacheEntry(current).usable(now: now),
      current.accountKey == account, predicate(current)
    else {
      throw SnapshotError.staleRefresh
    }
    return RefreshTicket(store: "fixture", revision: revision, account: account)
  }

  func isCurrent(_ ticket: RefreshTicket) throws -> Bool {
    lock.lock()
    defer { lock.unlock() }
    return ticket.store == "fixture" && ticket.revision == revision
      && ticket.account == current?.accountKey
  }

  func clear() throws {
    lock.lock()
    defer { lock.unlock() }
    if let clearError { throw clearError }
    entries = []
    current = nil
    revision = UUID()
  }

  func clear(for ticket: RefreshTicket) throws {
    lock.lock()
    defer { lock.unlock() }
    guard ticket.store == "fixture", ticket.revision == revision,
      ticket.account == current?.accountKey
    else { throw SnapshotError.staleRefresh }
    entries = []
    current = nil
    revision = UUID()
  }

  func publish(_ value: FilesSnapshot) {
    lock.lock()
    defer { lock.unlock() }
    entries = [value]
    current = value
    revision = UUID()
  }

  func exchange(mode: String, body: Data) throws -> Data {
    let request = try JSONDecoder().decode(FilesRequest.self, from: body)
    let smart = mode == "--files-smart"
    lock.lock()
    if smart { smartRequests += 1 } else { graphRequests += 1 }
    lock.unlock()
    if failExchange { throw SnapshotError.invalidData }
    let fixture = FilesSnapshot.preview
    let files = fixture.files.filter {
      request.effectiveShowAll || request.effectiveTypes.contains($0.documentType)
    }
    let result = FilesSnapshot(
      version: 1, tenant: request.tenant ?? fixture.tenant,
      owner: request.owner ?? fixture.owner, refreshed: UInt64(now.timeIntervalSince1970),
      query: request.query, kind: request.kind, offset: request.offset,
      source: smart ? "workiq" : "graph", more: false, files: files,
      activity: request.activity, people: request.people,
      types: request.effectiveTypes, showAll: request.effectiveShowAll)
    return try JSONEncoder().encode(result)
  }

  var dependencies: FilesSearchDependencies {
    FilesSearchDependencies(
      store: { self },
      exchange: { _, mode, body in try self.exchange(mode: mode, body: body) },
      now: { self.now })
  }
}

private final class FixtureWorkerGate: @unchecked Sendable {
  private let lock = NSLock()
  private let release = DispatchSemaphore(value: 0)
  private var running = false
  private var completed = false

  func status() -> (running: Bool, completed: Bool) {
    lock.lock()
    defer { lock.unlock() }
    return (running, completed)
  }

  func resume() { release.signal() }

  func run(_ result: () throws -> Data) throws -> Data {
    lock.lock()
    running = true
    lock.unlock()
    defer {
      lock.lock()
      completed = true
      lock.unlock()
    }
    guard release.wait(timeout: .now() + 3) == .success else {
      throw SnapshotError.invalidData
    }
    return try result()
  }
}

@MainActor
enum FilesCacheFlowTests {
  static func run() throws -> Int {
    var checks = 0
    func check(_ condition: Bool, line: Int = #line) throws {
      guard condition else { throw NSError(domain: "FilesCacheFlowCheck", code: line) }
      checks += 1
    }
    func wait(_ model: FilesModel) throws {
      let end = Date().addingTimeInterval(3)
      while model.busy && Date() < end {
        RunLoop.main.run(until: Date().addingTimeInterval(0.01))
      }
      try check(!model.busy)
    }
    func waitUntil(_ condition: () -> Bool) throws {
      let end = Date().addingTimeInterval(3)
      while !condition() && Date() < end {
        RunLoop.main.run(until: Date().addingTimeInterval(0.01))
      }
      try check(condition())
    }
    let now = Date()
    func snapshot(
      _ query: String, age: TimeInterval = 30, smart: Bool = false, owner: String? = nil
    ) -> FilesSnapshot {
      let value = FilesSnapshot.preview
      return FilesSnapshot(
        version: 1, tenant: value.tenant, owner: owner ?? value.owner,
        refreshed: UInt64(now.addingTimeInterval(-age).timeIntervalSince1970),
        query: query, kind: .all, offset: 0, source: smart ? "workiq" : "graph",
        more: false, files: value.files,
        types: smart ? [] : FileKind.documents, showAll: smart)
    }
    let suite = "org.pnp.companions.files.cache-flow." + UUID().uuidString
    let preferences = UserDefaults(suiteName: suite)!
    defer { preferences.removePersistentDomain(forName: suite) }
    let home = snapshot("")
    let budget = snapshot("budget")
    let cache = FixtureSearchCache([home, budget], current: budget, now: now)
    let model = FilesModel(preferences: preferences, dependencies: cache.dependencies)
    model.start()
    try check(model.snapshot?.query == "" && cache.counts().0 == 0 && !model.isSearching)
    model.query = "budget"
    model.search()
    try check(model.snapshot?.query == "budget" && cache.counts().0 == 0)
    model.myFiles()
    try check(model.snapshot?.query == "" && cache.counts().0 == 0)
    let restarted = FilesModel(preferences: preferences, dependencies: cache.dependencies)
    restarted.start()
    try check(restarted.snapshot?.query == "" && cache.counts().0 == 0)
    model.query = "garden"
    model.edited()
    try check(!model.visible.isEmpty && model.updatingCachedResults && !model.blockingSearch)
    model.cancel()
    model.query = "no local match"
    model.edited()
    try check(model.blockingSearch)
    model.cancel()
    model.query = "budget"
    model.types = [.excel]
    model.search()
    try wait(model)
    try check(cache.counts().0 == 1 && model.snapshot?.types == [.excel])
    model.shutdown()
    restarted.shutdown()

    let stale = snapshot("", age: 1000)
    let staleCache = FixtureSearchCache([stale], current: stale, now: now)
    let staleModel = FilesModel(preferences: preferences, dependencies: staleCache.dependencies)
    staleModel.start()
    try check(staleModel.busy && staleModel.updatingCachedResults && !staleModel.blockingSearch)
    try wait(staleModel)
    try check(staleCache.counts().0 == 1)
    staleModel.reopen()
    try check(staleCache.counts().0 == 1 && !staleModel.busy)
    staleModel.search(refresh: true)
    try wait(staleModel)
    try check(staleCache.counts().0 == 2)
    staleModel.shutdown()

    let offlineCache = FixtureSearchCache([stale], current: stale, now: now, failExchange: true)
    let offlineModel = FilesModel(preferences: preferences, dependencies: offlineCache.dependencies)
    offlineModel.start()
    try wait(offlineModel)
    try check(offlineCache.counts().0 == 1 && offlineModel.message != nil)
    try check(offlineModel.visible == stale.files && !offlineModel.isSearching)
    offlineModel.shutdown()

    for (age, expectedRequests) in [(30.0, 0), (65.0, 1)] {
      let empty = FilesSnapshot(
        version: 1, tenant: home.tenant, owner: home.owner,
        refreshed: UInt64(now.addingTimeInterval(-age).timeIntervalSince1970),
        query: "", kind: .all, offset: 0, source: "graph", more: false, files: [],
        types: FileKind.documents, showAll: false)
      let emptyCache = FixtureSearchCache([empty], current: empty, now: now)
      let emptyModel = FilesModel(preferences: preferences, dependencies: emptyCache.dependencies)
      emptyModel.start()
      try wait(emptyModel)
      try check(emptyCache.counts().0 == expectedRequests)
      emptyModel.shutdown()
    }

    preferences.set(true, forKey: "smartSearch")
    let question = "Which document did someone share last week?"
    let answer = snapshot(question, smart: true)
    let smartCache = FixtureSearchCache([answer], current: answer, now: now)
    let smartModel = FilesModel(preferences: preferences, dependencies: smartCache.dependencies)
    smartModel.query = question
    smartModel.start()
    smartModel.search(trigger: .automatic)
    try check(smartCache.counts().1 == 0 && !smartModel.busy)
    smartModel.search()
    try check(smartCache.counts().1 == 0 && !smartModel.busy)
    smartModel.shutdown()

    let oldAnswer = snapshot(question, age: 1000, smart: true)
    let oldCache = FixtureSearchCache([oldAnswer], current: oldAnswer, now: now)
    let oldModel = FilesModel(preferences: preferences, dependencies: oldCache.dependencies)
    oldModel.query = question
    oldModel.start()
    oldModel.search(trigger: .automatic)
    try check(oldCache.counts().1 == 0)
    oldModel.search()
    try wait(oldModel)
    try check(oldCache.counts().1 == 1)
    oldModel.shutdown()

    let homeAndAnswer = FixtureSearchCache([home, answer], current: answer, now: now)
    let coldModel = FilesModel(preferences: preferences, dependencies: homeAndAnswer.dependencies)
    try check(coldModel.snapshot?.query == "" && coldModel.query.isEmpty)
    coldModel.start()
    try check(homeAndAnswer.counts() == (0, 0) && !coldModel.busy)
    coldModel.shutdown()

    // Missing home data can borrow the stored account pin, but not the query's visible results.
    for existing in [budget, answer, snapshot("", age: 49 * 3600), snapshot("old", age: 49 * 3600)]
    {
      let queryOnlyCache = FixtureSearchCache([existing], current: existing, now: now)
      var dependencies = queryOnlyCache.dependencies
      dependencies.exchange = { _, mode, body in
        let request = try JSONDecoder().decode(FilesRequest.self, from: body)
        guard request.query.isEmpty, request.tenant == existing.tenant,
          request.owner == existing.owner
        else { throw SnapshotError.invalidData }
        return try queryOnlyCache.exchange(mode: mode, body: body)
      }
      let queryOnlyModel = FilesModel(preferences: preferences, dependencies: dependencies)
      try check(queryOnlyModel.snapshot == nil && queryOnlyModel.query.isEmpty)
      queryOnlyModel.start()
      try check(queryOnlyModel.snapshot == nil && queryOnlyModel.busy)
      try wait(queryOnlyModel)
      try check(queryOnlyModel.snapshot?.query == "" && queryOnlyCache.counts() == (1, 0))
      queryOnlyModel.shutdown()
    }

    // A worker failure cannot remove a newer account or a newer answer for the same account.
    let foreign = snapshot(
      question, smart: true, owner: "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee")
    let replacements: [FilesSnapshot?] = [nil, answer, foreign]
    let failures: [Error] = [
      WorkerError.diagnostic(WorkerFailure(stage: .filesOwnerMismatch, code: 0)),
      SnapshotError.accountChanged,
    ]
    for replacement in replacements {
      for failure in failures {
        for operation in ["search", "smart", "open", "copy", "people"] {
          let changedCache = FixtureSearchCache([home], current: home, now: now)
          var dependencies = changedCache.dependencies
          dependencies.peopleResources = { _ in nil }
          dependencies.exchange = { _, mode, _ in
            let expected =
              operation == "search"
              ? "--files-search"
              : operation == "smart" ? "--files-smart" : "--files-verify"
            guard mode == expected else { throw SnapshotError.invalidData }
            if let replacement { changedCache.publish(replacement) }
            throw failure
          }
          dependencies.refreshPeople = { _, _ in
            if let replacement { changedCache.publish(replacement) }
            throw failure
          }
          let changedModel = FilesModel(
            preferences: preferences, cached: home, loadCache: false, dependencies: dependencies)
          switch operation {
          case "open": changedModel.open(home.files[0])
          case "copy": changedModel.copyLink(home.files[0])
          case "people": changedModel.loadPeople()
          case "smart":
            changedModel.query = question
            changedModel.search(refresh: true)
          default: changedModel.search(refresh: true)
          }
          try waitUntil { !changedModel.busy && !changedModel.peopleLoading }
          try check(changedModel.snapshot == nil && changedModel.peopleChoices.isEmpty)
          try check(
            try changedCache.read().map(FilesCacheKey.init) == replacement.map(FilesCacheKey.init))
          changedModel.shutdown()
        }
      }
    }

    // A snapshot from account A must not dispatch with account B's ticket or advance it.
    for operation in ["search", "copy", "people"] {
      let changedCache = FixtureSearchCache([foreign], current: foreign, now: now)
      let current = try changedCache.detailTicket(account: foreign.accountKey) { _ in true }
      var dependencies = changedCache.dependencies
      dependencies.peopleResources = { _ in nil }
      dependencies.refreshPeople = { _, _ in
        _ = try changedCache.exchange(
          mode: "--files-search",
          body: FilesRequest(
            query: "", kind: .all, offset: 0, tenant: home.tenant, owner: home.owner
          )
          .encoded())
        return nil
      }
      let changedModel = FilesModel(
        preferences: preferences, cached: home, loadCache: false, dependencies: dependencies)
      switch operation {
      case "copy": changedModel.copyLink(home.files[0])
      case "people": changedModel.loadPeople()
      default: changedModel.search(refresh: true)
      }
      try waitUntil { !changedModel.busy && !changedModel.peopleLoading }
      try check(
        changedCache.counts() == (0, 0)
          && (changedModel.message != nil || changedModel.peopleMessage != nil))
      try check(try changedCache.isCurrent(current))
      try check(try changedCache.read()?.accountKey == foreign.accountKey)
      changedModel.shutdown()
    }

    // A stale local owner can reconnect to the stored owner without deleting that owner's cache.
    for (stored, reopen) in [
      (snapshot("", owner: foreign.owner), true),
      (foreign, true),
      (snapshot("", owner: foreign.owner), false),
    ] {
      let recoveryCache = FixtureSearchCache([stored], current: stored, now: now)
      let current = try recoveryCache.detailTicket(account: stored.accountKey) { _ in true }
      let recoveryModel = FilesModel(
        preferences: preferences, cached: home, loadCache: false,
        dependencies: recoveryCache.dependencies)
      recoveryModel.start()
      try check(recoveryModel.snapshot == nil && !recoveryModel.busy)
      try check(recoveryCache.counts() == (0, 0) && recoveryModel.message != nil)
      try check(try recoveryCache.isCurrent(current))
      if reopen {
        recoveryModel.reopen()
      } else {
        recoveryModel.search(refresh: true)
      }
      if !stored.query.isEmpty || !reopen {
        try check(recoveryModel.snapshot == nil && recoveryModel.busy)
      }
      try wait(recoveryModel)
      try check(recoveryModel.snapshot?.accountKey == stored.accountKey)
      try check(recoveryModel.snapshot?.query == "")
      try check(recoveryCache.counts() == (stored.query.isEmpty && reopen ? 0 : 1, 0))
      try check(try recoveryCache.read()?.accountKey == stored.accountKey)
      recoveryModel.shutdown()
    }

    // Store setup errors have no authorized origin, even if a later store lookup would succeed.
    let unavailableCache = FixtureSearchCache(
      [home], current: home, now: now, detailError: SnapshotError.accountChanged)
    let unavailableModel = FilesModel(
      preferences: preferences, cached: home, loadCache: false,
      dependencies: unavailableCache.dependencies)
    unavailableModel.copyLink(home.files[0])
    try check(unavailableModel.snapshot == nil && !unavailableModel.busy)
    try check(try unavailableCache.read()?.accountKey == home.accountKey)
    unavailableModel.shutdown()

    // A failed conditional clear must not turn a rejected account back into a bootstrap cache.
    for clearFailed in [false, true] {
      let rejectedCache = FixtureSearchCache(
        [home], current: home, now: now,
        clearError: clearFailed ? SnapshotError.invalidData : nil)
      var dependencies = rejectedCache.dependencies
      dependencies.exchange = { _, _, _ in
        rejectedCache.publish(home)
        throw SnapshotError.accountChanged
      }
      let rejectedModel = FilesModel(
        preferences: preferences, cached: home, loadCache: false, dependencies: dependencies)
      if clearFailed {
        rejectedModel.clear()
      } else {
        rejectedModel.search(refresh: true)
        try wait(rejectedModel)
      }
      let current = try rejectedCache.detailTicket(account: home.accountKey) { _ in true }
      rejectedModel.start()
      try check(rejectedModel.snapshot == nil && !rejectedModel.busy)
      rejectedModel.search(refresh: true)
      try check(rejectedModel.snapshot == nil && !rejectedModel.busy)
      rejectedModel.route(
        URL(string: "opencompanion-files://file/" + home.files[0].key(account: home.accountKey))!)
      try check(rejectedModel.snapshot == nil && !rejectedModel.busy)
      try check(try rejectedCache.isCurrent(current))
      rejectedModel.shutdown()
    }

    let reconnectCache = FixtureSearchCache([home], current: home, now: now)
    let reconnectModel = FilesModel(
      preferences: preferences, cached: home, loadCache: false,
      dependencies: reconnectCache.dependencies)
    reconnectModel.clear()
    reconnectModel.start()
    try wait(reconnectModel)
    try check(reconnectModel.snapshot?.accountKey == home.accountKey)
    reconnectModel.start()
    try check(reconnectCache.counts() == (1, 0) && !reconnectModel.busy)
    reconnectModel.shutdown()

    // An owner failure cancels a pending People query. Its late reply cannot restore private data.
    let pendingCache = FixtureSearchCache([home], current: home, now: now)
    let peopleGate = FixtureWorkerGate()
    defer { peopleGate.resume() }
    var pendingDependencies = pendingCache.dependencies
    pendingDependencies.peopleResources = { _ in nil }
    pendingDependencies.refreshPeople = { _, _ in
      _ = try peopleGate.run { try JSONEncoder().encode(PeopleSnapshot.preview) }
      let value = PeopleSnapshot.preview
      return SharedPeopleResources(
        snapshot: value, photos: nil,
        ticket: RefreshTicket(store: "fixture", revision: UUID(), account: value.accountKey))
    }
    pendingDependencies.exchange = { _, _, _ in
      throw WorkerError.diagnostic(WorkerFailure(stage: .filesOwnerMismatch, code: 0))
    }
    let pendingModel = FilesModel(
      preferences: preferences, cached: home, loadCache: false, dependencies: pendingDependencies)
    pendingModel.loadPeople()
    try waitUntil { peopleGate.status().running }
    pendingModel.search(refresh: true)
    try wait(pendingModel)
    try check(pendingModel.snapshot == nil && !pendingModel.peopleLoading)
    peopleGate.resume()
    try waitUntil { peopleGate.status().completed }
    RunLoop.main.run(until: Date().addingTimeInterval(0.05))
    try check(pendingModel.peopleChoices.isEmpty && pendingModel.snapshot == nil)
    try check(try pendingCache.read() == nil)
    pendingModel.shutdown()

    // Cancelled generations cannot clear storage or alter the replacement view.
    for explicitClear in [false, true] {
      let cancelledCache = FixtureSearchCache([home, answer], current: home, now: now)
      let gate = FixtureWorkerGate()
      defer { gate.resume() }
      var dependencies = cancelledCache.dependencies
      dependencies.exchange = { _, _, _ in
        try gate.run {
          throw WorkerError.diagnostic(WorkerFailure(stage: .filesOwnerMismatch, code: 0))
        }
      }
      let cancelledModel = FilesModel(
        preferences: preferences, cached: home, loadCache: false, dependencies: dependencies)
      cancelledModel.search(refresh: true)
      try waitUntil { gate.status().running }
      if explicitClear {
        cancelledModel.clear()
        try check(try cancelledCache.read() == nil)
      } else {
        cancelledModel.cancel()
      }
      gate.resume()
      try waitUntil { gate.status().completed }
      RunLoop.main.run(until: Date().addingTimeInterval(0.05))
      try check(!cancelledModel.busy && (cancelledModel.snapshot == nil) == explicitClear)
      try check(try (cancelledCache.read() == nil) == explicitClear)
      cancelledModel.shutdown()
    }
    return checks
  }
}
