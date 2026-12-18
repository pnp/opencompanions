import AppKit
import SwiftUI
import Vision
import WidgetKit

enum CalendarRenderTests {
  @MainActor static func run(directory: URL) throws -> Int {
    _ = NSApplication.shared
    NSApp.setActivationPolicy(.prohibited)
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    let now = CalendarDate.parse("2026-12-02T12:50:00Z")!
    let zone = TimeZone(secondsFromGMT: 0)!
    let weekday = CalendarStyle.date(now, zone: zone, template: "EEEE")
    let month = CalendarStyle.date(now, zone: zone, template: "MMMM")
    let nextWeekday = CalendarStyle.date(
      CalendarDate.addingDays(1, to: now, zone: zone), zone: zone, template: "EEEE")
    let snapshot = fixture(now: now)
    var checks = 0
    func check(_ condition: Bool, line: Int = #line) throws {
      guard condition else { throw NSError(domain: "CalendarRenderTests", code: line) }
      checks += 1
    }
    let dates = CalendarWidgetSchedule.dates(now: now, snapshot: snapshot)
    try check(dates.count <= 24 && dates.first == now)
    try check(zip(dates, dates.dropFirst()).allSatisfy { $1.timeIntervalSince($0) >= 300 })
    try check(CalendarWidgetSchedule.reload(now: now, dates: dates).timeIntervalSince(now) >= 900)
    for (name, scheme) in [("light", ColorScheme.light), ("dark", .dark)] {
      let circleURL = directory.appendingPathComponent("\(name)-day-selection.png")
      try render(
        HStack(spacing: 0) {
          CalendarDayCircle(number: 2, selected: true, today: false).frame(width: 40, height: 48)
          CalendarDayCircle(number: 3, selected: false, today: true).frame(width: 40, height: 48)
        },
        size: CGSize(width: 80, height: 48), scheme: scheme, to: circleURL)
      let circle = NSBitmapImageRep(data: try Data(contentsOf: circleURL))!
      func pixel(_ x: Int, _ y: Int) -> NSColor {
        circle.colorAt(x: x * circle.pixelsWide / 80, y: y * circle.pixelsHigh / 48)!
          .usingColorSpace(.deviceRGB)!
      }
      func difference(_ first: NSColor, _ second: NSColor) -> CGFloat {
        abs(first.redComponent - second.redComponent)
          + abs(first.greenComponent - second.greenComponent)
          + abs(first.blueComponent - second.blueComponent)
      }
      try check(difference(pixel(6, 24), pixel(46, 24)) > 0.3)
      try check(difference(pixel(5, 9), pixel(45, 9)) < 0.1)
      let model = model(snapshot: snapshot, now: now, zone: zone)
      defer { model.shutdown() }
      func host(_ state: String, size: CGSize = CGSize(width: 470, height: 650)) throws -> String {
        let url = directory.appendingPathComponent("\(name)-\(state).png")
        try render(
          CalendarView(model: model, dismiss: {}, quit: {}), size: size, scheme: scheme, to: url)
        return try text(url)
      }
      let day = try host("day")
      try check(day.contains("Calendar") && day.contains("Volunteer briefing"))
      try check(!day.contains("Search") && day.contains("Join next:"))
      try check(day.contains(weekday) && day.contains(month))
      try check(day.contains("Updated") && !day.contains("Calendar up to date"))
      model.now = CalendarDate.parse("2026-12-02T13:15:00Z")!
      _ = try host("now-behind-event")
      let timeline = NSBitmapImageRep(
        data: try Data(contentsOf: directory.appendingPathComponent("\(name)-now-behind-event.png"))
      )!
      var gutterRed = 0
      var eventRed = 0
      for y in 0..<timeline.pixelsHigh {
        for x in stride(from: 0, to: timeline.pixelsWide, by: 2) {
          let color = timeline.colorAt(x: x, y: y)!.usingColorSpace(.deviceRGB)!
          if color.redComponent > 0.8 && color.greenComponent < 0.55 && color.blueComponent < 0.55 {
            if x < timeline.pixelsWide / 5 { gutterRed += 1 }
            if x > timeline.pixelsWide * 2 / 5 && x < timeline.pixelsWide * 4 / 5 { eventRed += 1 }
          }
        }
      }
      try check(gutterRed > 4 && eventRed == 0)
      model.now = now
      model.viewMode = .agenda
      let agenda = try host("agenda")
      try check(agenda.contains("Community garden week") && agenda.contains("Volunteer briefing"))
      try check(agenda.contains("Agenda"))
      try check(!agenda.contains("No events") && !agenda.contains(nextWeekday))
      model.selectedEvent = snapshot.events[1]
      let details = try host("details")
      try check(details.contains("is the organizer") && details.contains("Avery Fernsby"))
      try check(!details.contains("Community garden week"))
      try check(details.contains(weekday) && details.contains("Today"))
      try check(details.contains("Join") && details.contains("Open"))
      try check(!details.contains("Back to calendar") && !details.contains("@example.invalid"))
      let minimumDetails = try host("minimum-details", size: CGSize(width: 420, height: 500))
      try check(minimumDetails.contains("is the organizer") && minimumDetails.contains("Attendees"))
      try check(minimumDetails.contains("Join") && minimumDetails.contains("Open"))
      model.selectedEvent = CalendarLayoutTests.event(
        "cancelled", "2026-12-02T13:00:00Z", "2026-12-02T14:00:00Z",
        title: "Cancelled garden check", cancelled: true, recurring: true)
      let cancelled = try host("cancelled-details")
      try check(cancelled.contains("Recurring event") && cancelled.contains("Cancelled"))
      try check(cancelled.components(separatedBy: "Join").count == 2)
      model.selectedEvent = nil
      model.viewMode = .day
      model.busy = true
      let refresh = try host("refreshing")
      try check(refresh.contains("Volunteer briefing") && !refresh.contains("Loading calendar"))
      model.busy = false
      model.message = "Offline. Showing saved events."
      try check(try host("offline").contains("Showing saved events"))
      model.snapshot = nil
      model.message = "Offline. No saved events are available."
      let error = try host("error")
      try check(
        error.contains("No saved events are available") && error.contains("Try again")
          && !error.contains("Showing saved events"))
      model.message = WorkerFailure(stage: .broker, code: -51410, aadsts: 65002).message
      model.registrationRequired = true
      let registration = try host("registration-required")
      try check(
        registration.contains("not preauthorized") && registration.contains("approved registration")
      )
      try check(!registration.contains("Company Portal sign-in failed"))
      model.message = nil
      model.registrationRequired = false
      model.busy = true
      let loading = try host("loading")
      try check(loading.contains("Loading calendar") && !loading.contains("No events"))
      model.busy = false
      model.snapshot = fixture(now: now, events: [])
      try check(try host("empty").contains("No events"))
      model.snapshot = snapshot
      let minimum = try host("minimum-window", size: CGSize(width: 420, height: 500))
      try check(minimum.contains("Join next: Volunteer briefing") && !minimum.contains("Search"))
      model.selectedDay = CalendarDate.addingDays(-1, to: now, zone: zone)
      try check(try host("browsing-yesterday").contains("Join next: Volunteer briefing"))
      model.selectedDay = now
      model.now = CalendarDate.parse("2026-12-02T16:30:00Z")!
      try check(try host("late-next").contains("Join next: Review"))
      model.now = CalendarDate.parse("2026-12-02T18:00:00Z")!
      try check(try !host("no-next").contains("Join next:"))
      model.now = now
      model.snapshot = fixture(now: now, partial: true)
      try check(try host("partial").contains("Some events may be missing"))
      model.snapshot = snapshot
      let contrastURL = directory.appendingPathComponent("\(name)-high-contrast.png")
      try render(
        CalendarView(model: model, dismiss: {}, quit: {}),
        size: CGSize(width: 470, height: 650), scheme: scheme, contrast: true, to: contrastURL)
      try check(try text(contrastURL).contains("Calendar"))
      for (sizeName, family, size) in [
        ("small", WidgetFamily.systemSmall, CGSize(width: 170, height: 170)),
        ("medium", .systemMedium, CGSize(width: 364, height: 170)),
        ("large", .systemLarge, CGSize(width: 364, height: 382)),
      ] {
        let entry = CalendarEntry(date: now, snapshot: snapshot)
        let view = CalendarWidgetContent(entry: entry, family: family).padding(CompanionStyle.inset)
        let url = directory.appendingPathComponent("\(name)-widget-\(sizeName).png")
        try render(view, size: size, scheme: scheme, to: url)
        let rendered = try text(url)
        try check(rendered.contains("Calendar") && rendered.contains("Volunteer briefing"))
        let privacy = directory.appendingPathComponent("\(name)-widget-\(sizeName)-privacy.png")
        try render(view.redacted(reason: .privacy), size: size, scheme: scheme, to: privacy)
        try check(try !text(privacy).contains("Volunteer briefing"))
      }
      for (state, saved, expected) in [
        ("empty", fixture(now: now, events: []), "No upcoming events"),
        ("stale", fixture(now: now.addingTimeInterval(-3600)), "Open to refresh"),
      ] {
        let url = directory.appendingPathComponent("\(name)-widget-\(state).png")
        try render(
          CalendarWidgetContent(
            entry: CalendarEntry(date: now, snapshot: saved), family: .systemMedium
          )
          .padding(CompanionStyle.inset),
          size: CGSize(width: 364, height: 170), scheme: scheme, to: url)
        try check(try text(url).contains(expected))
      }
      let overlap = [
        CalendarLayoutTests.event(
          "overlap-a", "2026-12-02T13:00:00Z", "2026-12-02T14:00:00Z", title: "Seed sorting"),
        CalendarLayoutTests.event(
          "overlap-b", "2026-12-02T13:15:00Z", "2026-12-02T14:15:00Z", title: "Planting plan"),
        CalendarLayoutTests.event(
          "overlap-c", "2026-12-02T13:30:00Z", "2026-12-02T13:31:00Z", title: "Quick check"),
      ]
      model.snapshot = fixture(now: now, events: overlap)
      let overlaps = try host("overlaps")
      try check(overlaps.contains("Seed sorting") && overlaps.contains("Planting plan"))
      model.selectedDay = CalendarDate.addingDays(1, to: now, zone: zone)
      model.snapshot = fixture(
        now: now,
        events: [
          CalendarLayoutTests.event(
            "midnight", "2026-12-03T00:00:00Z", "2026-12-03T00:30:00Z", title: "Night watering"),
          CalendarLayoutTests.event(
            "morning", "2026-12-03T09:00:00Z", "2026-12-03T10:00:00Z", title: "Morning planning"),
        ])
      let business = try host("business-hours")
      try check(business.contains("08:00") && business.contains("Morning planning"))
      try check(!business.contains("Night watering") && !business.contains("Join next:"))
      model.selectedDay = now
      model.viewMode = .agenda
      model.snapshot = fixture(
        now: now,
        events: [
          CalendarLayoutTests.event(
            "cancelled-status", "2026-12-02T13:00:00Z", "2026-12-02T14:00:00Z",
            title: "Garden review", cancelled: true),
          CalendarLayoutTests.event(
            "tentative-status", "2026-12-02T14:00:00Z", "2026-12-02T15:00:00Z",
            title: "Seed review", recurring: true, availability: "tentative"),
        ])
      let statuses = directory.appendingPathComponent("\(name)-high-contrast-statuses.png")
      try render(
        CalendarView(model: model, dismiss: {}, quit: {}),
        size: CGSize(width: 420, height: 500), scheme: scheme, contrast: true, to: statuses)
      let statusText = try text(statuses)
      try check(statusText.contains("Cancelled") && statusText.contains("Tentative"))
      model.viewMode = .day
      let longEvent = CalendarLayoutTests.event(
        "long-title", "2026-12-02T13:00:00Z", "2026-12-02T14:00:00Z",
        title: "Planning the community greenhouse for the next growing season",
        organizer: "Alexandria Fernsby and the community garden planning team",
        attendeeName: "Christopher Quillon from the volunteer coordination group")
      model.snapshot = fixture(now: now, events: [longEvent])
      model.selectedEvent = longEvent
      let longDetails = try host("long-details", size: CGSize(width: 420, height: 500))
      try check(longDetails.contains("Join") && longDetails.contains("Open"))
      try check(longDetails.contains("is the organizer") && longDetails.contains("Attendees"))
      try check(
        !longDetails.contains("Back to calendar") && !longDetails.contains("@example.invalid"))
    }
    let viewSource = try String(
      contentsOfFile: "macos/Calendar/Host/CalendarView.swift", encoding: .utf8)
    try check(!viewSource.contains("TextField(") && !viewSource.contains(".keyboardShortcut(\"f\""))
    let detailsSource = try String(
      contentsOfFile: "macos/Calendar/Host/CalendarDetailsView.swift", encoding: .utf8)
    for label in ["Join meeting", "Open in Outlook", "Copy meeting link", "Back to calendar"] {
      try check(detailsSource.contains(".accessibilityLabel(\"\(label)\")"))
    }
    return checks
  }

