import SwiftUI
import WidgetKit

struct FilesEntry: TimelineEntry {
  let date: Date
  let snapshot: FilesSnapshot?
}

struct FilesProvider: TimelineProvider {
  func placeholder(in context: Context) -> FilesEntry {
    FilesEntry(date: Date(), snapshot: .preview)
  }
  func getSnapshot(in context: Context, completion: @escaping (FilesEntry) -> Void) {
    completion(
      FilesEntry(
        date: Date(),
        snapshot: context.isPreview ? .preview : try? FilesStore.configured().readHome()))
  }
  func getTimeline(in context: Context, completion: @escaping (Timeline<FilesEntry>) -> Void) {
    let now = Date()
    let snapshot = try? FilesStore.configured().readHome()
    var entries = [FilesEntry(date: now, snapshot: snapshot)]
    if let snapshot {
      let expiry = snapshot.refreshedDate.addingTimeInterval(900)
      if expiry > now { entries.append(FilesEntry(date: expiry, snapshot: snapshot)) }
    }
    // Reload cached state periodically to observe account/cache clears without networking.
    completion(Timeline(entries: entries, policy: .after(now.addingTimeInterval(900))))
  }
}

struct FilesWidgetContent: View {
  let entry: FilesEntry
  let family: WidgetFamily
  private let searchURL = URL(string: "opencompanion-files://search")!

  var body: some View {
    VStack(
      alignment: .leading,
      spacing: family == .systemMedium ? CompanionStyle.tight : CompanionStyle.compact
    ) {
      HStack {
        Text("Files").font(CompanionStyle.label)
        Spacer()
        Image(systemName: "doc.on.doc").accessibilityHidden(true)
      }
      .foregroundStyle(CompanionStyle.secondaryInk)
      if let snapshot = entry.snapshot, !snapshot.files.isEmpty {
        if family == .systemSmall, let file = snapshot.files.first {
          Spacer(minLength: 0)
          FileArtwork(asset: file.artworkAsset, size: 36, allowNetwork: false)
            .accessibilityHidden(true)
          Text(file.name).font(CompanionStyle.widgetName).lineLimit(3).privacySensitive()
          Text("Open Files").font(CompanionStyle.caption)
            .foregroundStyle(CompanionStyle.secondaryInk)
          Spacer(minLength: 0)
        } else {
          ForEach(Array(snapshot.files.prefix(family == .systemLarge ? 6 : 3))) { file in
            Link(destination: snapshot.route(for: file)) {
              HStack(spacing: CompanionStyle.compact) {
                FileArtwork(
                  asset: file.artworkAsset,
                  size: family == .systemMedium ? 20 : 24, allowNetwork: false
                )
                .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: CompanionStyle.tight) {
                  Text(file.name).font(CompanionStyle.widgetName).lineLimit(1)
                    .foregroundStyle(CompanionStyle.ink)
                  if family == .systemLarge, !file.location.isEmpty {
                    Text(file.location).font(CompanionStyle.caption).lineLimit(1)
                      .foregroundStyle(CompanionStyle.secondaryInk)
                  }
                }.privacySensitive()
                Spacer(minLength: 0)
              }
            }
            .accessibilityLabel("Open \(file.name)")
          }
          Spacer(minLength: 0)
          Link(destination: searchURL) {
            Label("Search files", systemImage: "magnifyingglass").font(CompanionStyle.detail)
          }
        }
        if family != .systemSmall && entry.date.timeIntervalSince(snapshot.refreshedDate) < 900 {
          Text(
            snapshot.isSmart
              ? "Work IQ results" : snapshot.query.isEmpty ? "Cached files" : "Last search"
          )
          .font(CompanionStyle.caption).foregroundStyle(CompanionStyle.secondaryInk)
        }
        if entry.date.timeIntervalSince(snapshot.refreshedDate) >= 900 {
          Text("Cached. Open Files to refresh.").font(CompanionStyle.caption)
            .foregroundStyle(CompanionStyle.secondaryInk)
        }
      } else {
        Spacer(minLength: 0)
        Text("Find your work files").font(CompanionStyle.smallName)
        if family != .systemSmall {
          Text("Open Files to connect and search.").font(CompanionStyle.detail)
            .foregroundStyle(CompanionStyle.secondaryInk)
          Link("Search files", destination: searchURL).font(CompanionStyle.detail)
        }
        Spacer(minLength: 0)
      }
    }
    .widgetURL(
      family == .systemSmall
        ? entry.snapshot.flatMap { snapshot in snapshot.files.first.map(snapshot.route) }
          ?? searchURL
        : searchURL)
  }

}

struct FilesWidget: Widget {
  var body: some WidgetConfiguration {
    StaticConfiguration(kind: "OpenCompanionFiles", provider: FilesProvider()) { entry in
      FilesWidgetView(entry: entry)
    }
    .configurationDisplayName("Files")
    .description("Find and open your Microsoft 365 work files.")
    .supportedFamilies([.systemSmall, .systemMedium, .systemLarge])
  }
}

struct FilesWidgetView: View {
  let entry: FilesEntry
  @Environment(\.widgetFamily) private var family
  var body: some View {
    FilesWidgetContent(entry: entry, family: family)
      .containerBackground(.fill.tertiary, for: .widget)
  }
}

#if !FILES_TESTS
  @main
  struct FilesWidgetBundle: WidgetBundle {
    var body: some Widget { FilesWidget() }
  }
#endif
