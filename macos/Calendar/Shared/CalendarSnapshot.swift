import Foundation

struct CalendarRequest: Codable, Sendable {
  let start: String
  let end: String
  let timeZone: String
  var query: String = ""
  var tenant: String?
  var owner: String?

  var accountKey: String? {
    guard let tenant, let owner else { return nil }
    return tenant.lowercased() + "/" + owner.lowercased()
  }

  func encoded() throws -> Data {
    guard let begin = CalendarDate.parse(start), let finish = CalendarDate.parse(end),
      finish > begin, finish.timeIntervalSince(begin) <= 32 * 86400,
      timeZone.utf8.count <= 128, TimeZone(identifier: timeZone) != nil,
      query.isEmpty,
      (tenant == nil && owner == nil) || (Self.validID(tenant) && Self.validID(owner))
    else { throw SnapshotError.invalidData }
    let data = try JSONEncoder().encode(self)
    guard data.count <= 4096 else { throw SnapshotError.invalidData }
    return data
  }

  static func validID(_ value: String?) -> Bool {
    guard let value, let id = UUID(uuidString: value) else { return false }
    return id != UUID(uuid: (0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0))
  }
}

struct CalendarSnapshot: CachedSnapshot {
  static let cacheNamespace = "calendar-v1"
  static let maximumBytes = 2 * 1024 * 1024
  let version: Int
  let tenant: String
  let owner: String
  let refreshed: UInt64
  let start: String
  let end: String
  let timeZone: String
  let query: String
  let partial: Bool
  let events: [CalendarEvent]

  var accountKey: String { tenant.lowercased() + "/" + owner.lowercased() }
  var refreshedDate: Date { Date(timeIntervalSince1970: Double(refreshed)) }

  func isFresh(now: Date = Date()) -> Bool {
    let age = now.timeIntervalSince(refreshedDate)
    return age >= 0 && age < 300
  }

  func covers(_ day: Date, zone: TimeZone = .current) -> Bool {
    guard query.isEmpty, timeZone == zone.identifier,
      let begin = CalendarDate.parse(start), let finish = CalendarDate.parse(end)
    else { return false }
    let startOfDay = CalendarDate.calendar(zone).startOfDay(for: day)
    return startOfDay >= begin && CalendarDate.addingDays(1, to: startOfDay, zone: zone) <= finish
  }

  func validated(now: Date = Date()) throws -> Self {
    guard query.isEmpty else { throw SnapshotError.invalidData }
    return try validateReply(now: now)
  }

  private func validateReply(now: Date) throws -> Self {
    guard version == 1, CalendarRequest.validID(tenant), CalendarRequest.validID(owner),
      refreshed > 0, refreshedDate <= now.addingTimeInterval(300),
      query.isEmpty, events.count <= 1000, Set(events.map(\.id)).count == events.count
    else { throw SnapshotError.invalidData }
    _ = try CalendarRequest(
      start: start, end: end, timeZone: timeZone, query: query, tenant: tenant, owner: owner
    ).encoded()
    for event in events { _ = try event.validated() }
    return self
  }

  static func decodeReply(_ data: Data, request: CalendarRequest, now: Date = Date()) throws -> Self
  {
    guard data.count <= maximumBytes else { throw SnapshotError.invalidData }
    let value = try JSONDecoder().decode(Self.self, from: data).validateReply(now: now)
    guard request.tenant.map({ $0.caseInsensitiveCompare(value.tenant) == .orderedSame }) ?? true,
      request.owner.map({ $0.caseInsensitiveCompare(value.owner) == .orderedSame }) ?? true
    else { throw SnapshotError.accountChanged }
    guard value.start == request.start, value.end == request.end,
      value.timeZone == request.timeZone, value.query == request.query
    else { throw SnapshotError.invalidData }
    return value
  }
}

typealias CalendarStore = SnapshotStore<CalendarSnapshot>

enum CalendarViewMode: String, CaseIterable {
  case day = "Day"
  case agenda = "Agenda"
}

enum CalendarAction { case join, copyLink, outlook, emailOrganizer }

enum CalendarRoute: Equatable {
  case home
  case event(String)

  init?(_ url: URL) {
    guard let parts = URLComponents(url: url, resolvingAgainstBaseURL: false),
      parts.scheme == "opencompanion-calendar", parts.user == nil, parts.password == nil,
      parts.port == nil, parts.query == nil, parts.fragment == nil
    else { return nil }
    if parts.host == "home", parts.path.isEmpty || parts.path == "/" {
      self = .home
      return
    }
    let key = String(parts.path.dropFirst())
    guard parts.host == "event", parts.path.hasPrefix("/"), key.count == 64,
      key.utf8.allSatisfy({ (48...57).contains($0) || (97...102).contains($0) })
    else { return nil }
    self = .event(key)
  }

  static func url(event: CalendarEvent, account: String) -> URL {
    URL(string: "opencompanion-calendar://event/" + event.key(account: account))!
  }
}
