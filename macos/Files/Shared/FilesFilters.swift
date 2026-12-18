import Foundation

enum FileActivity: String, Codable, CaseIterable, Sendable {
  case related, created, edited, shared, all
  var title: String {
    switch self {
    case .related: return "Related files"
    case .created: return "Created"
    case .edited: return "Modified"
    case .shared: return "Shared"
    case .all: return "All files"
    }
  }
}

struct FilePerson: Codable, Identifiable, Hashable, Sendable {
  let id: String
  let name: String
  let email: String

  var initials: String {
    name.split(whereSeparator: \.isWhitespace).prefix(2).compactMap(\.first)
      .map(String.init).joined().uppercased()
  }

  static func validAddress(_ value: String) -> Bool {
    let parts = value.split(separator: "@", omittingEmptySubsequences: false)
    let allowed = CharacterSet(
      charactersIn:
        "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789@._%+-")
    return value.utf8.count <= 254 && parts.count == 2 && !parts[0].isEmpty
      && parts[1].contains(".") && !parts[1].hasPrefix(".") && !parts[1].hasSuffix(".")
      && value.unicodeScalars.allSatisfy(allowed.contains)
  }
}

struct FilesPeopleReply: Decodable, Sendable {
  let tenant: String
  let owner: String
  let people: [FilePerson]
  var query: String?

  static func decode(_ data: Data, account: String, query: String? = nil) throws -> [FilePerson] {
    guard data.count <= 262_144 else { throw SnapshotError.invalidData }
    let reply = try JSONDecoder().decode(Self.self, from: data)
    guard UUID(uuidString: reply.tenant) != nil, UUID(uuidString: reply.owner) != nil,
      reply.tenant.lowercased() + "/" + reply.owner.lowercased() == account
    else { throw SnapshotError.accountChanged }
    guard reply.people.count <= 100, query == nil || reply.query == query else {
      throw SnapshotError.invalidData
    }
    var addresses: Set<String> = []
    var identifiers: Set<String> = []
    return reply.people.filter {
      !$0.id.isEmpty && $0.id.utf8.count <= 128
        && !$0.name.isEmpty && $0.name.utf8.count <= 4096
        && !$0.name.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains)
        && FilePerson.validAddress($0.email)
        && addresses.insert($0.email.lowercased()).inserted
        && identifiers.insert($0.id).inserted
    }
  }

}

struct FilesPeopleRequest: Encodable, Sendable {
  let query: String
  let tenant: String
  let owner: String
}
