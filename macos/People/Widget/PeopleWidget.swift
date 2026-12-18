import AppIntents
import Foundation
import SwiftUI
import WidgetKit

struct PeopleEntry: TimelineEntry {
  let date: Date
  let snapshot: PeopleSnapshot?
  let selectedKey: String?
  var photos: PhotoCache? = nil
  var stale: Bool {
    guard let snapshot else { return false }
    return date.timeIntervalSince(snapshot.refreshedDate) >= 48 * 60 * 60
  }
  var selected: PersonRecord? {
    guard let snapshot else { return nil }
    if let selectedKey {
      return snapshot.people.first { $0.key(in: snapshot) == selectedKey }
    }
    return snapshot.people.first
  }
  var homeURL: URL { URL(string: "opencompanion-people://home")! }
  func url(_ person: PersonRecord) -> URL {
    guard let snapshot else { return homeURL }
    return URL(string: "opencompanion-people://person/" + person.key(in: snapshot))!
  }
}

struct PeopleProvider: AppIntentTimelineProvider {
  func placeholder(in context: Context) -> PeopleEntry {
    PeopleEntry(date: Date(), snapshot: .preview, selectedKey: nil)
  }

  func snapshot(for configuration: PeopleConfiguration, in context: Context) async -> PeopleEntry {
    let snapshot = context.isPreview ? .preview : (try? SharedStore.configured().read())
    let photos = snapshot.flatMap { value in
      context.isPreview
        ? nil : (try? SharedStore.configured().readPhotos(account: value.accountKey))
    }
    return PeopleEntry(
      date: Date(), snapshot: snapshot, selectedKey: configuration.person?.id, photos: photos)
  }

  func timeline(for configuration: PeopleConfiguration, in context: Context) async -> Timeline<
    PeopleEntry
  > {
    let now = Date()
    let snapshot = try? SharedStore.configured().read()
    let photos = snapshot.flatMap {
      try? SharedStore.configured().readPhotos(account: $0.accountKey)
    }
    var dates: Set<Date> = [now]
    if let snapshot {
      let expires = snapshot.refreshedDate.addingTimeInterval(48 * 60 * 60)
      if expires > now {
        dates.insert(expires)
      }
      let current = PeopleEntry(
        date: now, snapshot: snapshot, selectedKey: configuration.person?.id)
      let visible =
        context.family == .systemSmall
        ? current.selected.map { [$0] } ?? []
        : Array(snapshot.people.prefix(context.family == .systemMedium ? 4 : 6))
      for person in visible {
        if let photo = photos?.entries[person.key(in: snapshot)], photo.data != nil {
          let expiry = Date(timeIntervalSince1970: Double(photo.fetched) + 48 * 3600)
          if expiry > now { dates.insert(expiry) }
        }
      }
    }
    let entries = dates.sorted().map {
      PeopleEntry(
        date: $0, snapshot: snapshot, selectedKey: configuration.person?.id, photos: photos)
    }
    return Timeline(entries: entries, policy: .never)
  }
}

struct PeopleWidgetView: View {
  let entry: PeopleEntry
  @Environment(\.widgetFamily) private var family

  var body: some View {
    PeopleWidgetContent(entry: entry, family: family)
      .containerBackground(.fill.tertiary, for: .widget)
  }
}

struct PeopleWidgetContent: View {
  let entry: PeopleEntry
  let family: WidgetFamily

