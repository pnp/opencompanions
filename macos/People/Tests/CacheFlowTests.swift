import Foundation

final class FixturePeopleStore: PeopleStore, @unchecked Sendable {
  private let lock = NSLock()
  private var value: PeopleSnapshot?
  private var photos: PhotoCache?
  private var photoError: SnapshotError?
  private var revision = UUID()
  private let leaseURL: URL
  private var leaseHook: (@Sendable () throws -> Void)?
  private(set) var writes = 0
  private(set) var photoWrites = 0

  init(_ value: PeopleSnapshot?, photos: PhotoCache?, photoError: SnapshotError? = nil) {
    self.value = value
    self.photos = photos
    self.photoError = photoError
    let directory = URL(fileURLWithPath: FileManager.default.currentDirectoryPath)
      .appendingPathComponent("target/people-refresh-fixtures", isDirectory: true)
    try! FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    leaseURL = directory.appendingPathComponent(UUID().uuidString + ".fetch-lock")
  }

  deinit { try? FileManager.default.removeItem(at: leaseURL) }

  func beforeLease(_ operation: @escaping @Sendable () throws -> Void) {
    lock.lock()
    leaseHook = operation
    lock.unlock()
  }

  func peopleFetchLeaseURL() throws -> URL {
    lock.lock()
    let hook = leaseHook
    leaseHook = nil
    lock.unlock()
    try hook?()
    return leaseURL
  }

  func peopleRefreshState() throws -> PeopleRefreshState {
    lock.lock()
    defer { lock.unlock() }
    return PeopleRefreshState(snapshot: value, revision: revision)
  }

  func beginPeopleRefresh(matching state: PeopleRefreshState) throws -> RefreshTicket {
    lock.lock()
    defer { lock.unlock() }
    guard state.revision == revision, state.snapshot?.accountKey == value?.accountKey else {
      throw SnapshotError.staleRefresh
    }
    revision = UUID()
    return RefreshTicket(store: "people-fixture", revision: revision, account: value?.accountKey)
  }

  func readResources(account: String, now: Date) throws -> SharedPeopleResources? {
    lock.lock()
    defer { lock.unlock() }
    guard let value, value.accountKey == account,
      now.timeIntervalSince(value.refreshedDate) < 48 * 3600
    else { return nil }
    let cache = try PhotoCache.readOptional {
      if let photoError { throw photoError }
      return photos?.accountKey == account ? photos : nil
    }
    return SharedPeopleResources(
      snapshot: value, photos: cache,
      ticket: RefreshTicket(store: "people-fixture", revision: revision, account: account))
  }

  func read() throws -> PeopleSnapshot? {
    lock.lock()
    defer { lock.unlock() }
    return value
  }

  func beginRefresh() throws -> RefreshTicket {
    lock.lock()
    defer { lock.unlock() }
    revision = UUID()
    return RefreshTicket(store: "people-fixture", revision: revision, account: value?.accountKey)
  }

  func write(_ value: PeopleSnapshot, for ticket: RefreshTicket) throws {
    lock.lock()
    defer { lock.unlock() }
    guard ticket.revision == revision else { throw SnapshotError.staleRefresh }
    guard ticket.account == self.value?.accountKey,
      self.value == nil || self.value?.accountKey == value.accountKey
    else { throw SnapshotError.accountChanged }
    self.value = value
    revision = UUID()
    writes += 1
  }

  func peopleTicket(for snapshot: PeopleSnapshot) throws -> RefreshTicket {
    lock.lock()
    defer { lock.unlock() }
    guard value?.accountKey == snapshot.accountKey, value?.refreshed == snapshot.refreshed,
      value?.people == snapshot.people
    else { throw SnapshotError.staleRefresh }
    return RefreshTicket(store: "people-fixture", revision: revision, account: snapshot.accountKey)
  }

  func isCurrent(_ ticket: RefreshTicket) throws -> Bool {
    lock.lock()
    defer { lock.unlock() }
    return ticket.store == "people-fixture" && ticket.revision == revision
      && ticket.account == value?.accountKey
  }

  func readPhotos(account: String) throws -> PhotoCache? {
    lock.lock()
    defer { lock.unlock() }
    if let photoError { throw photoError }
    return value?.accountKey == account && photos?.accountKey == account ? photos : nil
  }

  func failPhotos(_ failure: SnapshotError?) {
    lock.lock()
    photoError = failure
    lock.unlock()
  }

