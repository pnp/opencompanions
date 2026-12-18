import Foundation

enum QueryCacheTests {
  @MainActor static func run() throws -> Int {
    var checks = 0
    func check(_ condition: @autoclosure () throws -> Bool, line: Int = #line) throws {
      guard try condition() else { throw NSError(domain: "FilesQueryCacheCheck", code: line) }
      checks += 1
    }

    let now = Date(timeIntervalSince1970: floor(Date().timeIntervalSince1970))
    let home = sample(now: now)
    var cache = try FilesCacheRecord(home, now: now)
    for index in 0..<8 {
      cache = try cache.inserting(sample(query: "query-\(index)", now: now), now: now)
    }
    try check(cache.home?.snapshot.query == "")
    try check(cache.queries.count == 6)
    try check(cache.queries.first?.snapshot.query == "query-2")
    try check(cache.read(now: now)?.query == "query-7")
    try check(cache.readHome(now: now)?.query == "")
    try check(cache.readHome(now: now)?.files == home.files)
    try check(cache.read(now: now)?.query == "query-7")
    let selectedHome = cache.selectingHome(now: now)!
    try check(selectedHome.read(now: now)?.query == "")
    try check(selectedHome.readHome(now: now)?.refreshed == home.refreshed)
    try check(selectedHome.queries.map(\.snapshot.query) == cache.queries.map(\.snapshot.query))
    try check(cache.lookup(request: request(home), smart: false, now: now)?.query == "")
    let selected = cache.selecting(request: request(home), smart: false, now: now)!
    try check(selected.read(now: now)?.query == "")
    try check(selected.home?.snapshot.refreshed == home.refreshed)
    try check(selected.queries.map(\.snapshot.query) == cache.queries.map(\.snapshot.query))

    let exact = sample(query: "report", now: now)
    let spaced = sample(query: " report ", now: now)
    let smart = sample(query: "report", source: "workiq", now: now)
    cache = try FilesCacheRecord(exact, now: now)
    cache = try cache.inserting(spaced, now: now).inserting(smart, now: now)
    try check(cache.queries.count == 3)
    try check(cache.readHome(now: now) == nil)
    try check(cache.selectingHome(now: now) == nil)
    try check(cache.lookup(request: request(exact), smart: false, now: now)?.source == "graph")
    try check(cache.lookup(request: request(smart), smart: true, now: now)?.source == "workiq")
    try check(cache.lookup(request: request(spaced), smart: false, now: now)?.query == " report ")

    let variants = [
      sample(query: "report", activity: .created, now: now),
      sample(query: "report", people: ["first@example.com"], now: now),
      sample(query: "report", types: [.pdf], now: now),
      sample(query: "report", types: [.pdf, .word], now: now),
      sample(query: "report", types: [.word, .pdf], now: now),
      sample(query: "report", showAll: true, now: now),
      sample(query: "report", kind: .word, now: now),
      sample(query: "report", people: ["first@example.com", "second@example.com"], now: now),
      sample(query: "report", people: ["second@example.com", "first@example.com"], now: now),
    ]
    for variant in variants {
      cache = try FilesCacheRecord(exact, now: now).inserting(variant, now: now)
      try check(cache.queries.count == 2)
      let found = cache.lookup(request: request(variant), smart: false, now: now)
      try check(found.map { FilesCacheKey($0) == FilesCacheKey(variant) } == true)
      try check(cache.lookup(request: request(exact), smart: false, now: now) != nil)
    }
    let page = sample(query: "report", offset: 25, now: now)
    cache = try FilesCacheRecord(exact, now: now).inserting(page, now: now)
    try check(cache.queries.count == 1)
    try check(cache.lookup(request: request(exact), smart: false, now: now)?.offset == 25)

    let empty = sample(query: "empty", files: [], now: now)
    cache = try FilesCacheRecord(home, now: now).inserting(empty, now: now)
    try check(cache.lookup(request: request(empty), smart: false, now: now)?.files.isEmpty == true)
    let staleTime = now.addingTimeInterval(901)
    try check(cache.lookup(request: request(empty), smart: false, now: staleTime) != nil)
    try check(
      cache.selecting(request: request(home), smart: false, now: staleTime)?
        .read(now: staleTime)?.refreshed == home.refreshed)
    let stale = sample(query: "stale", now: now.addingTimeInterval(-901))
    cache = try cache.inserting(stale, now: now)
    try check(cache.lookup(request: request(stale), smart: false, now: now)?.isStale == true)
    cache = try cache.inserting(empty, now: now)
    let lastRetained = now.addingTimeInterval(FilesCacheRecord.retention)
    try check(cache.read(now: lastRetained) != nil)
    let expired = lastRetained.addingTimeInterval(1)
    try check(cache.read(now: expired) == nil)
    try check(cache.lookup(request: request(home), smart: false, now: expired) == nil)
    try check(cache.selecting(request: request(home), smart: false, now: expired) == nil)
    try check(cache.readHome(now: expired) == nil)
    try check(cache.selectingHome(now: expired) == nil)
    cache = try cache.inserting(sample(query: "new", now: expired), now: expired)
    try check(cache.home == nil && cache.queries.count == 1)
    try check((try? FilesCacheRecord(empty, now: expired)) == nil)
    let younger = sample(query: "younger", now: now.addingTimeInterval(100))
    let mixed = try FilesCacheRecord(home, now: now)
      .inserting(younger, now: now.addingTimeInterval(100))
    try check(mixed.read(now: expired)?.query == younger.query)
    try check(mixed.readHome(now: expired) == nil)
    try check(mixed.selectingHome(now: expired) == nil)
    let retained = mixed.selecting(request: request(younger), smart: false, now: expired)
    try check(retained?.home == nil && retained?.queries.count == 1)
    try check(retained?.read(now: expired)?.refreshed == younger.refreshed)

    let bigHome = sample(files: largeFiles(count: 12), now: now)
    cache = try FilesCacheRecord(bigHome, now: now)
    for index in 0..<6 {
      cache = try cache.inserting(
        sample(query: "large-\(index)", files: largeFiles(count: 12), now: now), now: now)
    }
    try check(cache.home != nil)
    try check(cache.queries.count < 6 && cache.queries.count >= 1)
    try check(cache.read(now: now)?.query == "large-5")
    try check(cache.queries.first?.snapshot.query != "large-0")
    let encoded = try JSONEncoder().encode(cache)
    try check(encoded.count <= FilesCacheRecord.maximumBytes)
    try check(encoded.count > FilesSnapshot.maximumBytes)
    let decoded = try FilesCacheRecord.decode(encoded)
    try check(decoded.home?.snapshot.files.count == 12)
    try check(decoded.read(now: now)?.query == "large-5")
    try check((try? FilesSnapshot.decode(encoded)) == nil)
    let oversized = sample(query: "too large", files: largeFiles(count: 14), now: now)
    try check((try? oversized.validated(now: now)) != nil)
    try check((try? cache.inserting(oversized, now: now)) == nil)

    // Each worker page fits its transport bound, but the accumulated entry also needs its key.
    func boundaryFile(_ index: Int, padding: Int) -> FileRecord {
      FileRecord(
        id: "boundary-\(index)", name: "Boundary \(index).pdf", location: "Documents",
        webURL: "https://example.sharepoint.com/boundary-\(index).pdf?probe="
          + String(repeating: "a", count: padding),
        officeURL: nil, officeApp: nil, reason: "", iconAsset: "pdf",
        modified: "2026-01-01T00:00:00Z", modifiedBy: "Fixture", filterType: .pdf)
    }
    let baseFiles = (0..<96).map { boundaryFile($0, padding: 0) }
    let base = sample(query: "boundary", offset: 175, more: true, files: baseFiles, now: now)
    let padding = FilesCacheRecord.maximumEntryBytes - 100 - (try JSONEncoder().encode(base).count)
    let boundaryFiles = (0..<96).map {
      boundaryFile($0, padding: padding / 96 + ($0 < padding % 96 ? 1 : 0))
    }
    let untrimmed = sample(
      query: "boundary", offset: 175, more: true, files: boundaryFiles, now: now)
    try check(try JSONEncoder().encode(untrimmed).count <= FilesCacheRecord.maximumEntryBytes)
    try check(
      try JSONEncoder().encode(FilesCacheEntry(untrimmed)).count
        > FilesCacheRecord.maximumEntryBytes)
    var accumulated: FilesSnapshot?
    var boundaryCache = try FilesCacheRecord(home, now: now)
    for index in 0..<8 {
      let page = sample(
        query: "boundary", offset: index * 25, more: true,
        files: Array(boundaryFiles[(index * 12)..<((index + 1) * 12)]), now: now)
      let encodedPage = try JSONEncoder().encode(page)
      try check(encodedPage.count <= 65_536)
      let pageRequest = FilesRequest(
        query: page.query, kind: page.kind, offset: page.offset,
        tenant: page.tenant, owner: page.owner, types: page.types, showAll: page.showAll)
      let decodedPage = try FilesSnapshot.decodePage(
        encodedPage, request: pageRequest, smart: false)
      accumulated = try accumulated?.appending(decodedPage) ?? decodedPage
      if index < 7 {
        boundaryCache = try boundaryCache.inserting(accumulated!, now: now)
      }
    }
    let bounded = accumulated!
    try check(
      try JSONEncoder().encode(FilesCacheEntry(bounded)).count <= FilesCacheRecord.maximumEntryBytes
    )
    try check(bounded.limited && !bounded.more)
    try check(bounded.files.count == boundaryFiles.count - 1)
    try check(bounded.files == Array(boundaryFiles.dropLast()))
    boundaryCache = try boundaryCache.inserting(bounded, now: now)
    try check(boundaryCache.queries.count == 1)
    try check(boundaryCache.readHome(now: now)?.files == home.files)
    try check(boundaryCache.read(now: now)?.files == bounded.files)
    try check(boundaryCache.read(now: now)?.offset == 175)

    cache = try FilesCacheRecord(home, now: now).inserting(exact, now: now)
    let other = "00000000-0000-4000-8000-000000000003"
    var bound = request(home)
    bound = FilesRequest(
      query: bound.query, kind: bound.kind, offset: 0, tenant: home.tenant, owner: other,
      types: home.types, showAll: home.showAll)
    try check(cache.lookup(request: bound, smart: false, now: now) == nil)
    let ownerOnly = FilesRequest(
      query: "", kind: .all, offset: 0, tenant: nil, owner: other,
      types: home.types, showAll: home.showAll)
    try check(cache.lookup(request: ownerOnly, smart: false, now: now) == nil)
    let tenantOnly = FilesRequest(
      query: "", kind: .all, offset: 0, tenant: other, owner: nil,
      types: home.types, showAll: home.showAll)
    try check(cache.lookup(request: tenantOnly, smart: false, now: now) == nil)
    let correctOwnerOnly = FilesRequest(
      query: "", kind: .all, offset: 0, tenant: nil, owner: home.owner,
      types: home.types, showAll: home.showAll)
    try check(cache.lookup(request: correctOwnerOnly, smart: false, now: now) != nil)
    let otherAccount = sample(query: "foreign", owner: other, now: now)
    do {
      _ = try cache.inserting(otherAccount, now: now)
      throw NSError(domain: "FilesQueryCacheExpectedAccountChange", code: 1)
    } catch SnapshotError.accountChanged { checks += 1 }
    var invalid = cache
    invalid.queries.append(FilesCacheEntry(otherAccount))
    try check((try? invalid.validated(now: now)) == nil)
    invalid = cache
    invalid.queries.append(invalid.queries[0])
    try check((try? invalid.validated(now: now)) == nil)
    invalid = cache
    invalid.current = FilesCacheKey(spaced)
    try check((try? invalid.validated(now: now)) == nil)
    invalid = cache
    invalid.home = FilesCacheEntry(exact)
    try check((try? invalid.validated(now: now)) == nil)
    try check(invalid.readHome(now: now) == nil)
    invalid.home = FilesCacheEntry(sample(owner: other, now: now))
    try check(invalid.readHome(now: now) == nil)
    try check(invalid.selectingHome(now: now) == nil)
    let emptyHome = try FilesCacheRecord(sample(files: [], now: now), now: now)
      .inserting(exact, now: now)
    try check(emptyHome.readHome(now: now)?.files.isEmpty == true)
    try check(emptyHome.selectingHome(now: now)?.read(now: now)?.query == "")

    let data = try JSONEncoder().encode(cache)
    let object = try JSONSerialization.jsonObject(with: data) as! [String: Any]
    var badKey = object
    var queries = object["queries"] as! [[String: Any]]
    var key = queries[0]["key"] as! [String: Any]
    key["query"] = "tampered"
    queries[0]["key"] = key
    badKey["queries"] = queries
    try check(
      (try? FilesCacheRecord.decode(
        JSONSerialization.data(withJSONObject: badKey))) == nil)
    for (field, value) in [
      ("version", 2 as Any), ("owner", other as Any), ("tenant", other as Any),
    ] {
      var altered = object
      altered[field] = value
      try check(
        (try? FilesCacheRecord.decode(
          JSONSerialization.data(withJSONObject: altered))) == nil)
    }
    var future = object
    var futureQueries = object["queries"] as! [[String: Any]]
    var futureSnapshot = futureQueries[0]["snapshot"] as! [String: Any]
    futureSnapshot["refreshed"] = UInt64(now.timeIntervalSince1970 + 600)
    futureQueries[0]["snapshot"] = futureSnapshot
    future["queries"] = futureQueries
    try check(
      (try? FilesCacheRecord.decode(
        JSONSerialization.data(withJSONObject: future))) == nil)
    var tooMany = object
    tooMany["queries"] = Array(repeating: (object["queries"] as! [[String: Any]])[0], count: 7)
    try check(
      (try? FilesCacheRecord.decode(
        JSONSerialization.data(withJSONObject: tooMany))) == nil)
    let padded = data + Data(repeating: 32, count: FilesCacheRecord.maximumBytes)
    try check((try? FilesCacheRecord.decode(padded)) == nil)
    for (namespace, legacy) in [
      ("files-search-v1", "storage-probe-legacy"),
      ("storage-probe-cache", "files-v1"),
      ("storage-probe-same", "storage-probe-same"),
      ("storage-probe-../files-search-v1", "storage-probe-legacy"),
    ] {
      try check(
        (try? FilesStore.storageProbe(
          group: "synthetic", keychainGroup: "synthetic",
          namespace: namespace, legacyNamespace: legacy)) == nil)
    }
    return checks
  }

