import Foundation

@main
enum StorageProbe {
  static func main() {
    do {
      var store = try SharedStore.configured()
      let mode = CommandLine.arguments.dropFirst().first ?? "roundtrip"
      if mode == "read-live" {
        guard let value = try store.read() else { throw SnapshotError.invalidData }
        print("{\"sandboxed_live_cache\":\"passed\",\"people_count\":\(value.people.count)}")
        return
      }
      if mode == "read-live-photos" {
        guard let snapshot = try store.read(),
          let cache = try store.readPhotos(account: snapshot.accountKey)
        else { throw SnapshotError.invalidData }
        print("{\"sandboxed_photo_cache\":\"passed\",\"entries\":\(cache.entries.count)}")
        return
      }
      let sharing = [
        "shared-write", "shared-other", "shared-clear", "shared-cleanup", "shared-corrupt-photo",
      ].contains(mode)
      store.namespace = sharing ? "storage-probe-people-sharing" : "storage-probe"
      let original = sharing ? PhotoFixtures.people() : PeopleSnapshot.preview
      let fixture =
        mode == "shared-other"
        ? PeopleSnapshot(
          version: original.version, tenant: original.tenant,
          owner: "00000000-0000-4000-8000-000000000003",
          refreshed: original.refreshed, people: original.people)
        : original
      let other = PeopleSnapshot(
        version: fixture.version, tenant: fixture.tenant,
        owner: "00000000-0000-4000-8000-000000000003",
        refreshed: fixture.refreshed, people: fixture.people
      )
      if mode == "shared-corrupt-photo" {
        let url = try store.fileURL("photos")
        var data = try Data(contentsOf: url)
        guard !data.isEmpty else { throw SnapshotError.invalidData }
        data[data.count - 1] ^= 1
        try data.write(to: url, options: [.atomic])
      }
      if mode == "pending-photo" {
        guard let current = try store.read() else { throw SnapshotError.invalidData }
        let ticket = try store.detailTicket(account: current.accountKey)
        try FileHandle.standardOutput.write(contentsOf: Data("{\"ticket\":\"ready\"}\n".utf8))
        guard try FileHandle.standardInput.read(upToCount: 1)?.count == 1 else {
          throw SnapshotError.invalidData
        }
        do {
          _ = try store.writePhoto(
            CachedPhoto(
              address: current.people[0].email, fetched: current.refreshed,
              data: try PhotoFixtures.image()),
            person: current.people[0], for: ticket)
          print("{\"commit\":\"accepted\"}")
        } catch SnapshotError.staleRefresh {
          print("{\"commit\":\"stale\"}")
        }
        return
      }
      if mode == "pending-a" || mode == "pending-b" {
        let ticket = try store.beginRefresh()
        try FileHandle.standardOutput.write(contentsOf: Data("{\"ticket\":\"ready\"}\n".utf8))
        guard try FileHandle.standardInput.read(upToCount: 1)?.count == 1 else {
          throw SnapshotError.invalidData
        }
        do {
          try store.write(mode == "pending-a" ? fixture : other, for: ticket)
          print("{\"commit\":\"accepted\"}")
        } catch SnapshotError.staleRefresh {
          print("{\"commit\":\"stale\"}")
        }
        return
      }
      if mode == "clear-cache" || mode == "shared-clear" {
        try store.clear()
      }
      if mode == "assert-empty" {
        guard try store.read() == nil else { throw SnapshotError.invalidData }
        guard
          let container = FileManager.default.containerURL(
            forSecurityApplicationGroupIdentifier: store.group),
          !FileManager.default.fileExists(
            atPath: container.appendingPathComponent("storage-probe.photos").path)
        else { throw SnapshotError.invalidData }
      }
      if mode == "assert-b" {
        guard try store.read()?.accountKey == other.accountKey else {
          throw SnapshotError.invalidData
        }
      }
      if mode == "photo-bounds" {
        guard let current = try store.read() else { throw SnapshotError.invalidData }
        let ticket = try store.detailTicket(account: current.accountKey)
        let image = try PhotoFixtures.image()
        for index in 0...PhotoCache.maximumEntries {
          let person = PersonRecord(
            id: "fixture-\(index)", name: "Synthetic person", title: "", department: "",
            office: "", email: "", chatURL: nil, mailURL: nil)
          _ = try store.writePhoto(
            CachedPhoto(address: "", fetched: current.refreshed, data: image), person: person,
            for: ticket)
        }
        guard
          try store.readPhotos(account: current.accountKey)?.entries.count
            == PhotoCache.maximumEntries
        else { throw SnapshotError.invalidData }
      }
      if mode == "write" || mode == "roundtrip" || mode == "shared-write" || mode == "shared-other"
      {
        try store.clear()
        let ticket = try store.beginRefresh()
        try store.write(fixture, for: ticket)
        do {
          try store.write(fixture, for: ticket)
          throw SnapshotError.invalidData
        } catch SnapshotError.staleRefresh {}
        let photoTicket = try store.detailTicket(account: fixture.accountKey)
        let image = try PhotoFixtures.image()
        _ = try store.writePhoto(
          CachedPhoto(address: fixture.people[0].email, fetched: fixture.refreshed, data: image),
          person: fixture.people[0], for: photoTicket)
        _ = try store.writePhoto(
          CachedPhoto(address: fixture.people[1].email, fetched: fixture.refreshed, data: nil),
          person: fixture.people[1], for: photoTicket)
      }
      if mode == "read" || mode == "roundtrip" {
        guard let value = try store.read(), value.people.count == 4 else {
          throw SnapshotError.invalidData
        }
        let detailTicket = try store.detailTicket(account: value.accountKey)
        guard try store.isCurrent(detailTicket) else { throw SnapshotError.invalidData }
        guard let photoCache = try store.readPhotos(account: value.accountKey),
          photoCache.photo(for: value.people[0], in: value) == (try PhotoFixtures.image()),
          let missing = photoCache.entries[value.people[1].key(in: value)],
          missing.data == nil, missing.isFresh()
        else { throw SnapshotError.invalidData }
        guard try store.readPhotos(account: "another-account") == nil else {
          throw SnapshotError.invalidData
        }
        _ = try store.beginRefresh()
        guard try !store.isCurrent(detailTicket) else { throw SnapshotError.invalidData }
        do {
          _ = try store.writePhoto(
            CachedPhoto(address: value.people[0].email, fetched: value.refreshed, data: nil),
            person: value.people[0], for: detailTicket)
          throw SnapshotError.invalidData
        } catch SnapshotError.staleRefresh {}
        let other = PeopleSnapshot(
          version: value.version, tenant: value.tenant,
          owner: "00000000-0000-4000-8000-000000000003",
          refreshed: value.refreshed, people: value.people
        )
        do {
          try store.write(other, for: store.beginRefresh())
          throw SnapshotError.invalidData
        } catch SnapshotError.accountChanged {}
        guard try store.read()?.accountKey == value.accountKey,
          let container = FileManager.default.containerURL(
            forSecurityApplicationGroupIdentifier: store.group)
        else { throw SnapshotError.invalidData }
        let file = container.appendingPathComponent("storage-probe.snapshot")
        let photoFile = container.appendingPathComponent("storage-probe.photos")
        let encryptedPhotos = try Data(contentsOf: photoFile)
        guard encryptedPhotos.range(of: try PhotoFixtures.image()) == nil else {
          throw SnapshotError.invalidData
        }
        var damagedPhotos = encryptedPhotos
        damagedPhotos[damagedPhotos.count - 1] ^= 1
        try damagedPhotos.write(to: photoFile)
        var photoRejected = false
        do { _ = try store.readPhotos(account: value.accountKey) } catch { photoRejected = true }
        guard photoRejected else { throw SnapshotError.invalidData }
        let repaired = try store.writePhoto(
          CachedPhoto(
            address: value.people[0].email, fetched: value.refreshed,
            data: try PhotoFixtures.image()),
          person: value.people[0], for: store.detailTicket(account: value.accountKey))
        guard repaired.photo(for: value.people[0], in: value) != nil,
          try store.read()?.accountKey == value.accountKey
        else { throw SnapshotError.invalidData }
        try encryptedPhotos.write(to: photoFile)
        let encrypted = try Data(contentsOf: file)
        guard encrypted.range(of: Data(value.people[0].name.utf8)) == nil else {
          throw SnapshotError.invalidData
        }
        var corrupted = encrypted
        corrupted[corrupted.count - 1] ^= 1
        try corrupted.write(to: file)
        var rejected = false
        do { _ = try store.read() } catch { rejected = true }
        try encrypted.write(to: file)
        guard rejected else { throw SnapshotError.invalidData }
      }
      if mode == "cleanup" || mode == "roundtrip" || mode == "shared-cleanup" {
        try store.clear()
        guard try store.readPhotos(account: fixture.accountKey) == nil else {
          throw SnapshotError.invalidData
        }
        try store.removeTestKey()
      }
      print("{\"shared_encrypted_storage\":\"passed\"}")
    } catch SnapshotError.keychain(let status) {
      print("{\"shared_encrypted_storage\":\"keychain_failed\",\"code\":\(status)}")
      exit(2)
    } catch {
      print("{\"shared_encrypted_storage\":\"failed\"}")
      exit(2)
    }
  }
}