  var body: some View {
    VStack(alignment: .leading, spacing: PeopleStyle.compact) {
      HStack {
        Text("People")
          .font(PeopleStyle.label)
          .foregroundStyle(PeopleStyle.secondaryInk)
        Spacer()
        Image(systemName: "person.2")
          .font(PeopleStyle.caption)
          .foregroundStyle(PeopleStyle.secondaryInk)
          .accessibilityHidden(true)
      }
      if entry.snapshot == nil {
        Spacer(minLength: 0)
        PeopleEmptyState(
          symbol: "person.crop.circle", title: "Open People",
          detail: "Connect with Company Portal.")
        Spacer(minLength: 0)
      } else if family == .systemSmall {
        if let person = entry.selected {
          VStack(alignment: .leading, spacing: PeopleStyle.tight) {
            AvatarView(
              person: person,
              photo: entry.snapshot.flatMap {
                entry.photos?.photo(for: person, in: $0, now: entry.date)
              })
            Text(person.name)
              .font(PeopleStyle.smallName).foregroundStyle(PeopleStyle.ink)
              .lineLimit(2).fixedSize(horizontal: false, vertical: true)
            Text(person.title.isEmpty ? "Open profile" : person.title).font(PeopleStyle.caption)
              .foregroundStyle(PeopleStyle.secondaryInk).lineLimit(1)
          }
          .privacySensitive()
          Spacer(minLength: 0)
        } else {
          Spacer(minLength: 0)
          PeopleEmptyState(
            symbol: "person.crop.circle.badge.questionmark",
            title: entry.selectedKey == nil ? "No people yet" : "Choose a person",
            detail: entry.selectedKey == nil
              ? "Open People to refresh." : "Edit this widget to choose again.")
          Spacer(minLength: 0)
        }
      } else if let snapshot = entry.snapshot {
        if snapshot.people.isEmpty {
          Spacer(minLength: 0)
          PeopleEmptyState(
            symbol: "person.2", title: "No people yet", detail: "Open People to refresh.")
          Spacer(minLength: 0)
        } else if family == .systemMedium {
          LazyVGrid(
            columns: [
              GridItem(.flexible(minimum: 0), alignment: .leading),
              GridItem(.flexible(minimum: 0), alignment: .leading),
            ],
            alignment: .leading, spacing: PeopleStyle.compact
          ) {
            ForEach(Array(snapshot.people.prefix(4)), id: \.id) { person in
              personLink(person, detailed: false)
            }
          }
          Spacer(minLength: 0)
        } else {
          ViewThatFits(in: .vertical) {
            peopleList(snapshot, limit: 6)
            peopleList(snapshot, limit: 4)
            peopleList(snapshot, limit: 2)
          }
          .frame(maxHeight: .infinity, alignment: .top)
        }
      }
      if let snapshot = entry.snapshot {
        PeopleFreshness(date: snapshot.refreshedDate, stale: entry.stale)
      }
    }
    .widgetURL(
      family == .systemSmall ? entry.selected.map(entry.url) ?? entry.homeURL : entry.homeURL)
  }

  private func peopleList(_ snapshot: PeopleSnapshot, limit: Int) -> some View {
    VStack(spacing: PeopleStyle.compact) {
      ForEach(Array(snapshot.people.prefix(limit)), id: \.id) { person in
        personLink(person, detailed: true)
      }
    }
    .fixedSize(horizontal: false, vertical: true)
  }

  private func personLink(_ person: PersonRecord, detailed: Bool) -> some View {
    Link(destination: entry.url(person)) {
      HStack(spacing: PeopleStyle.compact) {
        AvatarView(
          person: person, size: detailed ? PeopleStyle.avatar : PeopleStyle.widgetAvatar,
          photo: entry.snapshot.flatMap {
            entry.photos?.photo(for: person, in: $0, now: entry.date)
          })
        VStack(alignment: .leading, spacing: PeopleStyle.tight) {
          Text(person.name).font(PeopleStyle.widgetName)
            .foregroundStyle(PeopleStyle.ink).lineLimit(detailed ? 1 : 2)
          if detailed {
            let detail = person.title.isEmpty ? person.department : person.title
            if !detail.isEmpty {
              Text(detail).font(PeopleStyle.caption)
                .foregroundStyle(PeopleStyle.secondaryInk).lineLimit(1)
            }
          }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .privacySensitive()
      }
      .frame(maxWidth: .infinity, minHeight: PeopleStyle.rowHeight, alignment: .leading)
      .contentShape(Rectangle())
    }
    .buttonStyle(.plain)
    .accessibilityLabel("Open profile for \(person.name)")
    .privacySensitive()
  }
}

#if !PEOPLE_TESTS
  @main
#endif
struct PeopleWidget: Widget {
  let kind = "OpenCompanionPeople"
  var body: some WidgetConfiguration {
    AppIntentConfiguration(kind: kind, intent: PeopleConfiguration.self, provider: PeopleProvider())
    { entry in
      PeopleWidgetView(entry: entry)
    }
    .configurationDisplayName("People")
    .description("Quick access to your Microsoft 365 people.")
    .supportedFamilies([.systemSmall, .systemMedium, .systemLarge])
  }
}
