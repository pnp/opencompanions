import CryptoKit
import Darwin
import Foundation
import LocalAuthentication
import Security

protocol CachedSnapshot: Codable, Sendable {
  static var cacheNamespace: String { get }
  static var maximumBytes: Int { get }
  var accountKey: String { get }
  func validated(now: Date) throws -> Self
  static func decode(_ data: Data) throws -> Self
}

extension CachedSnapshot {
  static var maximumBytes: Int { 262_144 }

  static func decode(_ data: Data) throws -> Self {
    guard data.count <= maximumBytes else { throw SnapshotError.invalidData }
    return try JSONDecoder().decode(Self.self, from: data).validated(now: Date())
  }
}

enum SnapshotError: Error {
  case invalidData
  case missingConfiguration
  case groupUnavailable
  case keychain(Int32)
  case accountChanged
  case staleRefresh
  case coordination(Int32)
}

struct RefreshTicket: Sendable {
  let store: String
  let revision: UUID
  let account: String?
}

struct SnapshotStore<Value: CachedSnapshot>: Sendable {
  let group: String
  let keychainGroup: String
  var namespace = Value.cacheNamespace

  static func configured() throws -> Self {
    guard let group = Bundle.main.object(forInfoDictionaryKey: "CompanionAppGroup") as? String,
      let keychain = Bundle.main.object(forInfoDictionaryKey: "CompanionKeychainGroup") as? String,
      !group.isEmpty, !keychain.isEmpty, !group.contains("$("), !keychain.contains("$(")
    else { throw SnapshotError.missingConfiguration }
    return Self(group: group, keychainGroup: keychain)
  }

  private var service: String { keychainGroup + "." + namespace }
  var identity: String { group + "\0" + service }
  var authenticatedData: Data { Data(("OpenCompanion/" + namespace + "/1").utf8) }
  private let header = Data("OCPW1".utf8)

  func fileURL(_ suffix: String = "snapshot") throws -> URL {
    guard
      let container = FileManager.default.containerURL(
        forSecurityApplicationGroupIdentifier: group
      )
    else { throw SnapshotError.groupUnavailable }
    return container.appendingPathComponent(namespace + "." + suffix, isDirectory: false)
  }

  func coordinated<T>(exclusive: Bool, _ operation: () throws -> T) throws -> T {
    let path = try fileURL("lock")
    let descriptor = Darwin.open(path.path, O_RDWR | O_CREAT | O_CLOEXEC | O_NOFOLLOW, 0o600)
    guard descriptor >= 0 else { throw SnapshotError.coordination(errno) }
    defer { Darwin.close(descriptor) }
    let deadline = DispatchTime.now().uptimeNanoseconds + 2_000_000_000
    while flock(descriptor, (exclusive ? LOCK_EX : LOCK_SH) | LOCK_NB) != 0 {
      let code = errno
      guard code == EWOULDBLOCK || code == EINTR else {
        throw SnapshotError.coordination(code)
      }
      guard DispatchTime.now().uptimeNanoseconds < deadline else {
        throw SnapshotError.coordination(ETIMEDOUT)
      }
      usleep(10_000)
    }
    // Keep this inode: unlinking a lock file can split callers into separate locks.
    defer { _ = flock(descriptor, LOCK_UN) }
    return try operation()
  }

  func revision() throws -> UUID? {
    let url = try fileURL("revision")
    guard FileManager.default.fileExists(atPath: url.path) else { return nil }
    let attributes = try FileManager.default.attributesOfItem(atPath: url.path)
    guard attributes[.type] as? FileAttributeType == .typeRegular,
      (attributes[.size] as? NSNumber)?.intValue == 36,
      let text = String(data: try Data(contentsOf: url), encoding: .utf8),
      let value = UUID(uuidString: text)
    else { throw SnapshotError.invalidData }
    return value
  }

  private func advanceRevision() throws -> UUID {
    let value = UUID()
    let url = try fileURL("revision")
    try Data(value.uuidString.utf8).write(to: url, options: [.atomic])
    try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
    return value
  }

  func beginRefresh() throws -> RefreshTicket {
    try coordinated(exclusive: true) {
      let account = try readSnapshot()?.accountKey
      return RefreshTicket(store: identity, revision: try advanceRevision(), account: account)
    }
  }

  func beginRefresh(account: String?) throws -> RefreshTicket {
    try coordinated(exclusive: true) {
      guard try readSnapshot()?.accountKey == account else { throw SnapshotError.staleRefresh }
      return RefreshTicket(store: identity, revision: try advanceRevision(), account: account)
    }
  }

  func detailTicket(account: String, matching predicate: (Value) -> Bool = { _ in true }) throws
    -> RefreshTicket
  {
    try coordinated(exclusive: false) {
      guard let current = try readSnapshot(), current.accountKey == account,
        predicate(current),
        let revision = try revision()
      else { throw SnapshotError.staleRefresh }
      return RefreshTicket(store: identity, revision: revision, account: account)
    }
  }

  func isCurrent(_ ticket: RefreshTicket) throws -> Bool {
    try coordinated(exclusive: false) {
      try ticket.store == identity && revision() == ticket.revision
        && readSnapshot()?.accountKey == ticket.account
    }
  }