  func writePhoto(_ photo: CachedPhoto, person: PersonRecord, for ticket: RefreshTicket) throws
    -> PhotoCache
  {
    lock.lock()
    defer { lock.unlock() }
    guard ticket.revision == revision, let value, ticket.account == value.accountKey else {
      throw SnapshotError.staleRefresh
    }
    var cache =
      photos ?? PhotoCache(version: 1, tenant: value.tenant, owner: value.owner, entries: [:])
    cache.entries[person.key(in: value)] = photo
    photos = cache
    photoWrites += 1
    return cache
  }

  func clear() throws {
    lock.lock()
    defer { lock.unlock() }
    revision = UUID()
    value = nil
    photos = nil
  }

  func clear(for ticket: RefreshTicket) throws {
    lock.lock()
    defer { lock.unlock() }
    guard ticket.store == "people-fixture", ticket.revision == revision,
      ticket.account == value?.accountKey
    else { throw SnapshotError.staleRefresh }
    revision = UUID()
    value = nil
    photos = nil
  }
}

private final class FixturePeopleWorker: PeopleWorker, @unchecked Sendable {
  private let condition = NSCondition()
  private var held: Set<String> = []
  private var requests: [String: Int] = [:]
  private var returned = 0
  private var hints: [String: String] = [:]
  var discoveredAccounts: [DiscoveredAccount] = []
  let value: PeopleSnapshot
  var verificationValue: PeopleSnapshot?
  var verificationFailure: Error?
  var homeValue: PeopleSnapshot?
  var homeFailure: WorkerError?

  init(_ value: PeopleSnapshot) { self.value = value }

  func hint(for mode: String) -> String? {
    condition.lock()
    defer { condition.unlock() }
    return hints[mode]
  }

  private func remember(_ hint: String?, mode: String) {
    condition.lock()
    hints[mode] = hint
    condition.unlock()
  }

  func discoverAccounts() throws -> [DiscoveredAccount] {
    exchange("accounts")
    return discoveredAccounts
  }

  func run(loginHint: String?) throws -> PeopleSnapshot {
    remember(loginHint, mode: "home")
    return try run()
  }

  func verifyOwner(loginHint: String?) throws -> PeopleSnapshot {
    remember(loginHint, mode: "verify")
    return try verifyOwner()
  }

  func runDetails(_ request: PersonaRequest, section: PersonaSection, loginHint: String?) throws
    -> PersonaReply
  {
    remember(loginHint, mode: section.rawValue)
    return try runDetails(request, section: section)
  }

  func count(_ mode: String) -> Int {
    condition.lock()
    defer { condition.unlock() }
    return requests[mode, default: 0]
  }

  var completed: Int {
    condition.lock()
    defer { condition.unlock() }
    return returned
  }

  func hold(_ mode: String) {
    condition.lock()
    held.insert(mode)
    condition.unlock()
  }

  func release() {
    condition.lock()
    held.removeAll()
    condition.broadcast()
    condition.unlock()
  }

  private func exchange(_ mode: String) {
    condition.lock()
    requests[mode, default: 0] += 1
    while held.contains(mode) { condition.wait() }
    returned += 1
    condition.unlock()
  }

  func run() throws -> PeopleSnapshot {
    exchange("home")
    if let homeFailure { throw homeFailure }
    return homeValue ?? value
  }

  func verifyOwner() throws -> PeopleSnapshot {
    exchange("verify")
    if let verificationFailure { throw verificationFailure }
    let owner = verificationValue ?? value
    return PeopleSnapshot(
      version: 1, tenant: owner.tenant, owner: owner.owner, refreshed: owner.refreshed, people: [])
  }

  func runDetails(_ request: PersonaRequest, section: PersonaSection) throws -> PersonaReply {
    exchange(section.rawValue)
    return PersonaReply(
      version: 1, tenant: request.tenant, owner: request.owner, personID: request.personID,
      address: request.address, section: section, refreshed: value.refreshed, status: .ready,
      organization: nil, files: section == .files ? FileDetails(items: [], more: false) : nil,
      photo: section == .photo ? PhotoDetails(missing: true, hex: nil) : nil)
  }

  // Deliberately return late results after cancellation to exercise the model's guards.
  func cancel(dueToTimeout: Bool) {}
}

private final class FixturePeopleAuthentication: @unchecked Sendable {
  private let lock = NSLock()
  private var mode = AuthMode.edge
  private var hint: String? = "chosen@example.invalid"

