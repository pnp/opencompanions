import Foundation

enum CalendarDate {
  static func calendar(_ zone: TimeZone = .current) -> Calendar {
    var value = Calendar(identifier: .gregorian)
    value.timeZone = zone
    value.firstWeekday = 2
    return value
  }

  static func utc(_ date: Date) -> String {
    Date.ISO8601FormatStyle(timeZone: TimeZone(secondsFromGMT: 0)!).format(date)
  }

  static func parse(_ value: String) -> Date? {
    guard value.utf8.count == 20, value.hasSuffix("Z"),
      let date = try? Date.ISO8601FormatStyle().parse(value), utc(date) == value
    else { return nil }
    return date
  }

  static func dayID(_ date: Date, zone: TimeZone = .current) -> String {
    let parts = calendar(zone).dateComponents([.year, .month, .day], from: date)
    return String(format: "%04d-%02d-%02d", parts.year ?? 0, parts.month ?? 0, parts.day ?? 0)
  }

  static func day(_ text: String, zone: TimeZone = .current) -> Date? {
    let pieces = text.split(separator: "-")
    guard text.utf8.count == 10, pieces.count == 3,
      let year = Int(pieces[0]), let month = Int(pieces[1]), let day = Int(pieces[2]),
      (1...9999).contains(year),
      let date = calendar(zone).date(from: DateComponents(year: year, month: month, day: day)),
      dayID(date, zone: zone) == text
    else { return nil }
    return calendar(zone).startOfDay(for: date)
  }

  static func addingDays(_ count: Int, to date: Date, zone: TimeZone = .current) -> Date {
    calendar(zone).date(byAdding: .day, value: count, to: date) ?? date
  }

  static func monday(_ date: Date, zone: TimeZone = .current) -> Date {
    let calendar = calendar(zone)
    let start = calendar.startOfDay(for: date)
    return addingDays(-((calendar.component(.weekday, from: start) + 5) % 7), to: start, zone: zone)
  }

  static func window(_ date: Date, zone: TimeZone = .current) -> (start: Date, end: Date) {
    let start = addingDays(-7, to: monday(date, zone: zone), zone: zone)
    return (start, addingDays(21, to: start, zone: zone))
  }
}
