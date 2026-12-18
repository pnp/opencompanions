import SwiftUI
import WidgetKit

struct CalendarEntry: TimelineEntry {
  let date: Date
  let snapshot: CalendarSnapshot?

  var timeZone: TimeZone {
    snapshot.flatMap { TimeZone(identifier: $0.timeZone) } ?? .current
  }

  var events: [CalendarEvent] {
    guard let snapshot else { return [] }
    let zone = timeZone
    return snapshot.events.compactMap { event -> (CalendarEvent, DateInterval)? in
      guard !event.cancelled, let interval = event.interval(zone: zone), interval.end > date else {
        return nil
      }
      return (event, interval)
    }.sorted { left, right in
      let leftCurrent = !left.0.allDay && left.1.start <= date
      let rightCurrent = !right.0.allDay && right.1.start <= date
      if leftCurrent != rightCurrent { return leftCurrent }
      return left.1.start == right.1.start ? left.0.id < right.0.id : left.1.start < right.1.start
    }.map(\.0)
  }
}

enum CalendarWidgetSchedule {
  static func dates(now: Date, snapshot: CalendarSnapshot?) -> [Date] {
    guard let snapshot else { return [now] }
    let zone = TimeZone(identifier: snapshot.timeZone) ?? .current
    let horizon = now.addingTimeInterval(24 * 3600)
    var boundaries = snapshot.events.flatMap { event -> [Date] in
      guard let interval = event.interval(zone: zone) else { return [] }
      return [interval.start, interval.end]
    }
    boundaries.append(snapshot.refreshedDate.addingTimeInterval(300))
    let midnight = CalendarDate.addingDays(
      1, to: CalendarDate.calendar(zone).startOfDay(for: now), zone: zone)
    boundaries.append(midnight)
    var dates = [now]
    for boundary in boundaries.filter({ $0 > now && $0 <= horizon }).sorted() {
      // WidgetKit may deliver entries late. Never promise an exact meeting transition.
      let next = max(boundary, dates.last!.addingTimeInterval(300))
      guard next <= horizon else { break }
      if boundary <= dates.last! { continue }
      dates.append(next)
      if dates.count == 24 { break }
    }
    return dates
  }

  static func reload(now: Date, dates: [Date]) -> Date {
    max(now.addingTimeInterval(900), min(dates.last ?? now, now.addingTimeInterval(3600)))
  }
}

struct CalendarProvider: TimelineProvider {
  func placeholder(in context: Context) -> CalendarEntry {
    CalendarEntry(date: CalendarSnapshot.previewDate, snapshot: .preview)
  }

  func getSnapshot(in context: Context, completion: @escaping (CalendarEntry) -> Void) {
    completion(
      context.isPreview
        ? placeholder(in: context)
        : CalendarEntry(date: Date(), snapshot: try? CalendarStore.configured().read()))
  }

  func getTimeline(in context: Context, completion: @escaping (Timeline<CalendarEntry>) -> Void) {
    let now = Date()
    let snapshot = try? CalendarStore.configured().read()
    let dates = CalendarWidgetSchedule.dates(now: now, snapshot: snapshot)
    completion(
      Timeline(
        entries: dates.map { CalendarEntry(date: $0, snapshot: snapshot) },
        policy: .after(CalendarWidgetSchedule.reload(now: now, dates: dates))))
  }
}

struct CalendarWidgetContent: View {
  let entry: CalendarEntry
  let family: WidgetFamily
  private let home = URL(string: "opencompanion-calendar://home")!

