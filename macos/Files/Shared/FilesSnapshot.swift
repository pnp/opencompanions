import CryptoKit
import Foundation

enum FileKind: String, Codable, CaseIterable, Sendable {
  case all, word, excel, powerpoint, pdf
  static let documents: [Self] = [.word, .excel, .powerpoint, .pdf]
  var title: String {
    switch self {
    case .all: return "All"
    case .word: return "Word"
    case .excel: return "Excel"
    case .powerpoint: return "PowerPoint"
    case .pdf: return "PDF"
    }
  }
  var artworkAsset: String {
    switch self {
    case .all: return "genericfile"
    case .word: return "docx"
    case .excel: return "xlsx"
    case .powerpoint: return "pptx"
    case .pdf: return "pdf"
    }
  }
}

enum OfficeApplication: String, Codable, Sendable {
  case word, excel, powerpoint
  var bundleID: String {
    switch self {
    case .word: return "com.microsoft.Word"
    case .excel: return "com.microsoft.Excel"
    case .powerpoint: return "com.microsoft.Powerpoint"
    }
  }
  var scheme: String { "ms-" + rawValue }
  static func forName(_ name: String) -> Self? {
    switch (name as NSString).pathExtension.lowercased() {
    case "doc", "docx": return .word
    case "xls", "xlsx": return .excel
    case "ppt", "pptx": return .powerpoint
    default: return nil
    }
  }
}

struct FileRecord: Codable, Identifiable, Hashable, Sendable {
  let id: String
  let name: String
  let location: String
  let webURL: String
  let officeURL: String?
  let officeApp: OfficeApplication?
  let reason: String
  var iconAsset: String?
  var modified: String?
  var modifiedBy: String?
  var filterType: FileKind?

  var documentType: FileKind {
    if let filterType { return filterType }
    switch artworkAsset {
    case "docx", "dotx": return .word
    case "xlsx", "xltx": return .excel
    case "pptx", "ppsx", "potx": return .powerpoint
    case "pdf": return .pdf
    default:
      if let office = OfficeApplication.forName(name) {
        return FileKind(rawValue: office.rawValue) ?? .all
      }
      return (name as NSString).pathExtension.lowercased() == "pdf" ? .pdf : .all
    }
  }

  var artworkAsset: String { iconAsset ?? "genericfile" }

  var symbolName: String {
    switch OfficeApplication.forName(name) {
    case .word: return "doc.text"
    case .excel: return "tablecells"
    case .powerpoint: return "rectangle.on.rectangle"
    case nil: return "doc"
    }
  }

  func key(account: String) -> String {
    SHA256.hash(data: Data("\(account)\0\(id)\0\(webURL)".utf8))
      .map { String(format: "%02x", $0) }.joined()
  }

  static func allowedWebURL(_ text: String) -> URL? {
    guard text.utf8.count <= 4096,
      !text.unicodeScalars.contains(where: {
        CharacterSet.controlCharacters.contains($0) || CharacterSet.whitespaces.contains($0)
      }),
      let parts = URLComponents(string: text), parts.scheme == "https",
      parts.user == nil, parts.password == nil, parts.port == nil || parts.port == 443,
      let host = parts.host?.lowercased(), host.isASCII,
      !host.hasSuffix("."), !host.contains(".."),
      (host.hasSuffix(".sharepoint.com") && host.count > ".sharepoint.com".count)
        || ["microsoft.sharepoint-df.com", "microsoft-my.sharepoint-df.com"].contains(host),
      let decoded = text.removingPercentEncoding,
      !decoded.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains)
    else { return nil }
    return parts.url
  }

  var nativeURL: URL? {
    guard let officeApp, let officeURL, Self.allowedWebURL(webURL) != nil,
      OfficeApplication.forName(name) == officeApp,
      let web = URLComponents(string: webURL),
      (web.path as NSString).pathExtension.caseInsensitiveCompare(
        (name as NSString).pathExtension) == .orderedSame,
      OfficeApplication.forName(web.path) == officeApp,
      webURL.isASCII,
      !webURL.contains(where: { "|\"^`{}".contains($0) }),
      !webURL.lowercased().contains("%7c"),
      officeURL == officeApp.scheme + ":ofe|u|" + webURL
    else { return nil }
    return URL(string: officeURL)
  }

  var browserURL: URL? {
    guard let allowed = Self.allowedWebURL(webURL),
      var parts = URLComponents(url: allowed, resolvingAgainstBaseURL: false)
    else { return nil }
    guard OfficeApplication.forName(parts.path) != nil else { return allowed }
    // SharePoint's browser hint avoids handing a direct Office document to a local file handler.
    var query = (parts.percentEncodedQuery ?? "").split(separator: "&").map(String.init)
    query.removeAll {
      let key = $0.split(separator: "=", maxSplits: 1).first.map(String.init) ?? ""
      return ["web", "download"].contains(key.removingPercentEncoding?.lowercased() ?? "")
    }
    query.append("web=1")
    parts.percentEncodedQuery = query.joined(separator: "&")
    return parts.url
  }
}

