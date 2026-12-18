import Foundation

struct FilesAccountBinding: Equatable, Sendable {
  let tenant: String
  let owner: String
  var accountKey: String { tenant + "/" + owner }

  init(tenant: String, owner: String) throws {
    let zero = "00000000-0000-0000-0000-000000000000"
    guard let tenant = UUID(uuidString: tenant), let owner = UUID(uuidString: owner),
      tenant.uuidString != zero, owner.uuidString != zero
    else { throw SnapshotError.invalidData }
    self.tenant = tenant.uuidString.lowercased()
    self.owner = owner.uuidString.lowercased()
  }
}

// Keep the request shape exact. Page offsets replace the same accumulated result.
struct FilesCacheKey: Codable, Equatable, Sendable {
  let account: String
  let source: String
  let query: String
  let kind: FileKind
  let activity: FileActivity
  let people: [String]
  let types: [FileKind]
  let showAll: Bool

  init(_ snapshot: FilesSnapshot) {
    account = snapshot.accountKey
    source = snapshot.source
    query = snapshot.query
    kind = snapshot.kind
    activity = snapshot.activity
    people = snapshot.people
    types = snapshot.types
    showAll = snapshot.showAll
  }

  init(request: FilesRequest, smart: Bool, account: String) {
    self.account = account
    source = smart ? "workiq" : "graph"
    query = request.query
    kind = request.kind
    activity = request.activity
    people = request.people
    types = request.effectiveTypes
    showAll = request.effectiveShowAll
  }

  var isHome: Bool {
    source == "graph" && query.isEmpty && kind == .all && activity == .related
      && people.isEmpty && types == FileKind.documents && !showAll
  }
}

struct FilesCacheEntry: Codable, Sendable {
  let key: FilesCacheKey
  let snapshot: FilesSnapshot

  init(_ snapshot: FilesSnapshot) {
    key = FilesCacheKey(snapshot)
    self.snapshot = snapshot
  }

  func usable(now: Date) -> Bool {
    now.timeIntervalSince(snapshot.refreshedDate) <= FilesCacheRecord.retention
  }
}

struct FilesCacheRecord: CachedSnapshot {
  static let cacheNamespace = "files-search-v1"
  static let maximumBytes = 1_048_576
  static let maximumEntryBytes = 262_144
  static let retention: TimeInterval = 48 * 60 * 60

  let version: Int
  let tenant: String
  let owner: String
  var home: FilesCacheEntry?
  // Oldest stored first. Cache selections do not change this order or refreshed timestamps.
  var queries: [FilesCacheEntry]
  var current: FilesCacheKey

  var accountKey: String { tenant.lowercased() + "/" + owner.lowercased() }
  private var entries: [FilesCacheEntry] { (home.map { [$0] } ?? []) + queries }

  init(_ snapshot: FilesSnapshot, now: Date = Date()) throws {
    let entry = FilesCacheEntry(try snapshot.validated(now: now))
    guard entry.usable(now: now) else { throw SnapshotError.invalidData }
    version = 1
    tenant = snapshot.tenant
    owner = snapshot.owner
    home = entry.key.isHome ? entry : nil
    queries = entry.key.isHome ? [] : [entry]
    current = entry.key
    _ = try validated(now: now)
  }

  func validated(now: Date) throws -> Self {
    guard version == 1, queries.count <= 6,
      home.map({ $0.key.isHome }) ?? true,
      queries.allSatisfy({ !$0.key.isHome }),
      entries.contains(where: { $0.key == current }),
      try JSONEncoder().encode(self).count <= Self.maximumBytes
    else { throw SnapshotError.invalidData }
    var keys: [FilesCacheKey] = []
    for entry in entries {
      _ = try entry.snapshot.validated(now: now)
      guard entry.snapshot.tenant.lowercased() == tenant.lowercased(),
        entry.snapshot.owner.lowercased() == owner.lowercased(),
        entry.key == FilesCacheKey(entry.snapshot), !keys.contains(entry.key),
        try JSONEncoder().encode(entry).count <= Self.maximumEntryBytes
      else { throw SnapshotError.invalidData }
      keys.append(entry.key)
    }
    return self
  }

