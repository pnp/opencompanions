import CryptoKit
import Foundation

struct PersonRecord: Codable, Hashable, Sendable {
  let id: String
  let name: String
  let title: String
  let department: String
  let office: String
  let email: String
  let chatURL: String?
  let mailURL: String?

  var initials: String {
    let parts = name.split(whereSeparator: \.isWhitespace)
    let first = parts.first?.first.map(String.init) ?? "?"
    let last = parts.count > 1 ? parts.last?.first.map(String.init) ?? "" : ""
    return (first + last).uppercased()
  }

  func key(in snapshot: PeopleSnapshot) -> String {
    SHA256.hash(data: Data("\(snapshot.tenant)\0\(snapshot.owner)\0\(id)".utf8))
      .map { String(format: "%02x", $0) }.joined()
  }
}

struct PeopleSnapshot: CachedSnapshot {
  static let cacheNamespace = "people-v1"
  let version: Int
  let tenant: String
  let owner: String
  let refreshed: UInt64
  let people: [PersonRecord]

  var accountKey: String { tenant.lowercased() + "/" + owner.lowercased() }
  var refreshedDate: Date { Date(timeIntervalSince1970: TimeInterval(refreshed)) }
  var isStale: Bool { Date().timeIntervalSince(refreshedDate) > 48 * 60 * 60 }

  func validated(now: Date = Date()) throws -> Self {
    let zero = "00000000-0000-0000-0000-000000000000"
    guard version == 1, UUID(uuidString: tenant) != nil, UUID(uuidString: owner) != nil,
      tenant != zero, owner != zero, refreshed > 0,
      refreshedDate <= now.addingTimeInterval(300), people.count <= 100,
      Set(people.map(\.id)).count == people.count
    else { throw SnapshotError.invalidData }
    let allowed = CharacterSet(
      charactersIn: "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_.=+/:!")
    for person in people {
      guard !person.id.isEmpty, person.id.utf8.count <= 128,
        person.id.unicodeScalars.allSatisfy(allowed.contains),
        !person.name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
        [person.name, person.title, person.department, person.office, person.email]
          .allSatisfy({ $0.utf8.count <= 4096 }),
        [person.chatURL, person.mailURL].compactMap({ $0 }).allSatisfy(Self.isAllowedAction)
      else { throw SnapshotError.invalidData }
    }
    return self
  }

  static func isAllowedAction(_ value: String) -> Bool {
    guard value.utf8.count <= 4096,
      let parts = URLComponents(string: value),
      parts.scheme == "https",
      let host = parts.host?.lowercased(),
      ["teams.microsoft.com", "outlook.office.com", "outlook.office365.com"].contains(host),
      parts.user == nil, parts.password == nil, parts.port == nil || parts.port == 443,
      parts.fragment == nil,
      let query = parts.queryItems, query.count == 1,
      let address = query.first?.value,
      address.split(separator: "@", omittingEmptySubsequences: false).count == 2,
      !address.hasPrefix("@"), !address.hasSuffix("@"),
      address.unicodeScalars.allSatisfy(
        CharacterSet(
          charactersIn: "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789._+-@"
        ).contains
      )
    else { return false }
    if host == "teams.microsoft.com" {
      return parts.path == "/l/chat/0/0" && query.first?.name == "users"
    }
    return parts.path == "/mail/deeplink/compose" && query.first?.name == "to"
  }

  static func decode(_ data: Data) throws -> Self {
    guard data.count <= 262_144 else { throw SnapshotError.invalidData }
    return try JSONDecoder().decode(Self.self, from: data).validated()
  }

  static let preview = PeopleSnapshot(
    version: 1,
    tenant: "00000000-0000-4000-8000-000000000001",
    owner: "00000000-0000-4000-8000-000000000002",
    refreshed: UInt64(Date().timeIntervalSince1970),
    people: [
      PersonRecord(
        id: "example-alex", name: "Alex Morgan", title: "Product designer",
        department: "Design", office: "Oslo", email: "", chatURL: nil, mailURL: nil),
      PersonRecord(
        id: "example-jamie", name: "Jamie Lee", title: "Engineering",
        department: "", office: "", email: "", chatURL: nil, mailURL: nil),
      PersonRecord(
        id: "example-robin", name: "Robin Patel", title: "Program manager",
        department: "", office: "", email: "", chatURL: nil, mailURL: nil),
      PersonRecord(
        id: "example-sam", name: "Sam Rivera", title: "Research",
        department: "", office: "", email: "", chatURL: nil, mailURL: nil),
    ]
  )
}
