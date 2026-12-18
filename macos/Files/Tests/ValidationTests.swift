import AppKit
import Foundation
import SwiftUI
import Vision
import WidgetKit

@main
enum FilesValidation {
  @MainActor static var checks = 0
  @MainActor static func check(_ condition: @autoclosure () throws -> Bool, line: Int = #line)
    throws
  {
    guard try condition() else { throw NSError(domain: "FilesSyntheticCheck", code: line) }
    checks += 1
  }

  @MainActor static func main() throws {
    checks += try FilesIconTests.run()
    checks += try QueryCacheTests.run()
    checks += try FilesCacheFlowTests.run()
    checks += try PeopleSharingTests.run()
    try paginationAndFilters()
    try pickerContracts()
    try unifiedSearch()
    try reopenDefaults()
    let snapshot = try FilesSnapshot.preview.validated()
    let file = snapshot.files[0]
    let noOffice = FileOpening(application: { _ in nil })
    let app = URL(fileURLWithPath: "/Applications/Synthetic.app")
    let installed = FileOpening(application: { _ in app })
    try check(
      try noOffice.target(file, preference: .automatic)
        == .browser(file.browserURL!))
    try check(
      try installed.target(file, preference: .browser)
        == .browser(file.browserURL!))
    for candidate in snapshot.files {
      try check(
        try installed.target(candidate, preference: .automatic)
          == .office(candidate.nativeURL!, app))
    }
    let onlyWord = FileOpening(application: { $0 == "com.microsoft.Word" ? app : nil })
    try check(
      try onlyWord.target(snapshot.files[1], preference: .automatic)
        == .browser(snapshot.files[1].browserURL!))
    let download = FileRecord(
      id: "download", name: file.name, location: "",
      webURL: file.webURL + "?download=1&token=a%2Bb&web=0#section",
      officeURL: nil, officeApp: nil, reason: "")
    try check(
      download.browserURL?.absoluteString
        == file.webURL + "?token=a%2Bb&web=1#section")
    for invalid in [
      "file:///tmp/file.docx", "http://example.sharepoint.com/file.docx",
      "https://example.sharepoint.com.evil.example/file.docx",
      "https://user@example.sharepoint.com/file.docx",
      "https://example.sharepoint.com:8080/file.docx",
      "https://example.sharepoint.com/file%0a.docx",
      "https://example.sharepoint.com./file.docx",
      "https://example.sharepoint.com/file%xx.docx",
    ] { try check(FileRecord.allowedWebURL(invalid) == nil) }
    let mismatched = FileRecord(
      id: file.id, name: "plan.xlsx", location: "",
      webURL: file.webURL, officeURL: file.officeURL, officeApp: .word, reason: "")
    try check(mismatched.nativeURL == nil)
    let route = snapshot.route(for: file)
    try check(FilesRoute(route) == .file(file.key(account: snapshot.accountKey)))
    try check(FilesRoute(URL(string: route.absoluteString + "?url=https://evil.example")!) == nil)
    try check(FilesRoute(URL(string: "opencompanion-files://file/unknown")!) == nil)
    try check(file.key(account: "other") != file.key(account: snapshot.accountKey))
    var request = FilesRequest(
      query: "", kind: .all, offset: 0,
      tenant: snapshot.tenant, owner: snapshot.owner)
    request.types = FileKind.documents
    request.showAll = false
    try check(snapshot.matches(request, smart: false))
    try check(!snapshot.matches(request, smart: true))
    try check(
      !snapshot.matches(
        FilesRequest(
          query: "other", kind: .all, offset: 0,
          tenant: snapshot.tenant, owner: snapshot.owner), smart: false))
    var dictionary =
      try JSONSerialization.jsonObject(with: JSONEncoder().encode(snapshot))
      as! [String: Any]
    dictionary["owner"] = "00000000-0000-0000-0000-000000000000"
    try check(
      (try? FilesSnapshot.decode(JSONSerialization.data(withJSONObject: dictionary))) == nil)
    let suite = "org.pnp.companions.files.tests." + UUID().uuidString
    let defaults = UserDefaults(suiteName: suite)!
    defer { defaults.removePersistentDomain(forName: suite) }
    let model = FilesModel(preferences: defaults, cached: snapshot, loadCache: false)
    try check(!model.smartSearch)
    model.smartSearch = true
    model.query = "Which document did a colleague mention?"
    model.edited()
    try check(!model.busy)
    model.busy = true
    model.activeRoute = .workIQ
    model.message = "In progress"
    model.search()
    try check(model.busy && model.message == "In progress")
    model.stopSearch()
    try check(!model.busy && model.message?.contains("may still finish") == true)
    model.message = nil
    try check(FilesModel(preferences: defaults, loadCache: false).smartSearch)
    model.query = "supplies"
    try check(model.visible.map(\.id) == ["fixture-budget"])
    model.smartSearch = false
    model.types = [.word]
    try check(model.visible.isEmpty)
    model.query = ""
    model.types = FileKind.documents
    model.smartSearch = false
    model.query = "unmatched search"
    model.types = [.pdf]
    try check(
      model.searchRequest().query == "unmatched search"
        && model.searchRequest().effectiveTypes == [.pdf])
    let timeoutMessage = FilesModel.diagnosticMessage(
      WorkerFailure(stage: .transport, code: 28), smart: true)
    try check(
      timeoutMessage.contains("may still finish remotely")
        && timeoutMessage.contains("Copilot Credits") && !timeoutMessage.contains("Graph"))
    model.query = ""
    model.types = FileKind.documents
    if CommandLine.arguments.count > 1 {
      try renderAll(
        model: model, preferences: defaults,
        output: URL(fileURLWithPath: CommandLine.arguments[1]))
    }
    print("{\"files_validation\":\"passed\",\"checks\":\(checks)}")
  }

  @MainActor static func render<V: View>(
    _ view: V, size: CGSize, scheme: ColorScheme,
    to url: URL
  ) throws {
    let host = NSHostingView(
      rootView: view.environment(\.colorScheme, scheme)
        .environment(\.locale, Locale(identifier: "en_US"))
        .frame(width: size.width, height: size.height).background(CompanionStyle.canvas))
    host.frame = NSRect(origin: .zero, size: size)
    host.appearance = NSAppearance(named: scheme == .light ? .aqua : .darkAqua)
    let window = NSWindow(
      contentRect: host.frame, styleMask: [.borderless],
      backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    window.contentView = host
    host.layoutSubtreeIfNeeded()
    RunLoop.main.run(until: Date().addingTimeInterval(0.05))
    guard let bitmap = host.bitmapImageRepForCachingDisplay(in: host.bounds) else {
      throw SnapshotError.invalidData
    }
    host.cacheDisplay(in: host.bounds, to: bitmap)
    guard let png = bitmap.representation(using: .png, properties: [:]) else {
      throw SnapshotError.invalidData
    }
    try png.write(to: url)
    window.close()
  }

  @MainActor static func renderedText(_ url: URL) throws -> String {
    let request = VNRecognizeTextRequest()
    request.recognitionLanguages = ["en-US"]
    try VNImageRequestHandler(url: url).perform([request])
    return (request.results ?? []).compactMap { $0.topCandidates(1).first?.string }.joined(
      separator: " ")
  }

  @MainActor static func renderAll(model: FilesModel, preferences: UserDefaults, output: URL) throws
  {
    _ = NSApplication.shared
    NSApp.setActivationPolicy(.prohibited)
    try FileManager.default.createDirectory(at: output, withIntermediateDirectories: true)
    for (mode, scheme) in [("light", ColorScheme.light), ("dark", .dark)] {
      for (name, family, size) in [
        ("small", WidgetFamily.systemSmall, CGSize(width: 170, height: 170)),
        ("medium", .systemMedium, CGSize(width: 364, height: 170)),
        ("large", .systemLarge, CGSize(width: 364, height: 382)),
      ] {
        let destination = output.appendingPathComponent("\(mode)-\(name).png")
        try render(
          FilesWidgetContent(
            entry: FilesEntry(date: Date(), snapshot: .preview),
            family: family
          ).padding(16), size: size, scheme: scheme, to: destination)
        try check(try renderedText(destination).contains("Files"))
        if family != .systemSmall {
          try check(try renderedText(destination).contains("Search files"))
        }
      }
      let host = output.appendingPathComponent("\(mode)-host.png")
      try render(
        FilesView(model: model, dismiss: {}, quit: {}),
        size: CGSize(width: 480, height: 580), scheme: scheme, to: host)
      try check(try renderedText(host).contains("Community garden"))
      let hostText = try renderedText(host)
      try check(hostText.contains("Me") && hostText.contains("Type") && hostText.contains("People"))
      try check(
        !hostText.contains("Next page") && !hostText.contains("Open in browser")
          && !hostText.contains("File type") && !hostText.contains("My files"))
      let routing = FilesModel(preferences: preferences, cached: .preview, loadCache: false)
      routing.smartSearch = true
      routing.query = "PRD"
      let keywordView = output.appendingPathComponent("\(mode)-keyword-smart-enabled.png")
      try render(
        FilesView(model: routing, dismiss: {}, quit: {}),
        size: CGSize(width: 480, height: 580), scheme: scheme, to: keywordView)
      let keywordText = try renderedText(keywordView)
      try check(
        keywordText.contains("Type") && keywordText.contains("People")
          && !keywordText.contains("My files") && !keywordText.contains("Copilot Credits"))
      routing.query = "Which document did a colleague mention last week?"
      let questionView = output.appendingPathComponent("\(mode)-question-offer.png")
      try render(
        FilesView(model: routing, dismiss: {}, quit: {}),
        size: CGSize(width: 480, height: 580), scheme: scheme, to: questionView)
      let questionText = try renderedText(questionView)
      try check(
        questionText.contains("Work IQ Ask") && questionText.contains("Copilot Credits")
          && questionText.contains("charges") && !questionText.contains("Smart search"))
      let settingsView = output.appendingPathComponent("\(mode)-work-iq-settings.png")
      try render(
        FilesView(model: routing, dismiss: {}, quit: {}).settingsView,
        size: CGSize(width: 340, height: 500), scheme: scheme, to: settingsView)
      let settingsText = try renderedText(settingsView)
      try check(
        settingsText.contains("Enable Work IQ Ask")
          && settingsText.contains("may not be available in your tenant")
          && settingsText.contains("Copilot Credits")
          && settingsText.contains("does not verify access"))
      routing.resetToMyFiles()
      let homeView = output.appendingPathComponent("\(mode)-my-files-smart-enabled.png")
      try render(
        FilesView(model: routing, dismiss: {}, quit: {}),
        size: CGSize(width: 480, height: 580), scheme: scheme, to: homeView)
      try check(try renderedText(homeView).contains("Files related to you"))
      routing.types = [.excel]
      let excelView = output.appendingPathComponent("\(mode)-excel-filter-visible.png")
      try render(
        FilesView(model: routing, dismiss: {}, quit: {}),
        size: CGSize(width: 480, height: 580), scheme: scheme, to: excelView)
      try check(try renderedText(excelView).contains("Excel"))
      routing.shutdown()
      let pickerModel = FilesModel(preferences: preferences, cached: .preview, loadCache: false)
      pickerModel.types = FileKind.documents
      pickerModel.showAll = false
      let typesView = output.appendingPathComponent("\(mode)-types-popover.png")
      try render(
        FilesTypePicker(model: pickerModel, done: {}),
        size: CGSize(width: 260, height: 340), scheme: scheme, to: typesView)
      let typeText = try renderedText(typesView)
      try check(["Word", "Excel", "PowerPoint", "PDF", "Show all"].allSatisfy(typeText.contains))
      pickerModel.peopleQuery = "kri"
      pickerModel.peopleChoices = [
        FilePerson(id: "fixture-kristen", name: "Kristen Example", email: "kristen@example.invalid")
      ]
      let peopleView = output.appendingPathComponent("\(mode)-people-popover.png")
      try render(
        FilesPeoplePicker(model: pickerModel, done: {}),
        size: CGSize(width: 340, height: 390), scheme: scheme, to: peopleView)
      try check(try renderedText(peopleView).contains("Kristen Example"))
      let pending = FilesModel(preferences: preferences, cached: .preview, loadCache: false)
      pending.query = "unmatched ordinary search"
      pending.busy = true
      let pendingView = output.appendingPathComponent("\(mode)-empty-searching.png")
      try render(
        FilesView(model: pending, dismiss: {}, quit: {}),
        size: CGSize(width: 480, height: 580), scheme: scheme, to: pendingView)
      let pendingText = try renderedText(pendingView)
      try check(
        pendingText.contains("Searching") && !pendingText.contains("No matching files")
          && !pendingText.contains("Stop"))
      model.busy = true
      model.smartSearch = true
      try render(
        FilesView(model: model, dismiss: {}, quit: {}),
        size: CGSize(width: 480, height: 580), scheme: scheme,
        to: output.appendingPathComponent("\(mode)-working.png"))
      let workingText = try renderedText(output.appendingPathComponent("\(mode)-working.png"))
      try check(
        workingText.contains("Community garden") && !workingText.contains("Searching")
          && !workingText.contains("Stop")
          && !workingText.contains("No matching files")
          && !workingText.contains("Searching Microsoft"))
      model.busy = false
      model.smartSearch = false
      let original = model.snapshot
      model.snapshot = nil
      let disconnected = output.appendingPathComponent("\(mode)-disconnected.png")
      try render(
        FilesView(model: model, dismiss: {}, quit: {}),
        size: CGSize(width: 480, height: 580), scheme: scheme, to: disconnected)
      try check(try renderedText(disconnected).contains("Company Portal"))
      model.snapshot = FilesSnapshot(
        version: 1, tenant: FilesSnapshot.preview.tenant, owner: FilesSnapshot.preview.owner,
        refreshed: FilesSnapshot.preview.refreshed, query: "", kind: .all, offset: 0,
        source: "graph", more: false, files: [])
      let empty = output.appendingPathComponent("\(mode)-empty.png")
      try render(
        FilesView(model: model, dismiss: {}, quit: {}),
        size: CGSize(width: 480, height: 580), scheme: scheme, to: empty)
      try check(try renderedText(empty).contains("No matching files"))
      model.snapshot = original
      let failureModel = FilesModel(preferences: preferences, cached: original, loadCache: false)
      failureModel.message =
        "Microsoft Graph denied access (HTTP 403). Check the required read permissions."
      let failure = output.appendingPathComponent("\(mode)-permission.png")
      try render(
        FilesView(model: failureModel, dismiss: {}, quit: {}),
        size: CGSize(width: 480, height: 580), scheme: scheme, to: failure)
      try check(try renderedText(failure).contains("403"))
      let redacted = output.appendingPathComponent("\(mode)-redacted.png")
      try render(
        FilesWidgetContent(
          entry: FilesEntry(date: Date(), snapshot: .preview),
          family: .systemMedium
        ).redacted(reason: .privacy).padding(16),
        size: CGSize(width: 364, height: 170), scheme: scheme, to: redacted)
      try check(try !renderedText(redacted).contains("Community garden"))
    }
  }

  @MainActor static func page(
    offset: Int, first: Int, count: Int = 25,
    more: Bool = true, query: String = ""
  ) -> FilesSnapshot {
    FilesSnapshot(
      version: 1, tenant: FilesSnapshot.preview.tenant,
      owner: FilesSnapshot.preview.owner, refreshed: FilesSnapshot.preview.refreshed,
      query: query, kind: .all, offset: offset, source: "graph", more: more,
      files: (first..<(first + count)).map {
        FileRecord(
          id: "fixture-\($0)", name: "Synthetic document \($0).docx",
          location: "Example", webURL: "https://example.sharepoint.com/docs/file-\($0).docx",
          officeURL: nil, officeApp: nil, reason: "", iconAsset: "docx")
      }, types: FileKind.documents, showAll: false)
  }

  @MainActor static func paginationAndFilters() throws {
    let first = page(offset: 0, first: 0)
    let second = page(offset: 25, first: 20)
    let merged = try first.appending(second)
    try check(merged.files.count == 45 && merged.files[0] == first.files[0])
    try check(merged.offset == 25 && merged.more)
    try check((try? first.appending(page(offset: 25, first: 25, query: "different"))) == nil)
    try check((try? first.appending(page(offset: 50, first: 25))) == nil)
    let duplicate = try first.appending(page(offset: 25, first: 0))
    try check(duplicate.files.count == 25 && !duplicate.more && duplicate.limited)
    var accumulated = first
    for offset in [25, 50, 75] {
      accumulated = try accumulated.appending(page(offset: offset, first: offset))
    }
    try check(accumulated.files.count == 100 && !accumulated.more && accumulated.limited)
    let request = FilesRequest(
      query: "", kind: .all, offset: 75,
      tenant: accumulated.tenant, owner: accumulated.owner)
    try check(
      (try? FilesSnapshot.decodePage(
        JSONEncoder().encode(accumulated),
        request: request, smart: false)) == nil)
    var old =
      try JSONSerialization.jsonObject(with: JSONEncoder().encode(FilesSnapshot.preview))
      as! [String: Any]
    old.removeValue(forKey: "activity")
    old.removeValue(forKey: "people")
    old.removeValue(forKey: "limited")
    try check(
      try FilesSnapshot.decode(JSONSerialization.data(withJSONObject: old)).activity == .related)
    old["query"] = "old unscoped search"
    try check(
      try FilesSnapshot.decode(JSONSerialization.data(withJSONObject: old)).activity == .all)
    let suite = "org.pnp.companions.files.pagination." + UUID().uuidString
    let defaults = UserDefaults(suiteName: suite)!
    defer { defaults.removePersistentDomain(forName: suite) }
    let model = FilesModel(preferences: defaults, cached: first, loadCache: false)
    try check(model.nextPageOffset == nil)
    model.allowPaging()
    try check(model.nextPageOffset == 25)
    model.loadingPage = true
    model.busy = true
    model.stopSearch()
    try check(!model.busy && model.paginationFailed && model.nextPageOffset == nil)
    try check(model.snapshot?.files == first.files)
    model.edited()
    model.cancel()
    model.activity = .created
    try check(model.nextPageOffset == nil && model.searchRequest().activity == .created)
    model.people = ["person@example.invalid"]
    try check(model.searchRequest().people == ["person@example.invalid"])
    model.smartSearch = true
    model.query = "Which document did a colleague mention?"
    try check(model.searchRequest().people.isEmpty && model.searchRequest().activity == .related)
    try check(model.nextPageOffset == nil)
    model.shutdown()
  }

  @MainActor static func unifiedSearch() throws {
    for query in [
      "", "PRD", "Project requirements", "What everyone needs to know.pdf",
      "What was decided.docx", "Annual planning report for the garden team",
    ] {
      try check(FilesSearchRoute.suggested(for: query, enabled: true) == .files)
    }
    let question = "Which document did a colleague mention last week?"
    for query in [
      question, "Whats the document someone tagged me in last week?",
      "Find the document shared in our meeting", "Hvilket dokument ble delt forrige uke?",
      "Who tagged the document", "Were files shared yesterday",
      "Where is the plan", "Why did the document change",
    ] {
      try check(FilesSearchRoute.suggested(for: query, enabled: true) == .workIQ)
      try check(FilesSearchRoute.suggested(for: query, enabled: false) == .files)
    }
    let suite = "org.pnp.companions.files.routing." + UUID().uuidString
    let defaults = UserDefaults(suiteName: suite)!
    defer { defaults.removePersistentDomain(forName: suite) }
    let model = FilesModel(preferences: defaults, cached: .preview, loadCache: false)
    model.smartSearch = true
    model.query = question
    model.edited()
    try check(model.usesWorkIQ && !model.busy && !model.debouncing)
    try check(
      model.searchRequest().effectiveShowAll && model.searchRequest().effectiveTypes.isEmpty)
    model.people = ["person@example.invalid"]
    model.activity = .edited
    model.updateQuery("PRD")
    try check(model.searchRoute == .files && model.debouncing)
    model.cancel()
    try check(model.searchRequest().query == "PRD" && !model.searchRequest().effectiveShowAll)
    model.query = question
    model.edited()
    try check(model.usesWorkIQ && !model.debouncing && !model.busy)
    model.resetToMyFiles()
    try check(model.query.isEmpty && model.people.isEmpty && model.activity == .related)
    try check(model.searchRoute == .files && model.smartSearch)
    try check(
      model.searchRequest(forceGraph: true).query.isEmpty
        && !model.searchRequest(forceGraph: true).effectiveShowAll)
    let fixture = FilesSnapshot.preview
    let oldSmartKeyword = FilesSnapshot(
      version: 1, tenant: fixture.tenant, owner: fixture.owner,
      refreshed: fixture.refreshed, query: "PRD", kind: .all, offset: 0, source: "workiq",
      more: false, files: fixture.files)
    let restored = FilesModel(preferences: defaults, cached: oldSmartKeyword, loadCache: false)
    try check(restored.searchRoute == .files && restored.showingCachedMatches)
    try check(
      restored.searchRequest().query == "PRD"
        && !restored.searchRequest().effectiveShowAll)
    let explicitFiles = FilesSnapshot(
      version: 1, tenant: fixture.tenant, owner: fixture.owner,
      refreshed: fixture.refreshed, query: question, kind: .all, offset: 0, source: "graph",
      more: false, files: fixture.files, types: FileKind.documents, showAll: false)
    try check(
      FilesModel(preferences: defaults, cached: explicitFiles, loadCache: false).searchRoute
        == .files)
    model.shutdown()
  }

  @MainActor static func reopenDefaults() throws {
    let suite = "org.pnp.companions.files.reopen." + UUID().uuidString
    let defaults = UserDefaults(suiteName: suite)!
    defer { defaults.removePersistentDomain(forName: suite) }
    defaults.set(["excel"], forKey: "fileTypes")
    defaults.set(true, forKey: "showAllFileTypes")
    let fixture = FilesSnapshot.preview
    let excel = FilesSnapshot(
      version: 1, tenant: fixture.tenant, owner: fixture.owner,
      refreshed: fixture.refreshed, query: "budget", kind: .all, offset: 0, source: "graph",
      more: false, files: [fixture.files[1]], types: [.excel], showAll: false)
    let model = FilesModel(preferences: defaults, cached: excel, loadCache: false)
    try check(model.query.isEmpty && model.types == FileKind.documents && !model.showAll)
    try check(model.showingCachedMatches && defaults.object(forKey: "fileTypes") == nil)
    model.types = [.excel]
    model.query = "budget"
    try check(model.typeLabel == "Excel")
    model.busy = true
    try check(!model.prepareForReopen() && model.types == [.excel])
    model.busy = false
    try check(model.prepareForReopen())
    try check(model.types == FileKind.documents && model.query.isEmpty && model.typeLabel == "Type")
    let question = "What document did someone share?"
    model.snapshot = FilesSnapshot(
      version: 1, tenant: fixture.tenant, owner: fixture.owner,
      refreshed: fixture.refreshed, query: question, kind: .all, offset: 0, source: "workiq",
      more: false, files: [fixture.files[0]])
    model.smartSearch = true
    model.query = question
    try check(!model.prepareForReopen() && model.query == question)
    model.types = [.excel]
    model.resetToMyFiles()
    try check(model.types == FileKind.documents && !model.showAll && model.query.isEmpty)
    model.shutdown()
  }

  @MainActor static func pickerContracts() throws {
    let suite = "org.pnp.companions.files.pickers." + UUID().uuidString
    let defaults = UserDefaults(suiteName: suite)!
    defer { defaults.removePersistentDomain(forName: suite) }
    let model = FilesModel(preferences: defaults, cached: .preview, loadCache: false)
    try check(model.types == FileKind.documents && !model.showAll)
    let fixture = FilesSnapshot.preview
    model.snapshot = FilesSnapshot(
      version: 1, tenant: fixture.tenant, owner: fixture.owner,
      refreshed: fixture.refreshed, query: "", kind: .all, offset: 0, source: "graph",
      more: false,
      files: fixture.files + [
        FileRecord(
          id: "fixture-markdown", name: "Notes.md", location: "Example",
          webURL: "https://example.sharepoint.com/docs/notes.md", officeURL: nil,
          officeApp: nil, reason: "", iconAsset: "md", filterType: .all)
      ])
    try check(!model.visible.contains(where: { $0.id == "fixture-markdown" }))
    model.types = [.word, .pdf]
    try check(model.searchRequest().effectiveTypes == [.word, .pdf])
    model.showAll = true
    try check(model.searchRequest().effectiveShowAll)
    try check(model.visible.contains(where: { $0.id == "fixture-markdown" }))
    model.showAll = false
    model.types = []
    model.search()
    try check(!model.busy && !model.isSearching && model.visible.isEmpty)
    let person = FilePerson(
      id: "synthetic-person", name: "Kristen Example",
      email: "kristen@example.invalid")
    let snapshot = FilesSnapshot.preview
    let cached = PeopleSnapshot(
      version: 1, tenant: snapshot.tenant, owner: snapshot.owner,
      refreshed: snapshot.refreshed,
      people: [
        PersonRecord(
          id: person.id, name: person.name, title: "", department: "", office: "",
          email: person.email, chatURL: nil, mailURL: nil)
      ])
    let shared = SharedPeopleResources(
      snapshot: cached, photos: nil,
      ticket: RefreshTicket(store: "fixture", revision: UUID(), account: cached.accountKey))
    try check(try FilesPeopleResources(shared, account: snapshot.accountKey).people == [person])
    try check((try? FilesPeopleResources(shared, account: "different/account")) == nil)
    let reply: [String: Any] = [
      "version": 1, "tenant": snapshot.tenant,
      "owner": snapshot.owner, "query": "kri",
      "people": [["id": person.id, "name": person.name, "email": person.email]],
    ]
    let data = try JSONSerialization.data(withJSONObject: reply)
    try check(
      try FilesPeopleReply.decode(data, account: snapshot.accountKey, query: "kri") == [person])
    try check(
      (try? FilesPeopleReply.decode(data, account: snapshot.accountKey, query: "other")) == nil)
    model.shutdown()
  }
}