  func read(now: Date = Date()) -> FilesSnapshot? {
    entries.first { $0.key == current && $0.usable(now: now) }?.snapshot
  }

  func readHome(now: Date = Date()) -> FilesSnapshot? {
    guard let home, home.key.isHome, home.key == FilesCacheKey(home.snapshot),
      home.snapshot.accountKey == accountKey, home.usable(now: now)
    else { return nil }
    return home.snapshot
  }

  // Each supplied identity field binds independently. Mismatches are cache misses.
  func lookup(request: FilesRequest, smart: Bool, now: Date = Date()) -> FilesSnapshot? {
    guard request.tenant.map({ $0.lowercased() == tenant.lowercased() }) ?? true,
      request.owner.map({ $0.lowercased() == owner.lowercased() }) ?? true
    else { return nil }
    let key = FilesCacheKey(request: request, smart: smart, account: accountKey)
    return entries.first { $0.key == key && $0.usable(now: now) }?.snapshot
  }

  func selecting(request: FilesRequest, smart: Bool, now: Date = Date()) -> Self? {
    guard let snapshot = lookup(request: request, smart: smart, now: now) else { return nil }
    return selecting(key: FilesCacheKey(snapshot), now: now)
  }

  func selectingHome(now: Date = Date()) -> Self? {
    guard let snapshot = readHome(now: now) else { return nil }
    return selecting(key: FilesCacheKey(snapshot), now: now)
  }

  private func selecting(key: FilesCacheKey, now: Date) -> Self {
    var result = self
    if result.home?.usable(now: now) == false { result.home = nil }
    result.queries.removeAll { !$0.usable(now: now) }
    result.current = key
    return result
  }

  func inserting(_ snapshot: FilesSnapshot, now: Date = Date()) throws -> Self {
    _ = try validated(now: now)
    _ = try snapshot.validated(now: now)
    guard snapshot.accountKey == accountKey else { throw SnapshotError.accountChanged }
    let entry = FilesCacheEntry(snapshot)
    guard entry.usable(now: now),
      try JSONEncoder().encode(entry).count <= Self.maximumEntryBytes
    else { throw SnapshotError.invalidData }
    var result = self
    if result.home?.usable(now: now) == false { result.home = nil }
    result.queries.removeAll { !$0.usable(now: now) || $0.key == entry.key }
    if entry.key.isHome {
      result.home = entry
    } else {
      result.queries.append(entry)
    }
    result.current = entry.key
    while try result.queries.count > 6
      || JSONEncoder().encode(result).count > Self.maximumBytes
    {
      guard let oldest = result.queries.firstIndex(where: { $0.key != result.current }) else {
        throw SnapshotError.invalidData
      }
      result.queries.remove(at: oldest)
    }
    return try result.validated(now: now)
  }
}

struct FilesStore: Sendable {
  let group: String
  let keychainGroup: String
  var namespace = FilesCacheRecord.cacheNamespace
  private var probeMigration: (namespace: String, legacy: String)?

  init(
    group: String, keychainGroup: String, namespace: String = FilesCacheRecord.cacheNamespace
  ) {
    self.group = group
    self.keychainGroup = keychainGroup
    self.namespace = namespace
  }

  static func configured() throws -> Self {
    let store = try SnapshotStore<FilesCacheRecord>.configured()
    return Self(group: store.group, keychainGroup: store.keychainGroup)
  }

  static func storageProbe(
    group: String, keychainGroup: String, namespace: String, legacyNamespace: String
  ) throws -> Self {
    guard namespace.hasPrefix("storage-probe-"),
      legacyNamespace.hasPrefix("storage-probe-"), namespace != legacyNamespace,
      [namespace, legacyNamespace].allSatisfy({
        $0.utf8.count <= 128
          && $0.unicodeScalars.allSatisfy {
            $0.isASCII
              && CharacterSet.alphanumerics.union(CharacterSet(charactersIn: "-"))
                .contains($0)
          }
      })
    else { throw SnapshotError.invalidData }
    var result = Self(group: group, keychainGroup: keychainGroup, namespace: namespace)
    result.probeMigration = (namespace, legacyNamespace)
    return result
  }