extension String {
  fileprivate var isASCII: Bool { unicodeScalars.allSatisfy(\.isASCII) }
}

struct FilesSnapshot: CachedSnapshot {
  static let cacheNamespace = "files-v1"
  let version: Int
  let tenant: String
  let owner: String
  let refreshed: UInt64
  let query: String
  let kind: FileKind
  let offset: Int
  let source: String
  let more: Bool
  let files: [FileRecord]
  var activity: FileActivity = .related
  var people: [String] = []
  var limited = false
  var types: [FileKind] = []
  var showAll = true

  var accountKey: String { tenant.lowercased() + "/" + owner.lowercased() }
  var refreshedDate: Date { Date(timeIntervalSince1970: TimeInterval(refreshed)) }
  var isStale: Bool { Date().timeIntervalSince(refreshedDate) >= 900 }
  var isSmart: Bool { source == "workiq" }

  func validated(now: Date = Date()) throws -> Self {
    let zero = "00000000-0000-0000-0000-000000000000"
    guard version == 1, UUID(uuidString: tenant) != nil, UUID(uuidString: owner) != nil,
      tenant != zero, owner != zero, refreshed > 0,
      refreshedDate <= now.addingTimeInterval(300), query.utf8.count <= 2048,
      (0...2000).contains(offset), ["graph", "workiq"].contains(source),
      files.count <= (isSmart ? 8 : 100), Set(files.map(\.id)).count == files.count,
      people.count <= 5, people.allSatisfy(FilePerson.validAddress),
      Set(people.map { $0.lowercased() }).count == people.count,
      types.count <= 4, Set(types).count == types.count, !types.contains(.all),
      showAll || !types.isEmpty || files.isEmpty,
      !isSmart || (offset == 0 && kind == .all && !more && activity == .related && people.isEmpty)
    else { throw SnapshotError.invalidData }
    for file in files {
      guard !file.id.isEmpty, file.id.utf8.count <= 512,
        !file.name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
        [file.id, file.name, file.location, file.reason].allSatisfy({
          $0.utf8.count <= 4096
            && !$0.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains)
        }),
        FileRecord.allowedWebURL(file.webURL) != nil,
        file.iconAsset.map({
          $0.count <= 32 && $0.allSatisfy { $0.isASCII && ($0.isLowercase || $0.isNumber) }
        }) ?? true,
        [file.modified, file.modifiedBy].compactMap({ $0 }).allSatisfy({
          $0.utf8.count <= 4096
            && !$0.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains)
        }),
        (file.officeURL == nil && file.officeApp == nil) || file.nativeURL != nil
      else { throw SnapshotError.invalidData }
    }
    return self
  }

  func matches(_ request: FilesRequest, smart: Bool) -> Bool {
    query == request.query && kind == request.kind && offset == request.offset
      && activity == request.activity && people == request.people
      && types == request.effectiveTypes && showAll == request.effectiveShowAll
      && isSmart == smart
      && (request.tenant == nil
        || (tenant.lowercased() == request.tenant?.lowercased()
          && owner.lowercased() == request.owner?.lowercased()))
  }

  static func decodePage(_ data: Data, request: FilesRequest, smart: Bool) throws -> Self {
    let value = try decode(data)
    guard value.files.count <= (smart ? 8 : 25), value.matches(request, smart: smart) else {
      throw SnapshotError.invalidData
    }
    return value
  }

  func appending(_ page: Self) throws -> Self {
    guard !isSmart, !page.isSmart, accountKey == page.accountKey, query == page.query,
      kind == page.kind, activity == page.activity, people == page.people,
      types == page.types, showAll == page.showAll,
      page.offset == offset + 25, page.files.count <= 25
    else { throw SnapshotError.staleRefresh }
    var merged = files
    var ids = Set(files.map(\.id))
    var urls = Set(files.map(\.webURL))
    for file in page.files where !ids.contains(file.id) && !urls.contains(file.webURL) {
      ids.insert(file.id)
      urls.insert(file.webURL)
      merged.append(file)
    }
    var result = Self(
      version: 1, tenant: tenant, owner: owner, refreshed: page.refreshed,
      query: query, kind: kind, offset: page.offset, source: source,
      more: page.more && merged.count < 100 && merged.count > files.count,
      files: Array(merged.prefix(100)), activity: activity, people: people,
      limited: merged.count > 100
        || (page.more && (merged.count >= 100 || merged.count == files.count)),
      types: types, showAll: showAll)
    while try JSONEncoder().encode(FilesCacheEntry(result)).count
      > FilesCacheRecord.maximumEntryBytes
    {
      merged.removeLast()
      result = Self(
        version: 1, tenant: tenant, owner: owner, refreshed: page.refreshed,
        query: query, kind: kind, offset: page.offset, source: source, more: false,
        files: Array(merged.prefix(100)), activity: activity, people: people, limited: true,
        types: types, showAll: showAll)
    }
    return try result.validated()
  }

  func route(for file: FileRecord) -> URL {
    URL(string: "opencompanion-files://file/" + file.key(account: accountKey))!
  }

  static let preview = FilesSnapshot(
    version: 1, tenant: "00000000-0000-4000-8000-000000000001",
    owner: "00000000-0000-4000-8000-000000000002",
    refreshed: UInt64(Date().timeIntervalSince1970), query: "", kind: .all,
    offset: 0, source: "graph", more: false,
    files: [
      FileRecord(
        id: "fixture-plan", name: "Community garden plan.docx",
        location: "Garden team", webURL: "https://example.sharepoint.com/docs/plan.docx",
        officeURL: "ms-word:ofe|u|https://example.sharepoint.com/docs/plan.docx",
        officeApp: .word, reason: "", iconAsset: "docx"),
      FileRecord(
        id: "fixture-budget", name: "Spring supplies.xlsx",
        location: "OneDrive", webURL: "https://example.sharepoint.com/docs/supplies.xlsx",
        officeURL: "ms-excel:ofe|u|https://example.sharepoint.com/docs/supplies.xlsx",
        officeApp: .excel, reason: "", iconAsset: "xlsx"),
      FileRecord(
        id: "fixture-slides", name: "Volunteer welcome.pptx",
        location: "Garden team", webURL: "https://example.sharepoint.com/docs/welcome.pptx",
        officeURL: "ms-powerpoint:ofe|u|https://example.sharepoint.com/docs/welcome.pptx",
        officeApp: .powerpoint, reason: "", iconAsset: "pptx"),
    ], types: FileKind.documents, showAll: false)
}

