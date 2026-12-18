import AppKit
import Foundation

@main
enum CalendarValidation {
  @MainActor static func main() throws {
    _ = NSApplication.shared
    NSApp.setActivationPolicy(.prohibited)
    var checks = 0
    func check(_ condition: @autoclosure () throws -> Bool, line: Int = #line) throws {
      guard try condition() else { throw NSError(domain: "CalendarValidation", code: line) }
      checks += 1
    }
    let zone = TimeZone(identifier: "Europe/Oslo")!
    for (day, duration) in [("2026-03-29", 23.0 * 3600), ("2026-10-25", 25.0 * 3600)] {
      let start = CalendarDate.day(day, zone: zone)!
      let end = CalendarDate.addingDays(1, to: start, zone: zone)
      try check(end.timeIntervalSince(start) == duration)
      let window = CalendarDate.window(start, zone: zone)
      try check(
        CalendarDate.calendar(zone).dateComponents([.day], from: window.start, to: window.end).day
          == 21)
      try check(CalendarDate.calendar(zone).component(.weekday, from: window.start) == 2)
    }
    try check(CalendarDate.day("2026-02-30", zone: zone) == nil)
    try check(CalendarDate.parse("2026-12-02T09:30:00+00:00") == nil)
    let allDay = CalendarFixtures.event(
      start: "2026-03-29T00:00:00Z", end: "2026-03-30T00:00:00Z", allDay: true)
    try check(allDay.interval(zone: zone)?.duration == 23 * 3600)
    try check(allDay.occurs(on: CalendarDate.day("2026-03-29", zone: zone)!, zone: zone))
    try check(!allDay.occurs(on: CalendarDate.day("2026-03-30", zone: zone)!, zone: zone))
    let repeated = CalendarFixtures.event(
      start: "2026-10-25T00:30:00Z", end: "2026-10-25T01:30:00Z")
    try check(repeated.interval(zone: zone)?.duration == 3600)
    try check(repeated.occurs(on: CalendarDate.day("2026-10-25", zone: zone)!, zone: zone))
    let midnight = CalendarFixtures.event(
      start: "2026-12-01T22:30:00Z", end: "2026-12-01T23:00:00Z")
    try check(!midnight.occurs(on: CalendarDate.day("2026-12-02", zone: zone)!, zone: zone))
    let joinFrom = Int64(CalendarDate.parse("2026-12-02T09:45:00Z")!.timeIntervalSince1970)
    let meeting = CalendarFixtures.event(
      start: "2026-12-02T10:00:00Z", end: "2026-12-02T11:00:00Z", joinFrom: joinFrom)
    try check(!meeting.canJoin(at: CalendarDate.parse("2026-12-02T09:44:59Z")!))
    try check(meeting.canJoin(at: CalendarDate.parse("2026-12-02T09:45:00Z")!))
    try check(!meeting.canJoin(at: meeting.endDate))
    try check(!allDay.canJoin(at: allDay.startDate))
    try check(
      !CalendarFixtures.event(
        start: meeting.start, end: meeting.end, cancelled: true
      ).canJoin(at: meeting.startDate))
    for bad in [
      "http://teams.microsoft.com/l/meetup-join/test",
      "https://teams.microsoft.com.evil.example/test",
      "https://user@teams.microsoft.com/test", "https://teams.microsoft.com:8080/test",
      "https://teams.microsoft.com./test", "https://teams.microsoft.com/%0a",
      "https://teams.microsoft.com/%xx", "file:///tmp/test",
    ] { try check(CalendarLink.url(bad, kind: .join) == nil) }
    let fixture = try CalendarSnapshot.preview.validated(now: CalendarSnapshot.previewDate)
    let url = CalendarRoute.url(event: fixture.events[0], account: fixture.accountKey)
    try check(CalendarRoute(url) == .event(fixture.events[0].key(account: fixture.accountKey)))
    try check(CalendarRoute(URL(string: url.absoluteString + "?url=https://evil.example")!) == nil)
    try check(
      fixture.events[0].key(account: "other") != fixture.events[0].key(account: fixture.accountKey))
    try check((try? CalendarFixtures.snapshot(query: "garden").validated()) == nil)

    let path = URL(fileURLWithPath: "fixtures/macos-calendar-wire.json")
    let wire = try Data(contentsOf: path)
    let request = CalendarRequest(
      start: "2026-12-02T00:00:00Z", end: "2026-12-03T00:00:00Z", timeZone: "Europe/Oslo")
    let decoded = try CalendarSnapshot.decodeReply(
      wire, request: request, now: CalendarSnapshot.previewDate)
    try check(decoded.events.count == 2 && decoded.events.contains(where: \.allDay))
    try check(decoded.events.contains { $0.recurring && !$0.attendees.isEmpty })
    var wrong = request
    wrong.tenant = fixture.tenant
    wrong.owner = "00000000-0000-4000-8000-000000000003"
    do {
      _ = try CalendarSnapshot.decodeReply(wire, request: wrong, now: CalendarSnapshot.previewDate)
      throw SnapshotError.invalidData
    } catch SnapshotError.accountChanged { checks += 1 }
    var oversized = request
    oversized.query = "unsupported search"
    try check((try? oversized.encoded()) == nil)
    let diagnostic = try JSONDecoder().decode(
      WorkerFailure.self,
      from: Data(
        "{\"stage\":\"native_broker\",\"code\":-51410,\"aadsts\":65002,\"context\":\"synthetic-private-token person@example.invalid\"}"
          .utf8))
    try check(diagnostic.aadsts == 65002 && diagnostic.message.contains("not preauthorized"))
    try check(
      !diagnostic.message.contains("synthetic-private") && !diagnostic.message.contains("@"))
    try check(!WorkerFailure(stage: .broker, code: -51410).message.contains("65002"))
    for bad in ["-1", "9999", "1000000000", "\"65002\""] {
      try check(
        (try? JSONDecoder().decode(
          WorkerFailure.self,
          from: Data("{\"stage\":\"native_broker\",\"code\":-51410,\"aadsts\":\(bad)}".utf8)))
          == nil)
    }
    let bytes = Data(repeating: 65, count: 262_145)
    var frame = Data("OCPS01\r\n".utf8)
    var length = UInt32(bytes.count).littleEndian
    withUnsafeBytes(of: &length) { frame.append(contentsOf: $0) }
    frame.append(bytes)
    try check((try? WorkerRequest.frameBody(frame)) == nil)
    try check(
      try WorkerRequest.frameBody(frame, maximumBytes: CalendarSnapshot.maximumBytes) == bytes)
    try check((try? WorkerRequest.frameBody(frame, maximumBytes: 3_000_000)) == nil)
    for stage in [
      "calendar_request", "calendar_owner_mismatch", "calendar_response", "calendar_next_link",
      "calendar_page_limit", "calendar_event_limit", "calendar_reply_limit",
    ] {
      let failure = try JSONDecoder().decode(
        WorkerFailure.self, from: Data("{\"stage\":\"\(stage)\",\"code\":0}".utf8))
      try check(failure.stage.exitCode == 2)
      try check(failure.ownerChanged == (stage == "calendar_owner_mismatch"))
    }
    checks += try CalendarModelTests.run()
    checks += try CalendarLayoutTests.run()
    if CommandLine.arguments.count > 1 {
      checks += try CalendarRenderTests.run(
        directory: URL(fileURLWithPath: CommandLine.arguments[1]))
    }
    print("{\"calendar_validation\":\"passed\",\"checks\":\(checks)}")
  }
}
