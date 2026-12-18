import Foundation

@main
enum PeopleStorageReader {
  static func main() {
    do {
      guard var store = FilesPeopleCache.configuredStore() else {
        throw SnapshotError.missingConfiguration
      }
      store.namespace = "storage-probe-people-sharing"
      let fixture = PhotoFixtures.people()
      if CommandLine.arguments.contains("--expect-cleared") {
        guard try FilesPeopleCache.resources(account: fixture.accountKey, store: store) == nil
        else {
          throw SnapshotError.invalidData
        }
      } else {
        guard
          let resources = try FilesPeopleCache.resources(account: fixture.accountKey, store: store),
          resources.people.count == fixture.people.count,
          let person = resources.people.first,
          resources.photo(for: person, account: fixture.accountKey)
            == (CommandLine.arguments.contains("--expect-no-photo")
              ? nil : try PhotoFixtures.image()),
          try store.isCurrent(resources.shared.ticket),
          try FilesPeopleCache.resources(account: "other/account", store: store) == nil,
          try FilesPeopleCache.resources(
            account: fixture.accountKey, store: store,
            now: fixture.refreshedDate.addingTimeInterval(48 * 3600)) == nil
        else { throw SnapshotError.invalidData }
      }
      print("{\"shared_people_photos\":\"passed\"}")
    } catch {
      print("{\"shared_people_photos\":\"failed\"}")
      exit(2)
    }
  }
}