struct FilesRequest: Codable, Sendable {
  let query: String
  let kind: FileKind
  let offset: Int
  let tenant: String?
  let owner: String?
  var timeZone = TimeZone.current.identifier
  var utcOffsetMinutes = TimeZone.current.secondsFromGMT() / 60
  var activity: FileActivity = .related
  var people: [String] = []
  var types: [FileKind]?
  var showAll: Bool?
  var effectiveTypes: [FileKind] { types ?? (kind == .all ? [] : [kind]) }
  var effectiveShowAll: Bool { showAll ?? (kind == .all) }

  func encoded() throws -> Data {
    guard query.utf8.count <= 2048, (0...2000).contains(offset),
      (types == nil) == (showAll == nil),
      effectiveTypes.count <= 4, Set(effectiveTypes).count == effectiveTypes.count,
      !effectiveTypes.contains(.all),
      people.count <= 5, people.allSatisfy(FilePerson.validAddress),
      Set(people.map { $0.lowercased() }).count == people.count,
      !query.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains)
    else { throw SnapshotError.invalidData }
    let data = try JSONEncoder().encode(self)
    guard data.count <= 4096 else { throw SnapshotError.invalidData }
    return data
  }

}

extension FilesSnapshot {
  init(from decoder: Decoder) throws {
    let fields = try decoder.container(keyedBy: CodingKeys.self)
    version = try fields.decode(Int.self, forKey: .version)
    tenant = try fields.decode(String.self, forKey: .tenant)
    owner = try fields.decode(String.self, forKey: .owner)
    refreshed = try fields.decode(UInt64.self, forKey: .refreshed)
    query = try fields.decode(String.self, forKey: .query)
    kind = try fields.decode(FileKind.self, forKey: .kind)
    offset = try fields.decode(Int.self, forKey: .offset)
    source = try fields.decode(String.self, forKey: .source)
    more = try fields.decode(Bool.self, forKey: .more)
    files = try fields.decode([FileRecord].self, forKey: .files)
    activity =
      try fields.decodeIfPresent(FileActivity.self, forKey: .activity)
      ?? (source == "graph" && !query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        ? .all : .related)
    people = try fields.decodeIfPresent([String].self, forKey: .people) ?? []
    limited = try fields.decodeIfPresent(Bool.self, forKey: .limited) ?? false
    types =
      try fields.decodeIfPresent([FileKind].self, forKey: .types) ?? (kind == .all ? [] : [kind])
    showAll = try fields.decodeIfPresent(Bool.self, forKey: .showAll) ?? (kind == .all)
  }
}

enum FilesRoute: Equatable {
  case search
  case file(String)
  init?(_ url: URL) {
    guard let parts = URLComponents(url: url, resolvingAgainstBaseURL: false),
      parts.scheme == "opencompanion-files", parts.user == nil, parts.password == nil,
      parts.port == nil, parts.query == nil, parts.fragment == nil
    else { return nil }
    if parts.host == "search", parts.path.isEmpty {
      self = .search
    } else if parts.host == "file", parts.path.count == 65,
      parts.path.first == "/",
      parts.path.dropFirst().allSatisfy({ "0123456789abcdef".contains($0) })
    {
      self = .file(String(parts.path.dropFirst()))
    } else {
      return nil
    }
  }
}