  private var storage: SnapshotStore<FilesCacheRecord> {
    SnapshotStore(group: group, keychainGroup: keychainGroup, namespace: namespace)
  }

  private var legacy: SnapshotStore<FilesSnapshot>? {
    // Test/custom namespaces must never inspect or clear the user's legacy cache.
    if let probeMigration, namespace == probeMigration.namespace {
      return SnapshotStore(
        group: group, keychainGroup: keychainGroup, namespace: probeMigration.legacy)
    }
    guard namespace == FilesCacheRecord.cacheNamespace else { return nil }
    return SnapshotStore(group: group, keychainGroup: keychainGroup)
  }

  private func record() throws -> FilesCacheRecord? {
    if let cached = try storage.read() { return cached }
    let uninitialized = try storage.coordinated(exclusive: false) {
      try storage.revision() == nil
        && !FileManager.default.fileExists(atPath: storage.fileURL().path)
    }
    if uninitialized, let previous = try legacy?.read(),
      Date().timeIntervalSince(previous.refreshedDate) <= FilesCacheRecord.retention
    {
      // The seed rechecks both files under its publication lock; a clear wins the race.
      try storage.seedIfUninitialized(FilesCacheRecord(previous))
    }
    return try storage.read()
  }

  func read() throws -> FilesSnapshot? {
    try record()?.read()
  }

  func readAccount() throws -> FilesAccountBinding? {
    try record().map { try FilesAccountBinding(tenant: $0.tenant, owner: $0.owner) }
  }

  func readHome(now: Date = Date()) throws -> FilesSnapshot? {
    try record()?.readHome(now: now)
  }

  func lookup(request: FilesRequest, smart: Bool, now: Date = Date()) throws -> FilesSnapshot? {
    try record()?.lookup(request: request, smart: smart, now: now)
  }

  func activate(request: FilesRequest, smart: Bool, now: Date = Date()) throws -> FilesSnapshot? {
    try activate(now: now) { $0.selecting(request: request, smart: smart, now: now) }
  }

  func activateHome(now: Date = Date()) throws -> FilesSnapshot? {
    try activate(now: now) { $0.selectingHome(now: now) }
  }

  private func activate(
    now: Date, selecting selection: (FilesCacheRecord) -> FilesCacheRecord?
  ) throws -> FilesSnapshot? {
    guard let cached = try record(), selection(cached) != nil else { return nil }
    let ticket = try storage.detailTicket(account: cached.accountKey) {
      selection($0) != nil
    }
    guard let selected = try storage.read(for: ticket).flatMap(selection)
    else { throw SnapshotError.staleRefresh }
    try storage.write(selected, for: ticket)
    return selected.read(now: now)
  }

  func beginRefresh() throws -> RefreshTicket {
    _ = try record()
    return try storage.beginRefresh()
  }

  func beginRefresh(account: String?) throws -> RefreshTicket {
    _ = try record()
    return try storage.beginRefresh(account: account)
  }

  func write(_ snapshot: FilesSnapshot, for ticket: RefreshTicket) throws {
    let current = try storage.read(for: ticket)
    let merged = try current?.inserting(snapshot) ?? FilesCacheRecord(snapshot)
    // A concurrent clear, selection or writer invalidates the captured record's ticket.
    try storage.write(merged, for: ticket)
  }

  func detailTicket(account: String, matching predicate: (FilesSnapshot) -> Bool = { _ in true })
    throws -> RefreshTicket
  {
    try storage.detailTicket(account: account) {
      $0.read().map(predicate) ?? false
    }
  }

  func isCurrent(_ ticket: RefreshTicket) throws -> Bool {
    try storage.isCurrent(ticket)
  }

  func clear(for ticket: RefreshTicket) throws {
    // The canonical tombstone blocks migration without touching a newer legacy generation.
    try storage.clear(for: ticket)
  }

  func clear() throws {
    // Persist the new tombstone first, without holding both store locks.
    try storage.clear()
    try legacy?.clear()
  }

  func removeTestKey() throws {
    try storage.removeTestKey()
  }
}
