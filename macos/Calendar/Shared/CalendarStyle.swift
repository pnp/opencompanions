import SwiftUI

// Native app-screen roles. Calendar keeps the shared system palette and SF typography.
enum CalendarStyle {
  static let pane = Color(nsColor: .controlBackgroundColor)
  static let windowSurface = adaptive(light: (0.95, 0.95, 0.96), dark: (0.16, 0.16, 0.17))
  static let selectedInk = Color.white
  static let currentTime = Color(nsColor: .systemRed)
  static let personAvatar: CGFloat = 32
  static let dayDiameter: CGFloat = 32
  static let eventTitle = CompanionStyle.widgetName
  static let eventDetail = CompanionStyle.caption
  // Local identity colours are visual aids, not Microsoft 365 categories.
  static let eventPalette: [(surface: Color, stripe: Color)] = [
    (adaptive(light: (0.86, 0.93, 0.99), dark: (0.16, 0.25, 0.34)), Color(nsColor: .systemBlue)),
    (adaptive(light: (0.98, 0.88, 0.93), dark: (0.34, 0.20, 0.27)), Color(nsColor: .systemPink)),
    (adaptive(light: (0.92, 0.88, 0.98), dark: (0.27, 0.21, 0.35)), Color(nsColor: .systemPurple)),
  ]
  static let timelineHour: CGFloat = 72
  static let minimumEventHeight: CGFloat = 44
  static let timeGutter: CGFloat = 68
  static let minimumColumn: CGFloat = 112
  static func paletteIndex(_ event: CalendarEvent) -> Int {
    let identity = event.uid.isEmpty ? event.id : event.uid
    let hash = identity.utf8.reduce(UInt64(14_695_981_039_346_656_037)) {
      ($0 ^ UInt64($1)) &* 1_099_511_628_211
    }
    return Int(hash % UInt64(eventPalette.count))
  }

  static func eventSurface(_ event: CalendarEvent) -> Color {
    eventPalette[paletteIndex(event)].surface
  }

  static func eventStripe(_ event: CalendarEvent) -> Color {
    eventPalette[paletteIndex(event)].stripe
  }

  static func secondary(_ event: CalendarEvent) -> String {
    (event.cancelled ? ["Cancelled", event.location] : [event.location, event.availabilityLabel])
      .filter { !$0.isEmpty }.joined(separator: ", ")
  }

  static func initialHour(day: Date, now: Date, zone: TimeZone, hours: [Date]) -> Int {
    if CalendarDate.calendar(zone).isDate(day, inSameDayAs: now), let start = hours.first {
      return max(0, Int(now.addingTimeInterval(-15 * 60).timeIntervalSince(start) / 3600))
    }
    return hours.firstIndex { CalendarDate.calendar(zone).component(.hour, from: $0) == 8 } ?? 0
  }

  private static func adaptive(
    light: (CGFloat, CGFloat, CGFloat), dark: (CGFloat, CGFloat, CGFloat)
  ) -> Color {
    Color(
      nsColor: NSColor(name: nil) { appearance in
        let value = appearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua ? dark : light
        return NSColor(srgbRed: value.0, green: value.1, blue: value.2, alpha: 1)
      })
  }

  static func date(_ date: Date, zone: TimeZone, template: String = "EEE d MMM") -> String {
    let formatter = DateFormatter()
    formatter.calendar = CalendarDate.calendar(zone)
    formatter.timeZone = zone
    formatter.setLocalizedDateFormatFromTemplate(template)
    return formatter.string(from: date)
  }

  static func time(_ date: Date, zone: TimeZone, offset: Bool = false) -> String {
    let formatter = DateFormatter()
    formatter.calendar = CalendarDate.calendar(zone)
    formatter.timeZone = zone
    formatter.dateFormat = offset ? "HH:mm ZZZZ" : "HH:mm"
    return formatter.string(from: date)
  }

  static func hourLabels(_ hours: [Date], zone: TimeZone) -> [String] {
    let formatter = DateFormatter()
    formatter.calendar = CalendarDate.calendar(zone)
    formatter.timeZone = zone
    formatter.dateFormat = "HH:mm"
    let labels = hours.map(formatter.string)
    let counts = Dictionary(grouping: labels, by: { $0 }).mapValues(\.count)
    return zip(hours, labels).map { hour, label in
      guard (counts[label] ?? 0) > 1 else { return label }
      let offset = zone.secondsFromGMT(for: hour) / 60
      let sign = offset < 0 ? "−" : "+"
      return "\(label)\nGMT\(sign)\(abs(offset) / 60):\(String(format: "%02d", abs(offset) % 60))"
    }
  }

  static func interval(_ event: CalendarEvent, zone: TimeZone, includeDate: Bool = false) -> String
  {
    guard let interval = event.interval(zone: zone) else { return "Time unavailable" }
    let calendar = CalendarDate.calendar(zone)
    if event.allDay {
      let last = CalendarDate.addingDays(-1, to: interval.end, zone: zone)
      if calendar.isDate(interval.start, inSameDayAs: last) {
        return includeDate ? "\(date(interval.start, zone: zone)), all day" : "All day"
      }
      return "\(date(interval.start, zone: zone)) – \(date(last, zone: zone)), all day"
    }
    let crossesDay = !calendar.isDate(interval.start, inSameDayAs: interval.end)
    let changesOffset =
      zone.secondsFromGMT(for: interval.start) != zone.secondsFromGMT(for: interval.end)
      || changesOffset(on: interval.start, zone: zone)
      || changesOffset(on: interval.end, zone: zone)
    let start = time(interval.start, zone: zone, offset: changesOffset)
    let end = time(interval.end, zone: zone, offset: changesOffset)
    if crossesDay {
      return
        "\(date(interval.start, zone: zone)), \(start) – \(date(interval.end, zone: zone)), \(end)"
    }
    return (includeDate ? "\(date(interval.start, zone: zone)), " : "") + "\(start) – \(end)"
  }

  static func summary(_ event: CalendarEvent, zone: TimeZone) -> String {
    [
      event.title, interval(event, zone: zone, includeDate: true), event.location,
      event.availabilityLabel, event.cancelled ? "Cancelled" : "",
      event.recurring ? "Recurring event" : "",
    ].filter { !$0.isEmpty }.joined(separator: ", ")
  }

  private static func changesOffset(on date: Date, zone: TimeZone) -> Bool {
    let start = CalendarDate.calendar(zone).startOfDay(for: date)
    let end = CalendarDate.addingDays(1, to: start, zone: zone).addingTimeInterval(-1)
    return zone.secondsFromGMT(for: start) != zone.secondsFromGMT(for: end)
  }
}
