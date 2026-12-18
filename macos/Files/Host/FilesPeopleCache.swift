import Foundation

enum FilesPeopleCache {
  static func read(account: String, bundle: Bundle = .main) throws -> [FilePerson] {
    try resources(account: account, bundle: bundle)?.people ?? []
  }

  static func resources(account: String, bundle: Bundle = .main) throws -> FilesPeopleResources? {
    guard let store = configuredStore(bundle: bundle) else { return nil }
    return try resources(account: account, store: store)
  }

  static func configuredStore(bundle: Bundle = .main) -> SharedStore? {
    SharedStore.sharedConsumer(bundle: bundle)
  }

  static func resources(account: String, store: SharedStore, now: Date = Date()) throws
    -> FilesPeopleResources?
  {
    guard let resources = try store.readResources(account: account, now: now) else { return nil }
    return try FilesPeopleResources(resources, account: account)
  }
}

struct FilesPeopleResources: Sendable {
  let people: [FilePerson]
  let shared: SharedPeopleResources

  init(_ shared: SharedPeopleResources, account: String) throws {
    people = try FilesPeopleReply.decode(JSONEncoder().encode(shared.snapshot), account: account)
    self.shared = shared
  }

  func photo(for person: FilePerson, account: String, now: Date = Date()) -> Data? {
    guard shared.snapshot.accountKey == account,
      now.timeIntervalSince(shared.snapshot.refreshedDate) < 48 * 3600
    else { return nil }
    let record = PersonRecord(
      id: person.id, name: person.name, title: "", department: "", office: "",
      email: person.email, chatURL: nil, mailURL: nil)
    return shared.photos?.photo(for: record, in: shared.snapshot, now: now)
  }
}