  func key(create: Bool) throws -> SymmetricKey? {
    let context = LAContext()
    context.interactionNotAllowed = true
    var query: [String: Any] = [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: service,
      kSecAttrAccount as String: "snapshot-key",
      kSecUseAuthenticationContext as String: context,
      kSecReturnData as String: true,
      kSecMatchLimit as String: kSecMatchLimitOne,
    ]
    #if !OPENCOMPANION_LOCAL_DEV_KEYCHAIN
      query[kSecAttrAccessGroup as String] = keychainGroup
      query[kSecUseDataProtectionKeychain as String] = true
    #endif
    var result: CFTypeRef?
    let status = SecItemCopyMatching(query as CFDictionary, &result)
    if status == errSecSuccess {
      guard let data = result as? Data, data.count == 32 else { throw SnapshotError.invalidData }
      return SymmetricKey(data: data)
    }
    guard status == errSecItemNotFound else { throw SnapshotError.keychain(status) }
    guard create else { return nil }
    let generated = SymmetricKey(size: .bits256)
    let bytes = generated.withUnsafeBytes { Data($0) }
    var attributes: [String: Any] = [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: service,
      kSecAttrAccount as String: "snapshot-key",
      kSecUseAuthenticationContext as String: context,
      kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
      kSecAttrSynchronizable as String: false,
      kSecValueData as String: bytes,
    ]
    #if !OPENCOMPANION_LOCAL_DEV_KEYCHAIN
      attributes[kSecAttrAccessGroup as String] = keychainGroup
      attributes[kSecUseDataProtectionKeychain as String] = true
    #endif
    let inserted = SecItemAdd(attributes as CFDictionary, nil)
    if inserted == errSecDuplicateItem {
      return try key(create: false)
    }
    guard inserted == errSecSuccess else { throw SnapshotError.keychain(inserted) }
    return generated
  }

  func read() throws -> Value? {
    try coordinated(exclusive: false) { try readSnapshot() }
  }

  func read(for ticket: RefreshTicket) throws -> Value? {
    try coordinated(exclusive: false) {
      guard ticket.store == identity, try revision() == ticket.revision else {
        throw SnapshotError.staleRefresh
      }
      let value = try readSnapshot()
      guard value?.accountKey == ticket.account else { throw SnapshotError.accountChanged }
      return value
    }
  }

  func readSnapshot() throws -> Value? {
    let url = try fileURL()
    guard FileManager.default.fileExists(atPath: url.path) else { return nil }
    let attributes = try FileManager.default.attributesOfItem(atPath: url.path)
    guard let size = attributes[.size] as? NSNumber, size.intValue <= Value.maximumBytes + 64,
      attributes[.type] as? FileAttributeType == .typeRegular
    else { throw SnapshotError.invalidData }
    let encrypted = try Data(contentsOf: url)
    guard encrypted.count <= Value.maximumBytes + 64, encrypted.starts(with: header),
      let key = try key(create: false)
    else { throw SnapshotError.invalidData }
    let box = try AES.GCM.SealedBox(combined: encrypted.dropFirst(header.count))
    let plaintext = try AES.GCM.open(box, using: key, authenticating: authenticatedData)
    return try Value.decode(plaintext)
  }

  func write(_ value: Value, for ticket: RefreshTicket) throws {
    let snapshot = try value.validated(now: Date())
    try coordinated(exclusive: true) {
      guard ticket.store == identity, try revision() == ticket.revision else {
        throw SnapshotError.staleRefresh
      }
      let current = try readSnapshot()
      guard ticket.account == current?.accountKey,
        current == nil || current?.accountKey == snapshot.accountKey
      else { throw SnapshotError.accountChanged }
      try publishLocked(snapshot)
    }
  }

  @discardableResult
  func seedIfUninitialized(_ value: Value) throws -> Bool {
    try coordinated(exclusive: true) {
      guard try revision() == nil,
        !FileManager.default.fileExists(atPath: try fileURL().path)
      else { return false }
      try publishLocked(value.validated(now: Date()))
      return true
    }
  }

  private func publishLocked(_ snapshot: Value) throws {
    let plaintext = try JSONEncoder().encode(snapshot)
    guard plaintext.count <= Value.maximumBytes else { throw SnapshotError.invalidData }
    guard let key = try key(create: true) else { throw SnapshotError.invalidData }
    let box = try AES.GCM.seal(plaintext, using: key, authenticating: authenticatedData)
    guard let combined = box.combined else { throw SnapshotError.invalidData }
    let url = try fileURL()
    // Consume the ticket before publishing, including if publication subsequently fails.
    _ = try advanceRevision()
    try (header + combined).write(to: url, options: [.atomic])
    try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
  }

  func clear() throws {
    try coordinated(exclusive: true) {
      try clearLocked()
    }
  }

  func clear(for ticket: RefreshTicket) throws {
    try coordinated(exclusive: true) {
      guard ticket.store == identity, try revision() == ticket.revision,
        try readSnapshot()?.accountKey == ticket.account
      else { throw SnapshotError.staleRefresh }
      try clearLocked()
    }
  }

  private func clearLocked() throws {
    _ = try advanceRevision()
    for url in [try fileURL("photos"), try fileURL()] {
      if FileManager.default.fileExists(atPath: url.path) {
        try FileManager.default.removeItem(at: url)
      }
    }
  }

  func removeTestKey() throws {
    guard namespace == "storage-probe" || namespace.hasPrefix("storage-probe-") else {
      throw SnapshotError.invalidData
    }
    var query: [String: Any] = [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: service,
      kSecAttrAccount as String: "snapshot-key",
    ]
    #if !OPENCOMPANION_LOCAL_DEV_KEYCHAIN
      query[kSecAttrAccessGroup as String] = keychainGroup
      query[kSecUseDataProtectionKeychain as String] = true
    #endif
    let status = SecItemDelete(query as CFDictionary)
    guard status == errSecSuccess || status == errSecItemNotFound else {
      throw SnapshotError.keychain(status)
    }
  }
}