  private static func sample(
    query: String = "", source: String = "graph", kind: FileKind = .all, offset: Int = 0,
    more: Bool = false, activity: FileActivity = .related, people: [String] = [],
    types: [FileKind] = FileKind.documents, showAll: Bool = false,
    files: [FileRecord] = FilesSnapshot.preview.files,
    owner: String = FilesSnapshot.preview.owner, now: Date
  ) -> FilesSnapshot {
    FilesSnapshot(
      version: 1, tenant: FilesSnapshot.preview.tenant, owner: owner,
      refreshed: UInt64(now.timeIntervalSince1970), query: query, kind: kind,
      offset: offset, source: source, more: more, files: files,
      activity: activity, people: people, types: types, showAll: showAll)
  }

  private static func request(_ snapshot: FilesSnapshot) -> FilesRequest {
    FilesRequest(
      query: snapshot.query, kind: snapshot.kind, offset: 0,
      tenant: snapshot.tenant, owner: snapshot.owner,
      activity: snapshot.activity, people: snapshot.people,
      types: snapshot.types, showAll: snapshot.showAll)
  }

  private static func largeFiles(count: Int) -> [FileRecord] {
    let text = String(repeating: "a", count: 3900)
    return (0..<count).map {
      FileRecord(
        id: "large-\($0)", name: text + ".pdf", location: text,
        webURL: "https://example.sharepoint.com/large-\($0).pdf",
        officeURL: nil, officeApp: nil, reason: text, modified: text, modifiedBy: text)
    }
  }
}
