import AppIntents
import Foundation

struct WidgetPerson: AppEntity {
  static var typeDisplayRepresentation = TypeDisplayRepresentation(name: "Person")
  static var defaultQuery = PeopleQuery()
  let id: String
  let name: String
  var displayRepresentation: DisplayRepresentation { DisplayRepresentation(title: "\(name)") }
}

struct PeopleQuery: EntityQuery {
  func entities(for identifiers: [String]) async throws -> [WidgetPerson] {
    try records().filter { identifiers.contains($0.id) }
  }

  func suggestedEntities() async throws -> [WidgetPerson] { try records() }

  private func records() throws -> [WidgetPerson] {
    guard let snapshot = try SharedStore.configured().read() else { return [] }
    return snapshot.people.map { WidgetPerson(id: $0.key(in: snapshot), name: $0.name) }
  }
}

struct PeopleConfiguration: WidgetConfigurationIntent {
  static var title: LocalizedStringResource = "People"
  static var description = IntentDescription("Choose a person for the small widget.")
  @Parameter(title: "Person") var person: WidgetPerson?
}
