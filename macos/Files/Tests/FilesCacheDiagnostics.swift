import Foundation

enum FilesCacheDiagnostics {
  static func run(group: String, keychainGroup: String) throws -> Int {
    let suffix = UUID().uuidString.lowercased()
    let namespace = "storage-probe-query-cache-" + suffix
    let legacyNamespace = "storage-probe-query-legacy-" + suffix
    let raw = SnapshotStore<FilesCacheRecord>(
      group: group, keychainGroup: keychainGroup, namespace: namespace)
    let legacy = SnapshotStore<FilesSnapshot>(
      group: group, keychainGroup: keychainGroup, namespace: legacyNamespace)
    func instance() throws -> FilesStore {
      try FilesStore.storageProbe(
        group: group, keychainGroup: keychainGroup,
        namespace: namespace, legacyNamespace: legacyNamespace)
    }
    func cleanup() throws {
      try raw.clear()
      try legacy.clear()
      try raw.removeTestKey()
      try legacy.removeTestKey()
    }
    var cleaned = false
    defer { if !cleaned { try? cleanup() } }

    var checks = 0
    func check(_ condition: @autoclosure () throws -> Bool, line: Int = #line) throws {
      guard try condition() else {
        throw NSError(domain: "FilesCacheStorageCheck", code: line)
      }
      checks += 1
    }
    func stale(_ operation: () throws -> Void, line: Int = #line) throws {
      do {
        try operation()
        throw NSError(domain: "FilesCacheExpectedStaleTicket", code: line)
      } catch SnapshotError.staleRefresh { checks += 1 }
    }

    let home = FilesSnapshot.preview
    let query = FilesSnapshot(
      version: 1, tenant: home.tenant, owner: home.owner, refreshed: home.refreshed,
      query: "synthetic-cache-query-" + suffix, kind: .all, offset: 0,
      source: "graph", more: false, files: [], types: FileKind.documents, showAll: false)
    let foreign = FilesSnapshot(
      version: 1, tenant: home.tenant, owner: "00000000-0000-4000-8000-000000000003",
      refreshed: home.refreshed, query: query.query, kind: .all, offset: 0,
      source: "graph", more: false, files: [], types: FileKind.documents, showAll: false)
    func request(_ snapshot: FilesSnapshot) -> FilesRequest {
      FilesRequest(
        query: snapshot.query, kind: snapshot.kind, offset: 0,
        tenant: snapshot.tenant, owner: snapshot.owner, activity: snapshot.activity,
        people: snapshot.people, types: snapshot.types, showAll: snapshot.showAll)
    }

    // Both namespaces are unique to this run. No production cache is opened.
    let store = try instance()
    try check(try raw.revision() == nil)
    try legacy.write(home, for: legacy.beginRefresh())
    let withoutMigration = FilesStore(
      group: group, keychainGroup: keychainGroup, namespace: namespace)
    try check(try withoutMigration.read() == nil)
    try check(try raw.revision() == nil)
    try check(try store.readHome()?.files == home.files)
    try check(try raw.revision() != nil)
    try check(try raw.read()?.home?.snapshot.files == home.files)
    try legacy.write(query, for: legacy.beginRefresh())
    try check(try instance().read()?.query == "")

    try store.write(query, for: store.beginRefresh())
    try check(try instance().read()?.query == query.query)
    try check(try instance().readHome()?.query == "")
    try check(try instance().readHome()?.files == home.files)
    try check(try instance().read()?.query == query.query)
    try check(try instance().lookup(request: request(home), smart: false)?.files == home.files)
    try check(try raw.read()?.queries.count == 1)
    let encrypted = try Data(contentsOf: raw.fileURL())
    try check(encrypted.starts(with: Data("OCPW1".utf8)))
    try check((try? JSONSerialization.jsonObject(with: encrypted)) == nil)
    try check(encrypted.range(of: Data(query.query.utf8)) == nil)

    let pending = try store.beginRefresh()
    let detail = try store.detailTicket(account: query.accountKey) { $0.query == query.query }
    let expired = home.refreshedDate.addingTimeInterval(FilesCacheRecord.retention + 1)
    try check(try instance().readHome(now: expired) == nil)
    try check(try instance().activateHome(now: expired) == nil)
    try check(try store.isCurrent(pending))
    let activated = try instance().activateHome()
    try check(activated?.files == home.files)
    try check(activated?.refreshed == home.refreshed)
    try check(try !store.isCurrent(pending))
    try check(try !store.isCurrent(detail))
    try stale { try store.write(query, for: pending) }
    try stale { try store.write(query, for: detail) }
    try check(try instance().read()?.query == "")
    try check(try raw.read()?.home?.snapshot.files == home.files)
    try check(try instance().lookup(request: request(query), smart: false)?.files.isEmpty == true)
    try check(
      try instance().activate(request: request(query), smart: false)?.refreshed
        == query.refreshed)
    try stale {
      _ = try store.detailTicket(account: home.accountKey) { $0.query.isEmpty }
    }

    let accountTicket = try store.beginRefresh()
    do {
      try store.write(foreign, for: accountTicket)
      throw NSError(domain: "FilesCacheExpectedAccountChange", code: 1)
    } catch SnapshotError.accountChanged { checks += 1 }
    try check(try instance().read()?.accountKey == home.accountKey)
    try check(try instance().lookup(request: request(foreign), smart: false) == nil)

    let clearedTicket = try store.beginRefresh()
    let capturedSeed = try FilesCacheRecord(home)
    try instance().clear()
    try check(try raw.read() == nil)
    try check(try legacy.read() == nil)
    try check(try instance().readHome() == nil)
    try check(try instance().activateHome() == nil)
    try check(try !store.isCurrent(clearedTicket))
    try stale { try store.write(query, for: clearedTicket) }
    try check(try !raw.seedIfUninitialized(capturedSeed))
    try check(try raw.revision() != nil)
    try legacy.write(home, for: legacy.beginRefresh())
    try check(try instance().read() == nil)

    try store.write(foreign, for: store.beginRefresh())
    try check(try instance().read()?.accountKey == foreign.accountKey)
    try check(try instance().readHome() == nil)
    try check(try instance().activateHome() == nil)
    try check(try instance().read()?.query == foreign.query)
    try check(try instance().lookup(request: request(home), smart: false) == nil)
    try check(try raw.read()?.home == nil)
    try check(try !raw.seedIfUninitialized(capturedSeed))
    try check(try instance().read()?.accountKey == foreign.accountKey)

    // Result expiry hides every row, but the validated account still binds a fresh request.
    try store.clear()
    let expiredDate = Date().addingTimeInterval(-49 * 3600)
    let expiredHome = FilesSnapshot(
      version: 1, tenant: home.tenant, owner: home.owner,
      refreshed: UInt64(expiredDate.timeIntervalSince1970),
      query: "", kind: .all, offset: 0, source: "graph", more: false,
      files: home.files, types: FileKind.documents, showAll: false)
    try raw.write(
      FilesCacheRecord(expiredHome, now: expiredDate), for: raw.beginRefresh())
    try check(try store.read() == nil)
    try check(try store.readHome() == nil)
    let expiredPin = try store.readAccount()
    try check(expiredPin?.accountKey == home.accountKey)
    let expiredRevision = try raw.revision()
    try stale { _ = try store.beginRefresh(account: nil) }
    try check(try raw.revision() == expiredRevision)
    let refresh = try store.beginRefresh(account: expiredPin?.accountKey)
    try store.write(home, for: refresh)
    try check(try store.readHome()?.files == home.files)

    try cleanup()
    cleaned = true
    return checks
  }
}