  func setMode(_ value: AuthMode) {
    lock.lock()
    mode = value
    lock.unlock()
  }

  func setHint(_ value: String?) {
    lock.lock()
    hint = value
    lock.unlock()
  }

  var dependencies: PeopleAuthentication {
    PeopleAuthentication(
      mode: {
        self.lock.lock()
        defer { self.lock.unlock() }
        return self.mode
      },
      readHint: {
        self.lock.lock()
        defer { self.lock.unlock() }
        return self.hint
      },
      saveHint: { self.setHint($0) }, clearHint: { self.setHint(nil) },
      edgeInstalled: { true })
  }
}

@MainActor
enum PeopleCacheFlowTests {
  static func run() throws -> Int {
    var checks = 0
    func check(_ condition: Bool, line: Int = #line) throws {
      guard condition else { throw NSError(domain: "PeopleCacheFlowCheck", code: line) }
      checks += 1
    }
    func wait(_ ready: () -> Bool, line: Int = #line) throws {
      let end = Date().addingTimeInterval(3)
      while !ready() && Date() < end {
        RunLoop.main.run(until: Date().addingTimeInterval(0.005))
      }
      try check(ready(), line: line)
    }
    func drain(_ worker: FixturePeopleWorker, returned: Int) throws {
      try wait { worker.completed >= returned }
      RunLoop.main.run(until: Date().addingTimeInterval(0.05))
    }
    let now = Date()
    let base = PeopleSnapshot.preview
    let person = PersonRecord(
      id: "synthetic-person", name: "Synthetic Person", title: "Designer", department: "Design",
      office: "Oslo", email: "person@example.invalid",
      chatURL: "https://teams.microsoft.com/l/chat/0/0?users=person@example.invalid",
      mailURL: "https://outlook.office.com/mail/deeplink/compose?to=person@example.invalid")
    func snapshot(age: TimeInterval = 30, otherOwner: Bool = false) -> PeopleSnapshot {
      PeopleSnapshot(
        version: 1, tenant: base.tenant,
        owner: otherOwner ? "00000000-0000-4000-8000-000000000003" : base.owner,
        refreshed: UInt64(now.addingTimeInterval(-age).timeIntervalSince1970), people: [person])
    }
    let fresh = snapshot()
    let image = try PhotoFixtures.image()
    let photos = PhotoCache(
      version: 1, tenant: fresh.tenant, owner: fresh.owner,
      entries: [
        person.key(in: fresh): CachedPhoto(
          address: person.email, fetched: fresh.refreshed, data: image)
      ])
    var opened: [URL] = []
    func model(_ store: FixturePeopleStore?, _ worker: FixturePeopleWorker) -> PeopleModel {
      PeopleModel(
        dependencies: PeopleDependencies(
          store: store, worker: { worker }, now: { now }, open: { opened.append($0) },
          reloadWidgets: {}))
    }

    for age in [30.0, 901.0] {
      let corruptStore = FixturePeopleStore(
        snapshot(age: age), photos: nil, photoError: .invalidData)
      let corruptWorker = FixturePeopleWorker(fresh)
      corruptWorker.hold("home")
      let corrupt = model(corruptStore, corruptWorker)
      try check(corrupt.people == [person] && corrupt.photos == nil && !corrupt.authorized)
      corrupt.reopen()
      corrupt.reopen()
      try check(corrupt.people == [person] && corrupt.photos == nil && !corrupt.authorized)
      if age < 900 {
        try check(!corrupt.refreshing && corruptWorker.count("home") == 0)
      } else {
        try wait { corruptWorker.count("home") == 1 }
        try check(corrupt.refreshing && corrupt.people == [person])
      }
      try check(corruptWorker.count("verify") == 0 && corruptWorker.count("photo") == 0)
      corrupt.cancel()
      corruptWorker.release()
      if age >= 900 { try drain(corruptWorker, returned: 1) }
    }

    for error in [SnapshotError.accountChanged, .keychain(-25308)] {
      let failedStore = FixturePeopleStore(fresh, photos: photos, photoError: error)
      let failedWorker = FixturePeopleWorker(fresh)
      let failed = model(failedStore, failedWorker)
      try check(failed.snapshot == nil && failed.photos == nil && !failed.authorized)
      failed.reopen()
      try check(failed.snapshot == nil && failed.photos == nil && !failed.authorized)
      try check(!failed.refreshing && failedWorker.count("home") == 0)
      try check(failedWorker.count("verify") == 0 && failedWorker.count("photo") == 0)
    }

    let cache = FixturePeopleStore(fresh, photos: photos)
    let worker = FixturePeopleWorker(fresh)
    let first = model(cache, worker)
    first.reopen()
    first.reopen()
    first.loadPhoto(person)
    try check(first.people == [person] && !first.authorized && !first.refreshing)
    try check(worker.count("home") == 0 && worker.count("verify") == 0)
    try check(first.photo(for: person) == image)
    first.query = "Designer"
    try check(first.people == [person])
    first.query = "no match"
    try check(first.people.isEmpty)
    let recreated = model(cache, worker)
    recreated.reopen()
    try check(recreated.photo(for: person) == image && worker.count("photo") == 0)
    recreated.open(person.chatURL)
    try check(opened.isEmpty && worker.count("verify") == 0)
    recreated.select(person)
    try wait { recreated.authorized }
    try check(worker.count("verify") == 1 && worker.count("home") == 0)
    recreated.selectSection(.files)
    try wait { !recreated.detailsLoading }
    recreated.selectSection(.files)
    try check(worker.count("files") == 1 && recreated.details != nil)
    recreated.reopen()
    try check(recreated.selected == person && !recreated.authorized && worker.count("verify") == 1)
    _ = try cache.beginRefresh()
    recreated.reopen()
    try check(recreated.details == nil && recreated.selected == person)
    recreated.verifySelected()
    try wait { recreated.authorized }
    recreated.open(person.chatURL)
    try wait { opened.count == 1 }
    try check(worker.count("verify") == 3)
    recreated.open("https://teams.microsoft.com/l/chat/0/0?users=other@example.invalid")
    try check(opened.count == 1 && worker.count("verify") == 3)
    recreated.refresh()
    try wait { !recreated.refreshing }
    try check(worker.count("home") == 1 && cache.writes == 1)

    let staleStore = FixturePeopleStore(snapshot(age: 901), photos: photos)
    let staleWorker = FixturePeopleWorker(fresh)
    staleWorker.hold("home")
    let stale = model(staleStore, staleWorker)
    stale.reopen()
    stale.reopen()
    try wait { staleWorker.count("home") == 1 }
    stale.reopen()
    try check(stale.refreshing && stale.people == [person] && stale.photo(for: person) == image)
    staleWorker.release()
    try wait { !stale.refreshing }
    stale.reopen()
    try check(staleWorker.count("home") == 1)

    let peerStore = FixturePeopleStore(snapshot(age: 901), photos: photos)
    let producerWorker = FixturePeopleWorker(fresh)
    producerWorker.hold("home")
    let producer = model(peerStore, producerWorker)
    producer.refresh()
    try wait { producerWorker.count("home") == 1 }
    let consumerWorker = FixturePeopleWorker(fresh)
    let consumer = model(peerStore, consumerWorker)
    consumer.reopen()
    producerWorker.release()
    try wait { !producer.refreshing && !consumer.refreshing }
    try check(producer.authorized && !consumer.authorized && consumer.people == [person])
    try check(peerStore.writes == 1 && consumerWorker.count("home") == 0)
    try check(consumerWorker.count("verify") == 0 && consumerWorker.count("photo") == 0)
    consumer.select(person)
    try wait { consumer.authorized }
    try check(consumerWorker.count("verify") == 1 && consumerWorker.count("home") == 0)

    let offlineStore = FixturePeopleStore(snapshot(age: 49 * 3600), photos: nil)
    let offlineLease = try SnapshotFetchLease(url: offlineStore.peopleFetchLeaseURL())
    try check(try offlineLease.tryAcquire())
    try withExtendedLifetime(offlineLease) {
      let offlineWorker = FixturePeopleWorker(fresh)
      let offline = model(offlineStore, offlineWorker)
      offline.reopen()
      try wait { !offline.refreshing }
      try check(offline.people == [person] && !offline.authorized)
      try check(offlineWorker.count("home") == 0 && offlineStore.writes == 0)
    }

    let hiddenOwnerStore = FixturePeopleStore(
      fresh, photos: nil, photoError: .keychain(-25308))
    let hiddenOwnerWorker = FixturePeopleWorker(fresh)
    hiddenOwnerWorker.homeFailure = .diagnostic(WorkerFailure(stage: .ownerMismatch, code: 0))
    let hiddenOwner = model(hiddenOwnerStore, hiddenOwnerWorker)
    try check(hiddenOwner.snapshot == nil)
    hiddenOwner.refresh()
    try wait { !hiddenOwner.refreshing }
    hiddenOwnerStore.failPhotos(nil)
    hiddenOwner.reopen()
    try check(hiddenOwner.snapshot == nil && !hiddenOwner.authorized)
    try check(hiddenOwnerWorker.count("home") == 1 && hiddenOwnerStore.writes == 0)

    let emptyStore = FixturePeopleStore(nil, photos: photos)
    let emptyWorker = FixturePeopleWorker(fresh)
    let empty = model(emptyStore, emptyWorker)
    empty.reopen()
    try wait { !empty.refreshing }
    try check(emptyWorker.count("home") == 1 && empty.people == [person])

    let mismatchWorker = FixturePeopleWorker(fresh)
    mismatchWorker.verificationValue = snapshot(otherOwner: true)
    let mismatch = model(cache, mismatchWorker)
    mismatch.select(person)
    try wait { !mismatch.verifying }
    try check(mismatch.snapshot == nil && mismatch.photos == nil && mismatch.selected == nil)
    mismatch.open(person.chatURL)
    try check(!mismatch.authorized && opened.count == 1)
    mismatch.reopen()
    try check(mismatch.snapshot == nil && mismatchWorker.count("home") == 0)

    let ownerA = PeopleSnapshot(
      version: 1, tenant: fresh.tenant, owner: fresh.owner, refreshed: fresh.refreshed,
      people: base.people)
    let ownerB = PeopleSnapshot(
      version: 1, tenant: fresh.tenant, owner: snapshot(otherOwner: true).owner,
      refreshed: fresh.refreshed, people: base.people)
    let retryStore = FixturePeopleStore(ownerA, photos: photos)
    let retryWorker = FixturePeopleWorker(ownerB)
    let retry = model(retryStore, retryWorker)
    try check(retry.people.count == 4)
    retry.select(ownerA.people[0])
    try wait { !retry.verifying }
    try check(retry.snapshot == nil && retry.photos == nil && !retry.authorized)
    retry.refresh()
    try wait { !retry.refreshing }
    try check(retryStore.writes == 0 && !retry.authorized)
    retry.reopen()
    try check(retry.snapshot == nil && retry.photos == nil && retry.selected == nil)
    try check(retryWorker.count("home") == 1 && !retry.authorized)
    retryWorker.homeFailure = .diagnostic(WorkerFailure(stage: .ownerMismatch, code: 0))
    retry.refresh()
    try wait { !retry.refreshing }
    retry.reopen()
    try check(retry.snapshot == nil && retry.photos == nil && !retry.authorized)
    retryWorker.homeFailure = nil
    retryWorker.homeValue = ownerA
    retryStore.failPhotos(.keychain(-25308))
    retry.refresh()
    try wait { !retry.refreshing }
    try check(retry.snapshot == nil && !retry.authorized)
    retry.reopen()
    try check(retry.snapshot == nil && retry.photos == nil)
    retryStore.failPhotos(nil)
    retry.refresh()
    try wait { !retry.refreshing }
    try check(retry.authorized && retry.people.count == 4 && retryStore.writes == 2)
    retry.reopen()
    try check(retry.people.count == 4 && !retry.authorized && retryWorker.count("home") == 4)

    let rejectedStore = FixturePeopleStore(ownerA, photos: photos)
    let rejectedWorker = FixturePeopleWorker(ownerB)
    let rejected = model(rejectedStore, rejectedWorker)
    rejected.select(ownerA.people[0])
    try wait { !rejected.verifying }
    try rejectedStore.clear()
    try rejectedStore.write(ownerB, for: rejectedStore.beginRefresh())
    rejected.reopen()
    rejectedWorker.verificationValue = ownerA
    rejected.select(ownerB.people[0])
    try wait { !rejected.verifying }
    for rejectedOwner in [ownerA, ownerB] {
      try rejectedStore.clear()
      try rejectedStore.write(rejectedOwner, for: rejectedStore.beginRefresh())
      rejected.reopen()
      try check(rejected.snapshot == nil && rejected.photos == nil && !rejected.authorized)
    }
    rejected.clear()
    try rejectedStore.write(ownerA, for: rejectedStore.beginRefresh())
    rejected.reopen()
    try check(rejected.people.count == 4 && !rejected.authorized)

    for action in ["clear", "cancel", "external-clear", "external-owner", "external-revision"] {
      let store = FixturePeopleStore(fresh, photos: photos)
      let pendingWorker = FixturePeopleWorker(fresh)
      let pending = model(store, pendingWorker)
      pending.select(person)
      try wait { pending.authorized }
      pendingWorker.hold("verify")
      pending.open(person.mailURL)
      try wait { pendingWorker.count("verify") == 2 }
      switch action {
      case "clear": pending.clear()
      case "cancel": pending.cancel()
      case "external-owner":
        try store.clear()
        try store.write(snapshot(otherOwner: true), for: store.beginRefresh())
      case "external-revision": _ = try store.beginRefresh()
      default: try store.clear()
      }
      pendingWorker.release()
      try drain(pendingWorker, returned: 2)
      try check(!pending.authorized && opened.count == 1)
      if action != "cancel" { try check(pending.snapshot == nil && pending.photos == nil) }
      pending.open(person.mailURL)
      try check(opened.count == 1)
      if action == "clear" {
        pending.reopen()
        try check(pending.snapshot == nil && pendingWorker.count("home") == 0)
        try check(pending.message == "Local cache cleared. Refresh to reconnect.")
      }
    }

    for action in ["clear", "cancel", "external-clear"] {
      let store = FixturePeopleStore(fresh, photos: photos)
      let pendingWorker = FixturePeopleWorker(fresh)
      pendingWorker.hold("home")
      let pending = model(store, pendingWorker)
      pending.refresh()
      try wait { pendingWorker.count("home") == 1 }
      if action == "clear" {
        pending.clear()
      } else if action == "cancel" {
        pending.cancel()
      } else {
        try store.clear()
      }
      pendingWorker.release()
      try drain(pendingWorker, returned: 1)
      try check(store.writes == 0 && !pending.authorized)
    }

    for clear in [true, false] {
      let photoStore = FixturePeopleStore(fresh, photos: nil)
      let photoWorker = FixturePeopleWorker(fresh)
      photoWorker.hold("photo")
      let photoModel = model(photoStore, photoWorker)
      photoModel.select(person)
      try wait { photoWorker.count("photo") == 1 }
      if clear { photoModel.clear() } else { photoModel.cancel() }
      photoWorker.release()
      try drain(photoWorker, returned: 2)
      try check(photoStore.photoWrites == 0 && photoModel.photos == nil)
    }

    let detailStore = FixturePeopleStore(fresh, photos: photos)
    let detailWorker = FixturePeopleWorker(fresh)
    detailWorker.hold("verify")
    let detailModel = model(detailStore, detailWorker)
    detailModel.select(person)
    try wait { detailWorker.count("verify") == 1 }
    detailModel.selectSection(.files)
    try check(detailWorker.count("files") == 0 && detailModel.details == nil)
    detailWorker.release()
    try wait { detailModel.authorized }
    detailWorker.hold("files")
    detailModel.selectSection(.files)
    try wait { detailWorker.count("files") == 1 }
    detailModel.clear()
    detailWorker.release()
    try drain(detailWorker, returned: 2)
    try check(detailModel.details == nil && !detailModel.authorized)

    let switchedStore = FixturePeopleStore(fresh, photos: photos)
    let switchedWorker = FixturePeopleWorker(fresh)
    let switched = model(switchedStore, switchedWorker)
    switched.select(person)
    try wait { switched.authorized }
    try switchedStore.clear()
    try switchedStore.write(snapshot(otherOwner: true), for: switchedStore.beginRefresh())
    switched.reopen()
    try check(switched.selected == nil && switched.photos == nil && !switched.authorized)
    try check(switched.snapshot?.owner == snapshot(otherOwner: true).owner)
    try check(switchedWorker.count("home") == 0 && switchedWorker.count("verify") == 1)

    let obsoleteStore = FixturePeopleStore(fresh, photos: photos)
    let obsolete = model(obsoleteStore, FixturePeopleWorker(fresh))
    try obsoleteStore.clear()
    try obsoleteStore.write(snapshot(otherOwner: true), for: obsoleteStore.beginRefresh())
    obsolete.clear()
    try check(try obsoleteStore.read()?.accountKey == snapshot(otherOwner: true).accountKey)
    try check(obsolete.snapshot == nil && !obsolete.authorized)

    let changed = model(cache, worker)
    changed.select(person)
    try wait { changed.authorized }
    try cache.clear()
    changed.open(person.chatURL)
    try check(opened.count == 1 && !changed.authorized)
    changed.reopen()
    try check(changed.snapshot == nil && changed.photos == nil && changed.selected == nil)
    try check(!changed.authorized && worker.count("home") == 1)
    let unavailable = model(nil, worker)
    unavailable.reopen()
    try check(!unavailable.refreshing && worker.count("home") == 1)
    unavailable.clear()
    try check(unavailable.message == "The local cache could not be cleared.")
    try check(!unavailable.authorized)

    let edgeSettings = FixturePeopleAuthentication()
    let edgeStore = FixturePeopleStore(fresh, photos: photos)
    let edgeWorker = FixturePeopleWorker(fresh)
    let edge = PeopleModel(
      dependencies: PeopleDependencies(
        store: edgeStore, worker: { edgeWorker }, now: { now }, open: { opened.append($0) },
        reloadWidgets: {}, authentication: edgeSettings.dependencies))
    edge.reopen()
    edge.reopen()
    try check(!edge.authorized && edgeWorker.count("home") == 0)
    try check(edgeWorker.count("accounts") == 0 && edgeWorker.count("verify") == 0)
    edge.select(person)
    try wait { edge.authorized }
    try check(edgeWorker.hint(for: "verify") == "chosen@example.invalid")
    edge.selectSection(.files)
    try wait { !edge.detailsLoading }
    try check(edgeWorker.hint(for: "files") == "chosen@example.invalid")
    edgeWorker.hold("verify")
    edge.open(person.mailURL)
    try wait { edgeWorker.count("verify") == 2 }
    edgeSettings.setMode(.broker)
    edge.reopen()
    edgeWorker.release()
    try drain(edgeWorker, returned: 3)
    try check(!edge.isEdgeMode && !edge.authorized && edge.snapshot == nil && opened.count == 1)

    let switchingSettings = FixturePeopleAuthentication()
    let switchingStore = FixturePeopleStore(fresh, photos: photos)
    let switchingWorker = FixturePeopleWorker(fresh)
    switchingWorker.hold("home")
    switchingWorker.discoveredAccounts = [
      DiscoveredAccount(
        username: "other@example.invalid", displayName: "Other", tenant: fresh.tenant)
    ]
    let switching = PeopleModel(
      dependencies: PeopleDependencies(
        store: switchingStore, worker: { switchingWorker }, now: { now }, reloadWidgets: {},
        authentication: switchingSettings.dependencies))
    switching.refresh()
    try wait { switchingWorker.count("home") == 1 }
    switching.switchEdgeAccount()
    try wait { switching.accountPickerAccounts?.count == 1 }
    switchingWorker.release()
    try drain(switchingWorker, returned: 2)
    try check(switching.snapshot == nil && !switching.authorized && switchingStore.writes == 0)
    try check(switchingWorker.count("home") == 1)
    try check(switching.selectEdgeAccount("other@example.invalid"))
    try wait { !switching.refreshing }
    try check(switching.authorized && switchingWorker.hint(for: "home") == "other@example.invalid")
    try check(switchingWorker.count("home") == 2 && switchingStore.writes == 1)
    switching.cancel()
    let missingHintSettings = FixturePeopleAuthentication()
    missingHintSettings.setHint(nil)
    let missingHintWorker = FixturePeopleWorker(fresh)
    missingHintWorker.verificationFailure = PeopleWorkerError.accountSelectionRequired
    let missingHint = PeopleModel(
      dependencies: PeopleDependencies(
        store: FixturePeopleStore(fresh, photos: photos), worker: { missingHintWorker },
        now: { now }, reloadWidgets: {}, authentication: missingHintSettings.dependencies))
    missingHint.select(person)
    try wait { !missingHint.verifying }
    try check(missingHint.manualAccountPrompt && !missingHint.authorized)
    return checks
  }
}

#if PEOPLE_CACHE_TESTS
  @main
  enum PeopleCacheTestMain {
    @MainActor
    static func main() throws {
      let checks =
        try PeopleCacheFlowTests.run() + SharedPeopleRefreshTests.run() + WorkerSuccessTests.run()
      print("{\"people_cache_checks\":\(checks),\"result\":\"passed\"}")
    }
  }
#endif
