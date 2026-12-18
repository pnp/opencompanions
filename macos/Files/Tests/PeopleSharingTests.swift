import Foundation

private final class FixturePeopleSource: @unchecked Sendable {
  private let lock = NSLock()
  private var resource: FilesPeopleResources?
  private var requests = 0
  private let files = FixtureSearchCache([.preview], current: .preview, now: Date())

  init(_ resource: FilesPeopleResources?) { self.resource = resource }

  func replace(_ resource: FilesPeopleResources?) {
    lock.lock()
    defer { lock.unlock() }
    self.resource = resource
  }

  func read(account: String) -> FilesPeopleResources? {
    lock.lock()
    defer { lock.unlock() }
    return resource?.shared.snapshot.accountKey == account ? resource : nil
  }

  func exchange() throws -> Data {
    lock.lock()
    defer { lock.unlock() }
    requests += 1
    let value = PeopleSnapshot.preview
    return try JSONEncoder().encode(
      PeopleSnapshot(
        version: 1, tenant: value.tenant, owner: value.owner, refreshed: value.refreshed, people: []
      ))
  }

  var requestCount: Int {
    lock.lock()
    defer { lock.unlock() }
    return requests
  }

  var dependencies: FilesSearchDependencies {
    var value = files.dependencies
    value.peopleResources = { self.read(account: $0) }
    value.peopleExchange = { _, _, _ in try self.exchange() }
    value.refreshPeople = { account, _ in
      _ = try self.exchange()
      return self.read(account: account)?.shared
    }
    return value
  }
}

@MainActor
enum PeopleSharingTests {
  static func run() throws -> Int {
    var checks = 0
    func check(_ condition: Bool, line: Int = #line) throws {
      guard condition else { throw NSError(domain: "PeopleSharingTests", code: line) }
      checks += 1
    }
    func wait(_ model: FilesModel) throws {
      let end = Date().addingTimeInterval(3)
      while model.peopleLoading && Date() < end {
        RunLoop.main.run(until: Date().addingTimeInterval(0.01))
      }
      try check(!model.peopleLoading)
    }
    let home = PhotoFixtures.people()
    let person = home.people[0]
    let image = try PhotoFixtures.image()
    let photos = PhotoCache(
      version: 1, tenant: home.tenant, owner: home.owner,
      entries: [
        person.key(in: home): CachedPhoto(
          address: person.email, fetched: home.refreshed, data: image)
      ])
    let ticket = RefreshTicket(store: "fixture", revision: UUID(), account: home.accountKey)
    let resource = try FilesPeopleResources(
      SharedPeopleResources(snapshot: home, photos: photos, ticket: ticket),
      account: home.accountKey)
    let choice = resource.people[0]
    try check(resource.people.count == home.people.count)
    try check(resource.photo(for: choice, account: home.accountKey) == image)
    try check(resource.photo(for: choice, account: "other/account") == nil)
    try check(
      resource.photo(
        for: FilePerson(id: choice.id, name: choice.name, email: "another@example.invalid"),
        account: home.accountKey) == nil)
    try check(
      resource.photo(
        for: FilePerson(id: "another-id", name: choice.name, email: choice.email),
        account: home.accountKey) == nil)
    try check(
      resource.photo(
        for: choice, account: home.accountKey,
        now: home.refreshedDate.addingTimeInterval(48 * 3600)) == nil)
    try check((try? FilesPeopleResources(resource.shared, account: "other/account")) == nil)
    var damaged = photos
    damaged.entries[person.key(in: home)] = CachedPhoto(
      address: person.email, fetched: home.refreshed, data: Data([1, 2, 3]))
    try check((try? damaged.validated()) == nil)

    let source = FixturePeopleSource(resource)
    let suite = "org.pnp.companions.files.people-sharing." + UUID().uuidString
    let preferences = UserDefaults(suiteName: suite)!
    defer { preferences.removePersistentDomain(forName: suite) }
    let model = FilesModel(
      preferences: preferences, cached: .preview, loadCache: false,
      dependencies: source.dependencies)
    model.loadPeople()
    try wait(model)
    try check(model.peopleChoices == resource.people && source.requestCount == 0)
    try check(model.personPhoto(choice) == image)
    let restarted = FilesModel(
      preferences: preferences, cached: .preview, loadCache: false,
      dependencies: source.dependencies)
    restarted.loadPeople()
    try wait(restarted)
    try check(restarted.personPhoto(choice) == image && source.requestCount == 0)
    restarted.shutdown()

    let withoutPhoto = try FilesPeopleResources(
      SharedPeopleResources(snapshot: home, photos: nil, ticket: ticket), account: home.accountKey)
    source.replace(withoutPhoto)
    model.loadPeople()
    try wait(model)
    try check(model.personPhoto(choice) == nil && source.requestCount == 0)
    source.replace(nil)
    model.loadPeople()
    try wait(model)
    try check(model.peopleChoices.isEmpty && model.personPhoto(choice) == nil)
    try check(source.requestCount == 1)
    model.loadPeople()
    try wait(model)
    try check(model.personPhoto(choice) == nil)
    let stale = PeopleSnapshot(
      version: 1, tenant: home.tenant, owner: home.owner, refreshed: home.refreshed - 901,
      people: home.people)
    source.replace(
      try FilesPeopleResources(
        SharedPeopleResources(snapshot: stale, photos: photos, ticket: ticket),
        account: home.accountKey))
    let beforeStale = source.requestCount
    model.loadPeople()
    try wait(model)
    try check(source.requestCount == beforeStale + 1)
    try check(model.peopleChoices == resource.people && model.personPhoto(choice) == image)
    let empty = PeopleSnapshot(
      version: 1, tenant: home.tenant, owner: home.owner, refreshed: home.refreshed, people: [])
    source.replace(
      try FilesPeopleResources(
        SharedPeopleResources(snapshot: empty, photos: nil, ticket: ticket),
        account: home.accountKey))
    let beforeEmpty = source.requestCount
    model.loadPeople()
    try wait(model)
    try check(model.peopleChoices.isEmpty && source.requestCount == beforeEmpty)
    model.shutdown()
    let separateCache = FixtureSearchCache([.preview], current: .preview, now: Date())
    var separateDependencies = separateCache.dependencies
    separateDependencies.peopleResources = { _ in nil }
    separateDependencies.refreshPeople = { _, _ in throw PeopleRefreshError.foreignCache }
    let separate = FilesModel(
      preferences: preferences, cached: .preview, loadCache: false,
      dependencies: separateDependencies)
    for _ in 0..<2 {
      separate.loadPeople()
      try wait(separate)
      try check(separate.snapshot?.accountKey == FilesSnapshot.preview.accountKey)
      try check(try separateCache.read()?.accountKey == FilesSnapshot.preview.accountKey)
      try check(separate.peopleChoices.isEmpty)
    }
    separate.shutdown()
    return checks
  }
}
