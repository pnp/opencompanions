import Foundation

enum CalendarLayoutTests {
  static func run() throws -> Int {
    var checks = 0
    func check(_ condition: Bool, line: Int = #line) throws {
      guard condition else { throw NSError(domain: "CalendarLayoutTests", code: line) }
      checks += 1
    }
    let utc = TimeZone(secondsFromGMT: 0)!
    let day = CalendarDate.day("2026-12-02", zone: utc)!
    let crossing = event("crossing", "2026-12-01T23:30:00Z", "2026-12-02T00:30:00Z")
    let short = event("short", "2026-12-02T09:00:00Z", "2026-12-02T09:01:00Z")
    let near = event("near", "2026-12-02T09:02:00Z", "2026-12-02T09:03:00Z")
    let normal = createCalendarDayLayout(events: [near, short, crossing], day: day, zone: utc)
    try check(normal.hours.count == 24)
    try check(normal.events[0].startMinute == 0 && normal.events[0].endMinute == 30)
    try check(normal.events[1].columns == 2 && normal.events[2].columns == 2)
    try check(normal.events[1].column != normal.events[2].column)
    try check(normal.events[1].displayEndMinute - normal.events[1].startMinute >= 36)

    let chain = createCalendarDayLayout(
      events: [
        event("a", "2026-12-02T09:00:00Z", "2026-12-02T11:00:00Z"),
        event("b", "2026-12-02T09:30:00Z", "2026-12-02T10:30:00Z"),
        event("c", "2026-12-02T10:15:00Z", "2026-12-02T12:00:00Z"),
        event("d", "2026-12-02T12:00:00Z", "2026-12-02T13:00:00Z"),
      ], day: day, zone: utc)
    try check(chain.events.prefix(3).allSatisfy { $0.columns == 3 })
    try check(chain.events[3].columns == 1 && chain.events[3].column == 0)
    for (index, left) in chain.events.enumerated() {
      for right in chain.events.dropFirst(index + 1) {
        let overlaps =
          left.startMinute < right.displayEndMinute
          && right.startMinute < left.displayEndMinute
        try check(!overlaps || left.column != right.column)
      }
    }

    let newYork = TimeZone(identifier: "America/New_York")!
    let autumn = CalendarDate.day("2026-11-01", zone: newYork)!
    let repeated = createCalendarDayLayout(
      events: [event("repeated", "2026-11-01T05:30:00Z", "2026-11-01T06:30:00Z")],
      day: autumn, zone: newYork)
    try check(repeated.hours.count == 25 && repeated.minutes == 1500)
    try check(repeated.events[0].startMinute == 90 && repeated.events[0].endMinute == 150)
    let repeatedSeparate = createCalendarDayLayout(
      events: [
        event("first", "2026-11-01T05:00:00Z", "2026-11-01T05:45:00Z"),
        event("second", "2026-11-01T06:00:00Z", "2026-11-01T06:45:00Z"),
      ], day: autumn, zone: newYork)
    try check(repeatedSeparate.events.allSatisfy { $0.columns == 1 })
    try check(
      CalendarStyle.interval(repeatedSeparate.events[0].event, zone: newYork)
        != CalendarStyle.interval(repeatedSeparate.events[1].event, zone: newYork))
    try check(CalendarStyle.interval(repeated.events[0].event, zone: newYork).contains("GMT"))
    let spring = createCalendarDayLayout(
      events: [], day: CalendarDate.day("2026-03-08", zone: newYork)!, zone: newYork)
    try check(spring.hours.count == 23 && spring.minutes == 1380)
    try check(
      !spring.hours.contains { CalendarDate.calendar(newYork).component(.hour, from: $0) == 2 })
    let allDay = event("all-day", "2026-12-02T00:00:00Z", "2026-12-03T00:00:00Z", allDay: true)
    try check(createCalendarDayLayout(events: [allDay], day: day, zone: utc).events.isEmpty)
    try check(CalendarStyle.interval(allDay, zone: utc) == "All day")
    let now = CalendarDate.parse("2026-12-02T13:20:00Z")!
    try check(CalendarStyle.initialHour(day: day, now: now, zone: utc, hours: normal.hours) == 13)
    try check(
      CalendarStyle.initialHour(
        day: day, now: now.addingTimeInterval(86_400), zone: utc,
        hours: normal.hours) == 8)
    try check(
      CalendarStyle.initialHour(
        day: autumn, now: now, zone: newYork,
        hours: repeated.hours) == 9)
    try check(
      CalendarStyle.initialHour(
        day: spring.start, now: now, zone: newYork,
        hours: spring.hours) == 7)
    let renamed = event(short.id, short.start, short.end, title: "A renamed event")
    try check(CalendarStyle.paletteIndex(short) == CalendarStyle.paletteIndex(renamed))
    try check(
      CalendarStyle.secondary(
        event("cancelled", short.start, short.end, cancelled: true)
      ).contains("Cancelled"))
    return checks
  }

  static func event(
    _ id: String, _ start: String, _ end: String, allDay: Bool = false,
    title: String = "Garden planning", location: String = "Garden room",
    cancelled: Bool = false, recurring: Bool = false, availability: String = "busy",
    organizer: String = "Avery Fernsby", attendeeName: String = "Briar Quillon"
  ) -> CalendarEvent {
    CalendarEvent(
      id: id, uid: id, subject: title, start: start, end: end, allDay: allDay,
      cancelled: cancelled, recurring: recurring, location: location, availability: availability,
      organizer: organizer, organizerAddress: "avery@example.invalid",
      attendees: [
        CalendarAttendee(
          id: "briar", name: attendeeName, address: "briar@example.invalid", response: "accepted"
        ),
        CalendarAttendee(
          id: "cedar", name: "Cedar Ollowell", address: "cedar@example.invalid",
          response: "tentativelyAccepted"),
      ], moreAttendees: 2,
      joinURL: "https://teams.microsoft.com/l/meetup-join/synthetic",
      webURL: "https://outlook.office.com/calendar/item/synthetic",
      joinAvailableFrom: Int64((CalendarDate.parse(start)?.timeIntervalSince1970 ?? 0) - 900))
  }
}