  @MainActor private static func model(snapshot: CalendarSnapshot, now: Date, zone: TimeZone)
    -> CalendarModel
  {
    CalendarModel(
      cached: snapshot, loadCache: false,
      dependencies: CalendarDependencies(
        store: { throw SnapshotError.invalidData },
        exchange: { _, _, _ in throw SnapshotError.invalidData },
        now: { now }, zone: { zone }, people: { _ in nil },
        open: { _ in false }, copy: { _ in false }))
  }

  private static func fixture(
    now: Date, events: [CalendarEvent]? = nil, partial: Bool = false
  ) -> CalendarSnapshot {
    CalendarSnapshot(
      version: 1, tenant: "00000000-0000-4000-8000-000000000001",
      owner: "00000000-0000-4000-8000-000000000002",
      refreshed: UInt64(now.timeIntervalSince1970),
      start: "2026-11-23T00:00:00Z", end: "2026-12-14T00:00:00Z", timeZone: "GMT",
      query: "", partial: partial,
      events: events ?? [
        CalendarLayoutTests.event(
          "all-day", "2026-12-02T00:00:00Z", "2026-12-03T00:00:00Z",
          allDay: true, title: "Community garden week", location: "Community garden"),
        CalendarLayoutTests.event(
          "volunteers", "2026-12-02T13:00:00Z", "2026-12-02T14:00:00Z",
          title: "Volunteer briefing", location: "Greenhouse"),
        CalendarLayoutTests.event(
          "review", "2026-12-02T16:00:00Z", "2026-12-02T16:45:00Z",
          title: "Review the irrigation plan"),
      ])
  }

