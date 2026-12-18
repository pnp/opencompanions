import CryptoKit
import Foundation

enum CalendarEventIssue: Int, Error {
  case identity = 1
  case time, text, attendees, availability, links, joinWindow
}

struct CalendarAttendee: Codable, Hashable, Sendable {
  let id: String
  let name: String
  let address: String
  let response: String
}

struct CalendarEvent: Codable, Identifiable, Hashable, Sendable {
  let id: String
  let uid: String
  let subject: String
  let start: String
  let end: String
  let allDay: Bool
  let cancelled: Bool
  let recurring: Bool
  let location: String
  let availability: String
  let organizer: String
  let organizerAddress: String
  let attendees: [CalendarAttendee]
  let moreAttendees: UInt32
  let joinURL: String?
  let webURL: String?
  let joinAvailableFrom: Int64?

  var title: String { subject.isEmpty ? "Untitled event" : subject }
  var startDate: Date { CalendarDate.parse(start) ?? .distantPast }
  var endDate: Date { CalendarDate.parse(end) ?? .distantPast }
  var availabilityLabel: String {
    switch availability {
    case "free": return "Free"
    case "tentative": return "Tentative"
    case "busy": return "Busy"
    case "oof": return "Out of office"
    case "workingElsewhere": return "Working elsewhere"
    default: return "Availability unknown"
    }
  }

  func interval(zone: TimeZone = .current) -> DateInterval? {
    let begin =
      allDay ? CalendarDate.day(String(start.prefix(10)), zone: zone) : CalendarDate.parse(start)
    let finish =
      allDay ? CalendarDate.day(String(end.prefix(10)), zone: zone) : CalendarDate.parse(end)
    guard let begin, let finish, finish > begin else { return nil }
    return DateInterval(start: begin, end: finish)
  }

  func occurs(on day: Date, zone: TimeZone = .current) -> Bool {
    let start = CalendarDate.calendar(zone).startOfDay(for: day)
    let end = CalendarDate.addingDays(1, to: start, zone: zone)
    guard let interval = interval(zone: zone) else { return false }
    return interval.start < end && interval.end > start
  }

  func canJoin(at date: Date) -> Bool {
    !allDay && !cancelled && CalendarLink.url(joinURL, kind: .join) != nil
      && date < endDate
      && (joinAvailableFrom.map { date.timeIntervalSince1970 >= Double($0) } ?? true)
  }

  func key(account: String) -> String {
    SHA256.hash(data: Data((account + "\0" + id).utf8))
      .map { String(format: "%02x", $0) }.joined()
  }

  func validated() throws -> Self {
    guard !id.isEmpty, id.utf8.count <= 512, uid.utf8.count <= 512
    else { throw CalendarEventIssue.identity }
    guard let startDate = CalendarDate.parse(start), let endDate = CalendarDate.parse(end),
      endDate > startDate, !allDay || String(end.prefix(10)) > String(start.prefix(10))
    else { throw CalendarEventIssue.time }
    guard [subject, location, organizer].allSatisfy({ $0.utf8.count <= 4096 }),
      organizerAddress.utf8.count <= 320
    else { throw CalendarEventIssue.text }
    guard attendees.count <= 50,
      attendees.allSatisfy({
        $0.id.utf8.count <= 512 && $0.name.utf8.count <= 4096 && $0.address.utf8.count <= 320
          && ["none", "notResponded", "organizer", "accepted", "tentativelyAccepted", "declined"]
            .contains($0.response)
      })
    else { throw CalendarEventIssue.attendees }
    guard
      ["free", "tentative", "busy", "oof", "workingElsewhere", "unknown"].contains(availability)
    else { throw CalendarEventIssue.availability }
    guard joinURL == nil || CalendarLink.url(joinURL, kind: .join) != nil,
      webURL == nil || CalendarLink.url(webURL, kind: .outlook) != nil
    else { throw CalendarEventIssue.links }
    guard joinAvailableFrom == nil || Double(joinAvailableFrom!) < endDate.timeIntervalSince1970
    else { throw CalendarEventIssue.joinWindow }
    return self
  }
}

enum CalendarLink {
  enum Kind { case join, outlook }

  static func url(_ value: String?, kind: Kind) -> URL? {
    guard let value, value.utf8.count <= 4096, value.hasPrefix("https://"),
      !value.unicodeScalars.contains(where: {
        CharacterSet.whitespacesAndNewlines.contains($0)
          || CharacterSet.controlCharacters.contains($0) || "\\\"<>".unicodeScalars.contains($0)
      }),
      let parts = URLComponents(string: value), parts.scheme == "https",
      parts.user == nil, parts.password == nil, parts.port == nil || parts.port == 443,
      let host = parts.host?.lowercased()
    else { return nil }
    let allowed =
      kind == .join ? ["teams.microsoft.com"] : ["outlook.office.com", "outlook.office365.com"]
    let authority = value.dropFirst(8).prefix { !"/?#".contains($0) }
    guard allowed.contains(host), !authority.contains(where: { "@%[] ".contains($0) }) else {
      return nil
    }
    let bytes = Array(value.utf8)
    var index = 0
    while index < bytes.count {
      if bytes[index] == 37 {
        guard index + 2 < bytes.count,
          let decoded = UInt8(
            String(decoding: bytes[(index + 1)...(index + 2)], as: UTF8.self), radix: 16),
          decoded >= 32, decoded != 127
        else { return nil }
        index += 2
      }
      index += 1
    }
    return parts.url
  }
}
