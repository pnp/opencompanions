import AppKit
import Foundation

@main
enum ValidationTests {
  static var checks = 0

  static func check(_ condition: Bool, _ name: String) throws {
    guard condition else {
      throw NSError(domain: name, code: 1)
    }
    checks += 1
  }

  static func rejects(_ name: String, _ operation: () throws -> Void) throws {
    var rejected = false
    do { try operation() } catch { rejected = true }
    try check(rejected, name)
  }

  @MainActor
  static func main() throws {
    let value = PeopleSnapshot.preview
    let json = try JSONEncoder().encode(value)
    var length = UInt32(json.count).littleEndian
    let frame = Data("OCPS01\r\n".utf8) + withUnsafeBytes(of: &length) { Data($0) } + json
    try check(try WorkerRequest.decodeFrame(frame).people.count == 4, "valid frame")
    try rejects("truncated frame") { _ = try WorkerRequest.decodeFrame(frame.dropLast()) }
    try rejects("trailing bytes") { _ = try WorkerRequest.decodeFrame(frame + Data([0])) }
    var wrongMagic = frame
    wrongMagic[0] = 0
    try rejects("wrong magic") { _ = try WorkerRequest.decodeFrame(wrongMagic) }
    try rejects("oversized payload") {
      _ = try PeopleSnapshot.decode(Data(repeating: 0, count: 262_145))
    }
    let duplicate = PeopleSnapshot(
      version: 1, tenant: value.tenant, owner: value.owner,
      refreshed: value.refreshed, people: [value.people[0], value.people[0]]
    )
    try rejects("duplicate identity") { _ = try duplicate.validated() }
    let future = PeopleSnapshot(
      version: 1, tenant: value.tenant, owner: value.owner,
      refreshed: value.refreshed + 600, people: value.people
    )
    try rejects("future snapshot") { _ = try future.validated(now: value.refreshedDate) }
    let noOwner = PeopleSnapshot(
      version: 1, tenant: value.tenant, owner: "00000000-0000-0000-0000-000000000000",
      refreshed: value.refreshed, people: value.people
    )
    try rejects("missing owner") { _ = try noOwner.validated() }
    try check(
      PeopleSnapshot.isAllowedAction(
        "https://teams.microsoft.com/l/chat/0/0?users=a%40example.invalid"), "chat allowlist")
    for bad in [
      "https://teams.microsoft.com.evil.invalid/l/chat/0/0?users=a@example.invalid",
      "https://teams.microsoft.com/l/chat/0/0?users=a@example.invalid&redirect=https://example.invalid",
      "https://user@teams.microsoft.com/l/chat/0/0?users=a@example.invalid",
      "file:///tmp/person", "https://outlook.office.com/other?to=a@example.invalid",
      "https://teams.microsoft.com/l/chat/0/0?users=a%40example.invalid%0A",
    ] {
      try check(!PeopleSnapshot.isAllowedAction(bad), "blocked action")
    }
    let key = value.people[0].key(in: value)
    let changed = PeopleSnapshot(
      version: 1, tenant: value.tenant, owner: "00000000-0000-4000-8000-000000000003",
      refreshed: value.refreshed, people: value.people
    )
    try check(
      PeopleEntry(date: Date(), snapshot: value, selectedKey: key).selected != nil,
      "configured selection")
    try check(
      PeopleEntry(date: Date(), snapshot: changed, selectedKey: key).selected == nil,
      "cross-account selection rejected")
    try check(
      PeopleEntry(
        date: value.refreshedDate.addingTimeInterval(48 * 3600), snapshot: value, selectedKey: nil
      ).stale, "stale boundary")
    let model = PeopleModel()
    model.snapshot = value
    model.query = "ENGINEERING"
    try check(model.people.map(\.id) == ["example-jamie"], "local search")
    model.route(URL(string: "opencompanion-people://person/" + key)!)
    try check(model.selected?.id == value.people[0].id, "person deep link")
    model.route(URL(string: "opencompanion-people://home?redirect=other")!)
    try check(model.selectedKey == key, "invalid route ignored")
    model.route(URL(string: "opencompanion-people://home")!)
    try check(model.selectedKey == nil, "home route")
    let input = try PersonaRequest(
      snapshot: PersonaFixtures.snapshot, person: PersonaFixtures.person)
    let mailboxless = PersonRecord(
      id: PersonaFixtures.manager.id, name: "Example Guest", title: "", department: "",
      office: "", email: "", chatURL: nil, mailURL: nil)
    let directoryRequest = try PersonaRequest(
      snapshot: PersonaFixtures.snapshot, person: mailboxless, directoryID: mailboxless.id)
    try check(directoryRequest.directoryID == mailboxless.id, "directory navigation without email")
    try rejects("untrusted People ID is not a directory identity") {
      _ = try PersonaRequest(snapshot: PersonaFixtures.snapshot, person: mailboxless)
    }
    try rejects("file search still requires an address") {
      _ = try PersonaRequest(
        snapshot: PersonaFixtures.snapshot, person: mailboxless, section: .files,
        directoryID: mailboxless.id)
    }
    for section in [PersonaSection.organization, .files] {
      let reply = PersonaFixtures.reply(section)
      _ = try reply.validated(for: input, section: section)
      let encoded = try JSONEncoder().encode(reply)
      for (key, replacement) in [
        ("owner", "00000000-0000-4000-8000-000000000099"),
        ("tenant", "00000000-0000-4000-8000-000000000099"),
        ("personID", "another-person"), ("address", "other@example.invalid"),
        ("section", "overview"),
      ] {
        var object = try JSONSerialization.jsonObject(with: encoded) as! [String: Any]
        object[key] = replacement
        let changed = try JSONSerialization.data(withJSONObject: object)
        try rejects("persona response binding") {
          _ = try JSONDecoder().decode(PersonaReply.self, from: changed).validated(
            for: input, section: section)
        }
      }
    }
    _ = try PersonaFixtures.reply(.organization, managerStatus: .permissionRequired)
      .validated(for: input, section: .organization)
    for url in [
      "http://example.sharepoint.com/a", "https://example.sharepoint.com.evil.invalid/a",
      "https://a.b.sharepoint.com/a", "https://user@example.sharepoint.com/a",
      "https://example.sharepoint.com:444/a", "https://example%2Esharepoint.com/a",
      "https://xn--example.sharepoint.com/a", "file:///tmp/file",
      "https://example.sharepoint.com/a\n",
    ] {
      try check(!RelatedFile.isAllowedURL(url), "file URL refused")
    }
    try check(RelatedFile.isAllowedURL(PersonaFixtures.file.url!), "allowed normalized file URL")
    var fileObject =
      try JSONSerialization.jsonObject(with: JSONEncoder().encode(PersonaFixtures.reply(.files)))
      as! [String: Any]
    fileObject["files"] = [
      "items": [["id": "unsafe", "name": "Bad", "location": "", "url": "https://evil.invalid/a"]],
      "more": false,
    ]
    let unsafeFiles = try JSONSerialization.data(withJSONObject: fileObject)
    try rejects("unsafe file response") {
      _ = try JSONDecoder().decode(PersonaReply.self, from: unsafeFiles).validated(
        for: input, section: .files)
    }
    model.snapshot = PersonaFixtures.snapshot
    model.select(PersonaFixtures.person)
    model.selectSection(.organization)
    try check(
      !model.detailsLoading && model.detailMessage != nil,
      "unverified account does not load sections")
    model.details = PersonaFixtures.reply(.organization)
    model.back()
    try check(
      model.details == nil && model.detailSection == .overview && model.selectedKey == nil,
      "back invalidates section state")
    let diagnostics = WorkerDiagnostics()
    diagnostics.append(Data("sdk noise with private-example-token\n{\"sta".utf8))
    diagnostics.append(
      Data("ge\":\"graph_http\",\"code\":503,\"detail\":\"private-example-token\"}\n".utf8))
    let unavailable = diagnostics.result(exitCode: 3)
    try check(unavailable?.stage == .graph && unavailable?.code == 503, "safe split diagnostic")
    try check(
      unavailable?.message.contains("temporarily unavailable") == true,
      "Graph failure classification")
    try check(
      !String(describing: unavailable).contains("private-example-token"),
      "diagnostic never retains unknown fields")
    try check(diagnostics.result(exitCode: 2) == nil, "diagnostic must match worker exit")
    for line in [
      #"{"stage":"untrusted stage private-example-token","code":503}"#,
      #"{"stage":"graph_http","code":"private-example-token"}"#,
      #"{"stage":"graph_http","code":true}"#,
      #"{"stage":"graph_http","code":200}"#,
      #"{"stage":"http_transport","code":-1}"#,
      #"{"stage":"graph_owner_mismatch","code":1234}"#,
    ] {
      let ignored = WorkerDiagnostics()
      ignored.append(Data((line + "\n").utf8))
      ignored.finish()
      try check(ignored.result(exitCode: 3) == nil, "invalid diagnostic rejected")
    }
    let bounded = WorkerDiagnostics()
    bounded.append(Data(repeating: 120, count: 100_000))
    bounded.append(Data("\n{\"stage\":\"http_transport\",\"code\":28}".utf8))
    bounded.finish()
    try check(
      bounded.result(exitCode: 3)?.message.contains("timed out") == true,
      "oversized logs cannot hide next diagnostic")
    let brokerTimeout = WorkerDiagnostics()
    brokerTimeout.append(Data("{\"stage\":\"native_callback_deadline\"}\n".utf8))
    try check(
      brokerTimeout.result(exitCode: 2)?.stage == .brokerDeadline,
      "bounded broker deadline diagnostic")
    try check(
      WorkerFailure(stage: .graph, code: 401).message.contains("rejected the sign-in token")
        && WorkerFailure(stage: .graph, code: 403).message.contains("denied access")
        && WorkerFailure(stage: .graph, code: 429).message.contains("throttling"),
      "token, permission and throttling are distinct")
    try WorkerFailureTests.run()
    try EdgeAuthTests.run()
    try EdgeAuthTests.runModelTests()
    let image = try PhotoFixtures.image()
    let photo = PhotoDetails(missing: false, hex: image.map { String(format: "%02x", $0) }.joined())
    try check(try photo.decoded() == image, "bounded native photo decode")
    var photoReply = PersonaFixtures.reply(.photo)
    photoReply.photo = photo
    _ = try photoReply.validated(for: input, section: .photo)
    try check(
      try PhotoDetails(missing: true, hex: nil).decoded() == nil,
      "missing photo is a cacheable answer")
    for bad in [
      PhotoDetails(missing: true, hex: "00"),
      PhotoDetails(missing: false, hex: "0"),
      PhotoDetails(missing: false, hex: "zz"),
      PhotoDetails(missing: false, hex: "7b7d"),
      PhotoDetails(missing: false, hex: String(repeating: "00", count: 16_385)),
    ] {
      try rejects("invalid photo response") { _ = try bad.decoded() }
    }
    try check(
      PhotoImage.image(try PhotoFixtures.image(width: 513, height: 1)) == nil,
      "photo dimensions bounded before decode")
    let negative = CachedPhoto(address: "", fetched: value.refreshed, data: nil)
    let photoCache = PhotoCache(
      version: 1, tenant: value.tenant, owner: value.owner,
      entries: [
        value.people[0].key(in: value): CachedPhoto(
          address: value.people[0].email, fetched: value.refreshed, data: image)
      ])
    try check(
      photoCache.photo(for: value.people[0], in: value, now: value.refreshedDate) != nil
        && photoCache.photo(
          for: value.people[0], in: value, now: value.refreshedDate.addingTimeInterval(48 * 3600))
          == nil,
      "widget photo respects timeline date")
    try check(
      negative.isFresh(now: value.refreshedDate.addingTimeInterval(60))
        && !negative.isFresh(now: value.refreshedDate.addingTimeInterval(48 * 3600))
        && !negative.isFresh(now: value.refreshedDate.addingTimeInterval(-1)),
      "negative photo TTL and clock rollback")
    try check(
      FileTypeIcon.contentType(for: "Report.PDF").identifier == "com.adobe.pdf",
      "native file type mapping")
    try check(
      FileTypeIcon.contentType(for: "file").identifier == "public.data",
      "unknown file type fallback")
    if CommandLine.arguments.count > 1 {
      let icon = NSImage(contentsOfFile: CommandLine.arguments[1])
      try check(
        icon?.isValid == true && (icon?.size.width ?? 0) >= 256, "native application icon loads")
    }
    print("{\"swift_validation\":\"passed\",\"checks\":\(checks)}")
  }
}
