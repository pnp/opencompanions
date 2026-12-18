import CryptoKit
import Darwin
import Foundation

typealias SharedStore = SnapshotStore<PeopleSnapshot>

struct SharedPeopleResources: Sendable {
  let snapshot: PeopleSnapshot
  let photos: PhotoCache?
  let ticket: RefreshTicket
}

extension SnapshotStore where Value == PeopleSnapshot {
  static func sharedConsumer(bundle: Bundle = .main) -> Self? {
    guard let group = bundle.object(forInfoDictionaryKey: "CompanionPeopleAppGroup") as? String,
      let keychain = bundle.object(forInfoDictionaryKey: "CompanionPeopleKeychainGroup") as? String,
      let own = bundle.object(forInfoDictionaryKey: "CompanionAppGroup") as? String,
      let team = own.split(separator: ".").first,
      group == "\(team).org.pnp.companions.people.shared",
      keychain == "\(team).org.pnp.companions.people.cache"
    else { return nil }
    return Self(group: group, keychainGroup: keychain)
  }

  func readResources(account: String, now: Date = Date()) throws -> SharedPeopleResources? {
    try coordinated(exclusive: false) {
      guard let snapshot = try readSnapshot(), snapshot.accountKey == account,
        now.timeIntervalSince(snapshot.refreshedDate) < 48 * 3600,
        let revision = try revision()
      else { return nil }
      return SharedPeopleResources(
        snapshot: snapshot, photos: try readOptionalPhotosLocked(account: account),
        ticket: RefreshTicket(store: identity, revision: revision, account: account))
    }
  }

  func readPhotos(account: String) throws -> PhotoCache? {
    try coordinated(exclusive: false) {
      guard try readSnapshot()?.accountKey == account else { return nil }
      return try readPhotosLocked(account: account)
    }
  }

  private func readPhotosLocked(account: String) throws -> PhotoCache? {
    let url = try fileURL("photos")
    guard FileManager.default.fileExists(atPath: url.path) else { return nil }
    let attributes = try FileManager.default.attributesOfItem(atPath: url.path)
    guard attributes[.type] as? FileAttributeType == .typeRegular else {
      throw SnapshotError.coordination(EINVAL)
    }
    guard let size = attributes[.size] as? NSNumber, size.intValue <= PhotoCache.maximumBytes + 64,
      let key = try key(create: false)
    else { throw SnapshotError.invalidData }
    let data = try Data(contentsOf: url)
    guard data.count <= PhotoCache.maximumBytes + 64, data.starts(with: Data("OCPH1".utf8))
    else { throw SnapshotError.invalidData }
    let plaintext = try AES.GCM.open(
      AES.GCM.SealedBox(combined: data.dropFirst(5)), using: key,
      authenticating: authenticatedData + Data("/photos".utf8))
    guard plaintext.count <= PhotoCache.maximumBytes else { throw SnapshotError.invalidData }
    let cache = try JSONDecoder().decode(PhotoCache.self, from: plaintext).validated()
    guard cache.accountKey == account else { throw SnapshotError.accountChanged }
    return cache
  }

  func writePhoto(_ photo: CachedPhoto, person: PersonRecord, for ticket: RefreshTicket) throws
    -> PhotoCache
  {
    try coordinated(exclusive: true) {
      guard ticket.store == identity, try revision() == ticket.revision,
        let snapshot = try readSnapshot(), snapshot.accountKey == ticket.account,
        photo.address == person.email
      else { throw SnapshotError.staleRefresh }
      let existing = try readOptionalPhotosLocked(account: snapshot.accountKey)
      var cache =
        existing
        ?? PhotoCache(version: 1, tenant: snapshot.tenant, owner: snapshot.owner, entries: [:])
      cache.entries = cache.entries.filter { $0.value.isFresh() }
      cache.entries[person.key(in: snapshot)] = photo
      while cache.entries.count > PhotoCache.maximumEntries {
        guard let oldest = cache.entries.min(by: { $0.value.fetched < $1.value.fetched })?.key
        else { break }
        cache.entries.removeValue(forKey: oldest)
      }
      _ = try cache.validated()
      let plaintext = try JSONEncoder().encode(cache)
      guard plaintext.count <= PhotoCache.maximumBytes, let key = try key(create: true) else {
        throw SnapshotError.invalidData
      }
      let encrypted = try AES.GCM.seal(
        plaintext, using: key, authenticating: authenticatedData + Data("/photos".utf8))
      guard let combined = encrypted.combined else { throw SnapshotError.invalidData }
      let url = try fileURL("photos")
      try (Data("OCPH1".utf8) + combined).write(to: url, options: [.atomic])
      try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
      return cache
    }
  }

  private func readOptionalPhotosLocked(account: String) throws -> PhotoCache? {
    try PhotoCache.readOptional { try readPhotosLocked(account: account) }
  }
}
