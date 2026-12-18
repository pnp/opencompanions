import AppKit
import Foundation
import SwiftUI
import Vision
import WidgetKit

@main
enum RenderPreviews {
  static var rendered = 0

  @MainActor
  static func render<V: View>(
    _ view: V, size: CGSize, scheme: ColorScheme, contrast: ColorSchemeContrast = .standard,
    scrollToBottom: Bool = false,
    to url: URL
  ) throws {
    let content =
      view
      .environment(\.colorScheme, scheme)
      .environment(\.locale, Locale(identifier: "en_US"))
      .frame(width: size.width, height: size.height)
      .background(Color(nsColor: .windowBackgroundColor))
    let host = NSHostingView(rootView: content)
    host.frame = NSRect(origin: .zero, size: size)
    host.appearance = NSAppearance(
      named: contrast == .increased
        ? (scheme == .light ? .accessibilityHighContrastAqua : .accessibilityHighContrastDarkAqua)
        : (scheme == .light ? .aqua : .darkAqua))
    let window = NSWindow(
      contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    window.contentView = host
    host.layoutSubtreeIfNeeded()
    RunLoop.main.run(until: Date().addingTimeInterval(0.05))
    if scrollToBottom {
      func scrollViews(in view: NSView) -> [NSScrollView] {
        (view as? NSScrollView).map { [$0] } ?? view.subviews.flatMap { scrollViews(in: $0) }
      }
      let views = scrollViews(in: host)
      guard views.count == 1, let scroll = views.first, let document = scroll.documentView else {
        throw SnapshotError.invalidData
      }
      let y = max(0, document.bounds.height - scroll.contentView.bounds.height)
      scroll.contentView.scroll(to: NSPoint(x: 0, y: document.isFlipped ? y : 0))
      scroll.reflectScrolledClipView(scroll.contentView)
      host.layoutSubtreeIfNeeded()
      RunLoop.main.run(until: Date().addingTimeInterval(0.05))
    }
    guard let bitmap = host.bitmapImageRepForCachingDisplay(in: host.bounds) else {
      throw SnapshotError.invalidData
    }
    host.cacheDisplay(in: host.bounds, to: bitmap)
    guard let png = bitmap.representation(using: .png, properties: [:]) else {
      throw SnapshotError.invalidData
    }
    try png.write(to: url)
    rendered += 1
    window.close()
  }

  static func verifyText(_ url: URL, contains expected: [String], excludes absent: [String] = [])
    throws
  {
    let request = VNRecognizeTextRequest()
    request.recognitionLevel = .accurate
    request.recognitionLanguages = ["en-US"]
    try VNImageRequestHandler(url: url).perform([request])
    let text = (request.results ?? []).compactMap { $0.topCandidates(1).first?.string }
      .joined(separator: " ").lowercased()
    guard expected.allSatisfy({ text.contains($0.lowercased()) }),
      absent.allSatisfy({ !text.contains($0.lowercased()) })
    else {
      throw NSError(
        domain: "NativePreviewText", code: 1,
        userInfo: [
          NSLocalizedDescriptionKey: "Unexpected rendered text in \(url.lastPathComponent)"
        ])
    }
  }

  @MainActor
  static func widget(
    _ entry: PeopleEntry, family: WidgetFamily, size: CGSize, scheme: ColorScheme,
    output: URL, name: String, contrast: ColorSchemeContrast = .standard, redacted: Bool = false
  ) throws {
    try render(
      PeopleWidgetContent(entry: entry, family: family)
        .redacted(reason: redacted ? .privacy : [])
        .padding(16)
        .background(Color(nsColor: .windowBackgroundColor)),
      size: size, scheme: scheme, contrast: contrast,
      to: output.appendingPathComponent(name + ".png"))
  }

  @MainActor
  static func overview(output: URL, mode: String) throws {
    let image = NSImage(size: NSSize(width: 1200, height: 620))
    image.lockFocus()
    (mode == "light" ? NSColor.windowBackgroundColor : NSColor.darkGray).setFill()
    NSRect(x: 0, y: 0, width: 1200, height: 620).fill()
    ("People Mac demo. Synthetic data, native content renders." as NSString).draw(
      at: NSPoint(x: 20, y: 600),
      withAttributes: [
        .font: NSFont.systemFont(ofSize: 12),
        .foregroundColor: mode == "light" ? NSColor.labelColor : NSColor.white,
      ])
    for (name, rect) in [
      ("small", NSRect(x: 20, y: 396, width: 170, height: 170)),
      ("medium", NSRect(x: 20, y: 170, width: 364, height: 170)),
      ("large", NSRect(x: 404, y: 184, width: 364, height: 382)),
      ("host", NSRect(x: 788, y: 6, width: 390, height: 560)),
    ] {
      guard let source = NSImage(contentsOf: output.appendingPathComponent("\(mode)-\(name).png"))
      else { throw SnapshotError.invalidData }
      source.draw(in: rect)
      let label = name == "host" ? "Companion window" : name.capitalized + " widget"
      (label as NSString).draw(
        at: NSPoint(x: rect.minX, y: rect.maxY + 10),
        withAttributes: [
          .font: NSFont.systemFont(ofSize: 13, weight: .medium),
          .foregroundColor: mode == "light" ? NSColor.labelColor : NSColor.white,
        ])
    }
    image.unlockFocus()
    guard let tiff = image.tiffRepresentation,
      let bitmap = NSBitmapImageRep(data: tiff),
      let png = bitmap.representation(using: .png, properties: [:])
    else { throw SnapshotError.invalidData }
    try png.write(to: output.appendingPathComponent("\(mode)-overview.png"))
  }

  @MainActor
  static func main() throws {
    _ = NSApplication.shared
    NSApp.setActivationPolicy(.prohibited)
    guard CommandLine.arguments.count == 2 else { throw SnapshotError.invalidData }
    let output = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
    try FileManager.default.createDirectory(at: output, withIntermediateDirectories: true)
    let fixture = PeopleSnapshot.preview
    let families: [(String, WidgetFamily, CGSize)] = [
      ("small", .systemSmall, CGSize(width: 170, height: 170)),
      ("medium", .systemMedium, CGSize(width: 364, height: 170)),
      ("large", .systemLarge, CGSize(width: 364, height: 382)),
    ]
    for (mode, scheme) in [("light", ColorScheme.light), ("dark", .dark)] {
      for (name, family, size) in families {
        let entry = PeopleEntry(date: fixture.refreshedDate, snapshot: fixture, selectedKey: nil)
        try widget(
          entry, family: family, size: size, scheme: scheme, output: output, name: "\(mode)-\(name)"
        )
        try verifyText(
          output.appendingPathComponent("\(mode)-\(name).png"),
          contains: name == "small"
            ? ["Alex Morgan"] : ["Alex Morgan", "Jamie Lee", "Robin Patel", "Sam Rivera"])
      }
      let model = PeopleModel()
      model.snapshot = fixture
      model.authorized = true
      model.message = "Up to date"
      let photo = try PhotoFixtures.image()
      let photoCache = PhotoCache(
        version: 1, tenant: fixture.tenant, owner: fixture.owner,
        entries: [
          fixture.people[0].key(in: fixture):
            CachedPhoto(address: fixture.people[0].email, fetched: fixture.refreshed, data: photo)
        ])
      try widget(
        PeopleEntry(
          date: fixture.refreshedDate, snapshot: fixture, selectedKey: nil, photos: photoCache),
        family: .systemSmall, size: families[0].2, scheme: scheme, output: output,
        name: "\(mode)-photo-widget")
      for withPhoto in [false, true] {
        try render(
          AvatarView(person: fixture.people[0], size: 64, photo: withPhoto ? photo : nil)
            .redacted(reason: .privacy),
          size: CGSize(width: 64, height: 64), scheme: scheme,
          to: output.appendingPathComponent("\(mode)-avatar-redacted-\(withPhoto).png"))
      }
      guard
        try Data(contentsOf: output.appendingPathComponent("\(mode)-avatar-redacted-true.png"))
          == Data(contentsOf: output.appendingPathComponent("\(mode)-avatar-redacted-false.png"))
      else { throw SnapshotError.invalidData }
      model.photos = photoCache
      try render(
        PeopleView(model: model, dismiss: {}, quit: {}, clear: {}),
        size: CGSize(width: 390, height: 560), scheme: scheme,
        to: output.appendingPathComponent("\(mode)-host.png"))
      model.select(fixture.people[0])
      try render(
        PeopleView(model: model, dismiss: {}, quit: {}, clear: {}),
        size: CGSize(width: 390, height: 560), scheme: scheme,
        to: output.appendingPathComponent("\(mode)-profile.png"))
      try verifyText(
        output.appendingPathComponent("\(mode)-profile.png"),
        contains: ["Alex Morgan", "Chat", "Email", "Department", "Oslo"])
      let empty = PeopleSnapshot(
        version: 1, tenant: fixture.tenant, owner: fixture.owner,
        refreshed: fixture.refreshed, people: [])
      let stress = PeopleSnapshot(
        version: 1, tenant: fixture.tenant, owner: fixture.owner, refreshed: fixture.refreshed,
        people: [
          PersonRecord(
            id: "long", name: "Alexandria Montgomery-Robertson",
            title: "Principal accessibility researcher",
            department: "Product development", office: "", email: "", chatURL: nil, mailURL: nil),
          PersonRecord(
            id: "no-role", name: "Jamie Lee", title: "", department: "Engineering",
            office: "", email: "", chatURL: nil, mailURL: nil),
          fixture.people[2], fixture.people[3],
          PersonRecord(
            id: "taylor", name: "Taylor Chen", title: "Design lead", department: "",
            office: "", email: "", chatURL: nil, mailURL: nil),
          PersonRecord(
            id: "casey", name: "Casey Okafor", title: "Engineering", department: "",
            office: "", email: "", chatURL: nil, mailURL: nil),
        ])
      let scenarios: [(String, PeopleEntry, [String], [String])] = [
        (
          "disconnected", PeopleEntry(date: Date(), snapshot: nil, selectedKey: nil),
          ["Open People", "Company Portal"], []
        ),
        (
          "empty", PeopleEntry(date: Date(), snapshot: empty, selectedKey: nil), ["No people yet"],
          []
        ),
        (
          "missing", PeopleEntry(date: Date(), snapshot: fixture, selectedKey: "removed"),
          ["Choose a person"], ["Alex Morgan"]
        ),
        (
          "stale",
          PeopleEntry(
            date: fixture.refreshedDate.addingTimeInterval(48 * 3600), snapshot: fixture,
            selectedKey: nil), ["Cached"], []
        ),
        ("long", PeopleEntry(date: Date(), snapshot: stress, selectedKey: nil), ["Alexandria"], []),
      ]
      for (name, entry, expected, absent) in scenarios {
        try widget(
          entry, family: .systemSmall, size: families[0].2, scheme: scheme, output: output,
          name: "\(mode)-\(name)")
        try verifyText(
          output.appendingPathComponent("\(mode)-\(name).png"), contains: expected, excludes: absent
        )
      }
      let stressEntry = PeopleEntry(date: Date(), snapshot: stress, selectedKey: nil)
      for (name, family, size) in families.dropFirst() {
        try widget(
          stressEntry, family: family, size: size, scheme: scheme, output: output,
          name: "\(mode)-\(name)-full")
      }
      try verifyText(
        output.appendingPathComponent("\(mode)-large-full.png"),
        contains: ["Alexandria", "Engineering", "Taylor Chen", "Casey Okafor"])
      try widget(
        stressEntry, family: .systemLarge, size: CGSize(width: 364, height: 300),
        scheme: scheme, output: output, name: "\(mode)-large-compact")
      try verifyText(
        output.appendingPathComponent("\(mode)-large-compact.png"),
        contains: ["Alexandria", "Sam Rivera", "Updated"],
        excludes: ["Taylor Chen", "Casey Okafor"])
      let entry = PeopleEntry(date: Date(), snapshot: fixture, selectedKey: nil)
      try widget(
        entry, family: .systemMedium, size: families[1].2, scheme: scheme, output: output,
        name: "\(mode)-contrast", contrast: .increased)
      try widget(
        entry, family: .systemMedium, size: families[1].2, scheme: scheme, output: output,
        name: "\(mode)-redacted", redacted: true)
      try verifyText(
        output.appendingPathComponent("\(mode)-redacted.png"), contains: [],
        excludes: fixture.people.map(\.name))
      model.selectedKey = nil
      model.query = "not-a-match"
      try render(
        PeopleView(model: model, dismiss: {}, quit: {}, clear: {}),
        size: CGSize(width: 350, height: 470), scheme: scheme,
        to: output.appendingPathComponent("\(mode)-no-results.png"))
      try verifyText(
        output.appendingPathComponent("\(mode)-no-results.png"),
        contains: ["No matching people", "Try another"])
      model.query = ""
      model.authorized = false
      model.message = "Unable to refresh. Cached data is unchanged."
      try render(
        PeopleView(model: model, dismiss: {}, quit: {}, clear: {}),
        size: CGSize(width: 390, height: 560), scheme: scheme,
        to: output.appendingPathComponent("\(mode)-error.png"))
      try verifyText(
        output.appendingPathComponent("\(mode)-error.png"),
        contains: ["Unable to refresh", "Alex Morgan"])
      model.message = WorkerFailure(stage: .graph, code: 503).message
      try render(
        PeopleView(model: model, dismiss: {}, quit: {}, clear: {}),
        size: CGSize(width: 350, height: 470), scheme: scheme,
        to: output.appendingPathComponent("\(mode)-graph-error.png"))
      try verifyText(
        output.appendingPathComponent("\(mode)-graph-error.png"),
        contains: ["HTTP 503", "temporarily unavailable", "Alex Morgan"],
        excludes: ["sign-in failed"])
      model.snapshot = stress
      model.select(stress.people[0])
      try render(
        PeopleView(model: model, dismiss: {}, quit: {}, clear: {}),
        size: CGSize(width: 350, height: 470), scheme: scheme,
        to: output.appendingPathComponent("\(mode)-long-profile.png"))
      try verifyText(
        output.appendingPathComponent("\(mode)-long-profile.png"),
        contains: ["Alexandria", "Montgomery", "Robertson", "Chat", "Email"])
      let contact = PersonRecord(
        id: "contact", name: "Alex Morgan", title: "Product designer",
        department: "Design", office: "Oslo", email: "alex@example.invalid",
        chatURL: "https://teams.microsoft.com/l/chat/0/0?users=alex%40example.invalid",
        mailURL: "https://outlook.office.com/mail/deeplink/compose?to=alex%40example.invalid")
      model.snapshot = PeopleSnapshot(
        version: 1, tenant: fixture.tenant, owner: fixture.owner,
        refreshed: fixture.refreshed, people: [contact])
      model.select(contact)
      model.authorized = true
      model.message = "Up to date"
      try render(
        PeopleView(model: model, dismiss: {}, quit: {}, clear: {}),
        size: CGSize(width: 390, height: 560), scheme: scheme,
        to: output.appendingPathComponent("\(mode)-contact-actions.png"))
      try verifyText(
        output.appendingPathComponent("\(mode)-contact-actions.png"),
        contains: ["Chat", "Email", "alex@example.invalid"],
        excludes: ["1 person", "widget gallery"])
      try render(
        PeopleView(model: model, dismiss: {}, quit: {}, clear: {}),
        size: CGSize(width: 350, height: 470), scheme: scheme,
        to: output.appendingPathComponent("\(mode)-compact-contact.png"))
      try verifyText(
        output.appendingPathComponent("\(mode)-compact-contact.png"),
        contains: ["Alex Morgan", "Chat", "Email", "alex@example.invalid"],
        excludes: ["1 person", "widget gallery"])
      let scrollingContact = PersonRecord(
        id: "scroll", name: "Alex Morgan", title: "Product designer",
        department: String(repeating: "Synthetic department description. ", count: 40),
        office: "End of details", email: contact.email, chatURL: contact.chatURL,
        mailURL: contact.mailURL)
      model.snapshot = PeopleSnapshot(
        version: 1, tenant: fixture.tenant, owner: fixture.owner,
        refreshed: fixture.refreshed, people: [scrollingContact])
      model.select(scrollingContact)
      try render(
        PeopleView(model: model, dismiss: {}, quit: {}, clear: {}),
        size: CGSize(width: 350, height: 470), scheme: scheme, scrollToBottom: true,
        to: output.appendingPathComponent("\(mode)-scrolled-contact.png"))
      try verifyText(
        output.appendingPathComponent("\(mode)-scrolled-contact.png"),
        contains: ["Alex Morgan", "Chat", "Email", "End of details"])
      try render(
        PeopleFreshness(date: Date().addingTimeInterval(-90), stale: false)
          .environment(\.locale, Locale(identifier: "nb_NO")),
        size: CGSize(width: 300, height: 40), scheme: scheme,
        to: output.appendingPathComponent("\(mode)-norwegian-region.png"))
      try verifyText(
        output.appendingPathComponent("\(mode)-norwegian-region.png"),
        contains: ["Updated", "ago"], excludes: ["sek", "siden", "minutt"])
      model.snapshot = PersonaFixtures.snapshot
      model.select(PersonaFixtures.person)
      model.authorized = true
      for (name, reply, expected) in [
        (
          "organization", PersonaFixtures.reply(.organization),
          ["Reports to", "Jamie Lee", "Direct reports", "Robin Patel"]
        ),
        (
          "organization-partial",
          PersonaFixtures.reply(.organization, managerStatus: .permissionRequired),
          ["permission", "Direct reports", "Robin Patel"]
        ),
        (
          "organization-empty", PersonaFixtures.reply(.organization, empty: true),
          ["No manager listed", "No direct reports listed"]
        ),
        ("files", PersonaFixtures.reply(.files), ["Project notes.docx", "created or edited"]),
        ("files-empty", PersonaFixtures.reply(.files, empty: true), ["No related files found"]),
        (
          "files-permission", PersonaFixtures.reply(.files, status: .permissionRequired),
          ["permission", "Try again"]
        ),
      ] {
        model.detailSection = reply.section
        model.details = reply
        try render(
          PeopleView(model: model, dismiss: {}, quit: {}, clear: {}),
          size: CGSize(width: 390, height: 560), scheme: scheme,
          to: output.appendingPathComponent("\(mode)-\(name).png"))
        try verifyText(output.appendingPathComponent("\(mode)-\(name).png"), contains: expected)
      }
      model.details = nil
      model.detailSection = .organization
      model.detailsLoading = true
      try render(
        PeopleView(model: model, dismiss: {}, quit: {}, clear: {}),
        size: CGSize(width: 390, height: 560), scheme: scheme,
        to: output.appendingPathComponent("\(mode)-organization-loading.png"))
      try verifyText(
        output.appendingPathComponent("\(mode)-organization-loading.png"),
        contains: ["Loading organization"])
      model.detailsLoading = false
      model.detailSection = .overview
      model.snapshot = nil
      model.selectedKey = nil
      model.authorized = false
      model.refreshing = true
      model.message = "Refreshing securely"
      try render(
        PeopleView(model: model, dismiss: {}, quit: {}, clear: {}),
        size: CGSize(width: 390, height: 560), scheme: scheme,
        to: output.appendingPathComponent("\(mode)-connecting.png"))
      try verifyText(
        output.appendingPathComponent("\(mode)-connecting.png"),
        contains: ["Connecting using Company Portal", "Refreshing securely"])
      try overview(output: output, mode: mode)
    }
    print(
      "{\"native_preview_renders\":\"passed\",\"images\":\(rendered),\"data\":\"synthetic\",\"text_checks\":\"passed\"}"
    )
  }
}