  @MainActor private static func render<V: View>(
    _ view: V, size: CGSize, scheme: ColorScheme, contrast: Bool = false, to url: URL
  ) throws {
    let host = NSHostingView(
      rootView: view.environment(\.colorScheme, scheme)
        .environment(\.locale, Locale(identifier: "en_US"))
        .frame(width: size.width, height: size.height).background(CompanionStyle.canvas))
    host.frame = NSRect(origin: .zero, size: size)
    host.appearance = NSAppearance(
      named: contrast
        ? (scheme == .light ? .accessibilityHighContrastAqua : .accessibilityHighContrastDarkAqua)
        : (scheme == .light ? .aqua : .darkAqua))
    let window = NSWindow(
      contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    window.contentView = host
    defer { window.close() }
    host.layoutSubtreeIfNeeded()
    RunLoop.main.run(until: Date().addingTimeInterval(0.1))
    guard let bitmap = host.bitmapImageRepForCachingDisplay(in: host.bounds) else {
      throw SnapshotError.invalidData
    }
    host.cacheDisplay(in: host.bounds, to: bitmap)
    guard let png = bitmap.representation(using: .png, properties: [:]) else {
      throw SnapshotError.invalidData
    }
    try png.write(to: url)
  }

  @MainActor private static func text(_ url: URL) throws -> String {
    let request = VNRecognizeTextRequest()
    request.recognitionLanguages = ["en-US"]
    try VNImageRequestHandler(url: url).perform([request])
    return (request.results ?? []).compactMap { $0.topCandidates(1).first?.string }.joined(
      separator: " ")
  }

}
