import Foundation

extension CalendarSnapshot {
  static let previewDate = CalendarDate.parse("2026-12-02T09:30:00Z")!
  static let preview: Self = {
    let range = CalendarDate.window(previewDate, zone: TimeZone(identifier: "Europe/Oslo")!)
    return Self(
      version: 1, tenant: "00000000-0000-4000-8000-000000000001",
      owner: "00000000-0000-4000-8000-000000000002",
      refreshed: UInt64(previewDate.timeIntervalSince1970),
      start: CalendarDate.utc(range.start), end: CalendarDate.utc(range.end),
      timeZone: "Europe/Oslo", query: "", partial: false,
      events: [
        sample(
          id: "garden-week", title: "Community garden week",
          start: "2026-12-02T00:00:00Z", end: "2026-12-03T00:00:00Z",
          allDay: true, location: "Community garden", availability: "workingElsewhere"),
        sample(
          id: "garden-plan", title: "Plan the spring garden",
          start: "2026-12-02T08:00:00Z", end: "2026-12-02T09:00:00Z"),
        sample(
          id: "seed-library", title: "Seed library handover",
          start: "2026-12-02T09:00:00Z", end: "2026-12-02T10:00:00Z", meeting: true),
        sample(
          id: "volunteer-briefing", title: "Volunteer briefing",
          start: "2026-12-02T09:30:00Z", end: "2026-12-02T10:15:00Z",
          meeting: true, location: "Greenhouse", availability: "tentative"),
        sample(
          id: "irrigation", title: "Review the irrigation plan",
          start: "2026-12-02T15:00:00Z", end: "2026-12-02T16:00:00Z"),
        sample(
          id: "open-day", title: "Prepare the weekend open day",
          start: "2026-12-02T16:30:00Z", end: "2026-12-02T17:00:00Z"),
        sample(
          id: "tomorrow", title: "Check the winter seedlings",
          start: "2026-12-03T08:00:00Z", end: "2026-12-03T09:00:00Z"),
      ])
  }()

  private static func sample(
    id: String, title: String, start: String, end: String, allDay: Bool = false,
    meeting: Bool = false, location: String = "Garden room", availability: String = "busy"
  ) -> CalendarEvent {
    CalendarEvent(
      id: id, uid: "fixture-" + id, subject: title, start: start, end: end,
      allDay: allDay, cancelled: false, recurring: meeting, location: location,
      availability: availability, organizer: "Alex Morgan",
      organizerAddress: "alex@example.invalid",
      attendees: [
        CalendarAttendee(
          id: "alex", name: "Alex Morgan", address: "alex@example.invalid", response: "organizer"),
        CalendarAttendee(
          id: "jamie", name: "Jamie Lee", address: "jamie@example.invalid", response: "accepted"),
        CalendarAttendee(
          id: "robin", name: "Robin Patel", address: "robin@example.invalid",
          response: "tentativelyAccepted"),
      ], moreAttendees: 0,
      joinURL: meeting ? "https://teams.microsoft.com/l/meetup-join/synthetic-\(id)" : nil,
      webURL: "https://outlook.office.com/calendar/item/synthetic-\(id)",
      joinAvailableFrom: nil)
  }
}