  var body: some View {
    let events = entry.events
    let first =
      family == .systemSmall ? (events.first { !$0.allDay } ?? events.first) : events.first
    VStack(alignment: .leading, spacing: CompanionStyle.compact) {
      HStack {
        Text("Calendar").font(CompanionStyle.label)
        Spacer()
        Image(systemName: "calendar").accessibilityHidden(true)
      }
      .foregroundStyle(CompanionStyle.secondaryInk)
      if let snapshot = entry.snapshot, let first {
        if family == .systemSmall {
          Spacer(minLength: 0)
          event(first, compact: false)
          Spacer(minLength: 0)
        } else {
          ForEach(Array(events.prefix(family == .systemLarge ? 5 : 2))) { item in
            Link(destination: CalendarRoute.url(event: item, account: snapshot.accountKey)) {
              event(item, compact: family == .systemMedium)
            }
            if family == .systemLarge { Divider() }
          }
          Spacer(minLength: 0)
        }
        state(snapshot)
      } else {
        Spacer(minLength: 0)
        Text(entry.snapshot == nil ? "Your calendar, close at hand" : "No upcoming events")
          .font(CompanionStyle.smallName)
        Text(entry.snapshot == nil ? "Open Calendar to connect." : "Open Calendar to refresh.")
          .font(CompanionStyle.caption).foregroundStyle(CompanionStyle.secondaryInk)
        Spacer(minLength: 0)
      }
    }
    .widgetURL(
      family == .systemSmall
        ? entry.snapshot.flatMap { snapshot in
          first.map { CalendarRoute.url(event: $0, account: snapshot.accountKey) }
        } ?? home
        : home)
  }

  private func event(_ event: CalendarEvent, compact: Bool) -> some View {
    let interval = event.interval(zone: entry.timeZone)
    let current =
      !event.allDay && (interval?.start ?? .distantFuture) <= entry.date
      && (interval?.end ?? .distantPast) > entry.date
    return VStack(alignment: .leading, spacing: CompanionStyle.tight) {
      if family == .systemSmall {
        Text(current ? "Now" : "Next event").font(CompanionStyle.label)
          .foregroundStyle(CompanionStyle.secondaryInk)
      }
      Text(event.title).font(CompanionStyle.widgetName)
        .foregroundStyle(CompanionStyle.ink).lineLimit(family == .systemSmall ? 2 : 1)
      Text(CalendarStyle.interval(event, zone: entry.timeZone, includeDate: true))
        .font(CompanionStyle.caption).foregroundStyle(CompanionStyle.secondaryInk)
        .lineLimit(compact ? 1 : 2)
      if family == .systemLarge && !event.location.isEmpty {
        Text(event.location).font(CompanionStyle.caption)
          .foregroundStyle(CompanionStyle.secondaryInk).lineLimit(1)
      }
    }
    .frame(maxWidth: .infinity, alignment: .leading)
    .privacySensitive()
    .accessibilityElement(children: .combine)
  }

  private func state(_ snapshot: CalendarSnapshot) -> some View {
    Text(
      snapshot.partial
        ? "Some events may be missing"
        : snapshot.isFresh(now: entry.date) ? "Saved calendar" : "Saved events. Open to refresh."
    )
    .font(CompanionStyle.caption).foregroundStyle(CompanionStyle.secondaryInk)
    .lineLimit(2)
  }
}

struct CalendarWidget: Widget {
  var body: some WidgetConfiguration {
    StaticConfiguration(kind: "OpenCompanionCalendar", provider: CalendarProvider()) { entry in
      CalendarWidgetView(entry: entry)
    }
    .configurationDisplayName("Calendar")
    .description("See saved meetings and your agenda. Updates follow system scheduling.")
    .supportedFamilies([.systemSmall, .systemMedium, .systemLarge])
  }
}

struct CalendarWidgetView: View {
  let entry: CalendarEntry
  @Environment(\.widgetFamily) private var family

  var body: some View {
    CalendarWidgetContent(entry: entry, family: family)
      .containerBackground(.fill.tertiary, for: .widget)
  }
}

#if !CALENDAR_TESTS
  @main
  struct CalendarWidgetBundle: WidgetBundle {
    var body: some Widget { CalendarWidget() }
  }
#endif
