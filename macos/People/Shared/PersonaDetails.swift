import Foundation

enum PersonaSection: String, CaseIterable, Codable, Sendable {
  case overview, organization, files, photo
  static let tabs: [Self] = [.overview, .organization, .files]

  var title: String {
    switch self {
    case .overview: return "Overview"
    case .organization: return "Organization"
    case .files: return "Files"
    case .photo: return "Photo"
    }
  }
}

enum DetailStatus: String, Codable, Sendable {
  case ready, signInRequired, permissionRequired, notFound, throttled, failed

  var message: String {
    switch self {
    case .ready: return ""
    case .signInRequired: return "Sign in through Company Portal, then try again."
    case .permissionRequired: return "Your account needs permission to read these details."
    case .notFound: return "No matching directory profile was found."
    case .throttled: return "Microsoft 365 is busy. Wait before trying again."
    case .failed: return "These details could not be loaded. Try again."
    }
  }
}

struct PersonaRequest: Codable, Sendable {
  let tenant: String
  let owner: String
  let personID: String
  let address: String
  let directoryID: String?

  init(
    snapshot: PeopleSnapshot, person: PersonRecord, section: PersonaSection = .organization,
    directoryID: String? = nil
  ) throws {
    _ = try snapshot.validated()
    let trustedDirectoryID = section == .organization || section == .photo ? directoryID : nil
    if let trustedDirectoryID {
      guard trustedDirectoryID == person.id, Self.isDirectoryID(trustedDirectoryID) else {
        throw SnapshotError.invalidData
      }
    }
    guard person.email.utf8.count <= 320,
      trustedDirectoryID != nil
        || PeopleSnapshot.isAllowedAction(
          "https://teams.microsoft.com/l/chat/0/0?users=" + person.email)
    else { throw SnapshotError.invalidData }
    tenant = snapshot.tenant
    owner = snapshot.owner
    personID = person.id
    address = person.email
    self.directoryID = trustedDirectoryID
  }

  static func isDirectoryID(_ value: String) -> Bool {
    UUID(uuidString: value) != nil && value != "00000000-0000-0000-0000-000000000000"
  }
}

struct OrganizationDetails: Codable, Sendable {
  let managerStatus: DetailStatus
  let manager: PersonRecord?
  let reportsStatus: DetailStatus
  let reports: [PersonRecord]
  let more: Bool
}

struct RelatedFile: Codable, Identifiable, Sendable {
  let id: String
  let name: String
  let location: String
  let url: String?
  var iconAsset: String? = nil

  static func isAllowedURL(_ value: String) -> Bool {
    guard value.utf8.count <= 4096, value.hasPrefix("https://"),
      !value.unicodeScalars.contains(where: {
        CharacterSet.whitespacesAndNewlines.contains($0)
          || CharacterSet.controlCharacters.contains($0)
          || "\\\"<>".unicodeScalars.contains($0)
      }),
      let parts = URLComponents(string: value),
      parts.scheme == "https", parts.user == nil, parts.password == nil,
      parts.port == nil || parts.port == 443,
      let host = parts.host?.lowercased()
    else { return false }
    let authority = value.dropFirst(8).prefix { !"/?#".contains($0) }
    guard !authority.contains(where: { "@%[] ".contains($0) }) else { return false }
    if ["microsoft.sharepoint-df.com", "microsoft-my.sharepoint-df.com"].contains(host) {
      return true
    }
    guard host.hasSuffix(".sharepoint.com") else { return false }
    let label = host.dropLast(".sharepoint.com".count)
    return !label.isEmpty && label.count <= 63 && !label.hasPrefix("-") && !label.hasSuffix("-")
      && !label.hasPrefix("xn--")
      && label.utf8.allSatisfy {
        (65...90).contains($0) || (97...122).contains($0) || (48...57).contains($0) || $0 == 45
      }
  }
}

struct FileDetails: Codable, Sendable {
  let items: [RelatedFile]
  let more: Bool
}

struct PersonaReply: Codable, Sendable {
  let version: Int
  let tenant: String
  let owner: String
  let personID: String
  let address: String
  let section: PersonaSection
  let refreshed: UInt64
  let status: DetailStatus
  let organization: OrganizationDetails?
  let files: FileDetails?
  var photo: PhotoDetails? = nil

  func validated(for request: PersonaRequest, section expectedSection: PersonaSection) throws
    -> Self
  {
    guard version == 1, section == expectedSection, section != .overview,
      tenant.caseInsensitiveCompare(request.tenant) == .orderedSame,
      owner.caseInsensitiveCompare(request.owner) == .orderedSame,
      personID == request.personID, address == request.address
    else { throw SnapshotError.invalidData }
    var people: [PersonRecord] = []
    if status == .ready {
      switch section {
      case .organization:
        guard let organization, files == nil, photo == nil, organization.reports.count <= 20,
          Set(organization.reports.map(\.id)).count == organization.reports.count,
          organization.managerStatus == .ready || organization.manager == nil,
          organization.reportsStatus == .ready
            || (organization.reports.isEmpty && !organization.more)
        else { throw SnapshotError.invalidData }
        people = organization.reports
        if let manager = organization.manager {
          // A directory can expose the same member in both relationships.
          people.removeAll { $0.id == manager.id }
          people.append(manager)
        }
        guard people.allSatisfy({ PersonaRequest.isDirectoryID($0.id) }) else {
          throw SnapshotError.invalidData
        }
      case .files:
        guard organization == nil, photo == nil, let files, files.items.count <= 8,
          Set(files.items.map(\.id)).count == files.items.count,
          files.items.allSatisfy({
            !$0.id.isEmpty && $0.id.utf8.count <= 4096 && !$0.name.isEmpty
              && $0.name.utf8.count <= 4096 && $0.location.utf8.count <= 4096
              && ($0.url == nil || RelatedFile.isAllowedURL($0.url!))
          })
        else { throw SnapshotError.invalidData }
      case .photo:
        guard organization == nil, files == nil, let photo else { throw SnapshotError.invalidData }
        _ = try photo.decoded()
      case .overview: throw SnapshotError.invalidData
      }
    } else if organization != nil || files != nil || photo != nil {
      throw SnapshotError.invalidData
    }
    _ = try PeopleSnapshot(
      version: 1, tenant: tenant, owner: owner, refreshed: refreshed, people: people
    ).validated()
    return self
  }
}
