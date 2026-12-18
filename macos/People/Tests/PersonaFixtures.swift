import Foundation

enum PersonaFixtures {
  static let person = PersonRecord(
    id: "sample-person", name: "Alex Morgan", title: "Product designer",
    department: "Design", office: "Oslo", email: "alex@example.invalid",
    chatURL: nil, mailURL: nil)
  static let manager = PersonRecord(
    id: "00000000-0000-4000-8000-000000000011", name: "Jamie Lee", title: "Design director",
    department: "", office: "", email: "jamie@example.invalid", chatURL: nil, mailURL: nil)
  static let report = PersonRecord(
    id: "00000000-0000-4000-8000-000000000012", name: "Robin Patel", title: "Designer",
    department: "", office: "", email: "robin@example.invalid", chatURL: nil, mailURL: nil)
  static let snapshot = PeopleSnapshot(
    version: 1, tenant: PeopleSnapshot.preview.tenant, owner: PeopleSnapshot.preview.owner,
    refreshed: PeopleSnapshot.preview.refreshed, people: [person])
  static let file = RelatedFile(
    id: "sample-file", name: "Project notes.docx", location: "Design",
    url: "https://example.sharepoint.com/sites/design/Project%20notes.docx")
  static let otherFiles = [
    RelatedFile(
      id: "sample-slides", name: "Design review.pptx", location: "Design",
      url: "https://example.sharepoint.com/sites/design/Review.pptx"),
    RelatedFile(
      id: "sample-sheet", name: "Project plan.xlsx", location: "Design",
      url: "https://example.sharepoint.com/sites/design/Plan.xlsx"),
  ]

  static func reply(
    _ section: PersonaSection, status: DetailStatus = .ready,
    managerStatus: DetailStatus = .ready, empty: Bool = false
  ) -> PersonaReply {
    PersonaReply(
      version: 1, tenant: snapshot.tenant, owner: snapshot.owner, personID: person.id,
      address: person.email, section: section, refreshed: snapshot.refreshed, status: status,
      organization: section == .organization && status == .ready
        ? OrganizationDetails(
          managerStatus: managerStatus, manager: managerStatus == .ready && !empty ? manager : nil,
          reportsStatus: .ready, reports: empty ? [] : [report], more: false) : nil,
      files: section == .files && status == .ready
        ? FileDetails(items: empty ? [] : [file] + otherFiles, more: false) : nil)
  }
}
