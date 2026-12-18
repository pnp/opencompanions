import CryptoKit
import Foundation

enum EdgeAuthTests {
  static func run() throws {
    // AuthMode parsing: absent/empty/broker -> .broker, edge -> .edge, anything else -> throws
    try ValidationTests.check(
      try AuthMode.parse(infoDictionary: [:]) == .broker, "absent auth mode")
    try ValidationTests.check(
      try AuthMode.parse(infoDictionary: ["CompanionAuthMode": ""]) == .broker, "empty auth mode")
    try ValidationTests.check(
      try AuthMode.parse(infoDictionary: ["CompanionAuthMode": "broker"]) == .broker,
      "broker auth mode")
    try ValidationTests.check(
      try AuthMode.parse(infoDictionary: ["CompanionAuthMode": "edge"]) == .edge, "edge auth mode")
    try ValidationTests.rejects("unknown auth mode") {
      _ = try AuthMode.parse(infoDictionary: ["CompanionAuthMode": "webview"])
    }
    try ValidationTests.rejects("non-string auth mode") {
      _ = try AuthMode.parse(infoDictionary: ["CompanionAuthMode": 1])
    }

    // Download URL & missing / symlink Edge binary detection
    try ValidationTests.check(
      EdgeCDP.downloadURL.absoluteString == "https://aka.ms/edge-download",
      "validated Edge download URL")
    let temp = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: temp, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: temp) }
    let missingPath = temp.appendingPathComponent("MissingEdge").path
    var sawMissing = false
    do {
      _ = try EdgeCDP.verifiedExecutable(at: missingPath)
    } catch EdgeAuthError.edgeNotInstalled {
      sawMissing = true
    }
    try ValidationTests.check(sawMissing, "missing Edge returns edgeNotInstalled")
    let realBin = temp.appendingPathComponent("RealBin")
    try Data("#!/bin/sh\nexit 0\n".utf8).write(to: realBin)
    try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: realBin.path)
    let symlink = temp.appendingPathComponent("SymlinkEdge")
    try FileManager.default.createSymbolicLink(at: symlink, withDestinationURL: realBin)
    try ValidationTests.rejects("symlink Edge executable rejected") {
      _ = try EdgeCDP.verifiedExecutable(at: symlink.path)
    }
    try ValidationTests.check(
      EdgeCDP.verifiedAppBundle(for: realBin) == nil, "non-bundle executable has no app bundle")
    let fakeApp = temp.appendingPathComponent("FakeEdge.app")
    let fakeMacOS = fakeApp.appendingPathComponent("Contents/MacOS")
    try FileManager.default.createDirectory(at: fakeMacOS, withIntermediateDirectories: true)
    let fakeExe = fakeMacOS.appendingPathComponent("Microsoft Edge")
    try Data("#!/bin/sh\nexit 0\n".utf8).write(to: fakeExe)
    try ValidationTests.check(
      EdgeCDP.verifiedAppBundle(for: fakeExe)?.standardizedFileURL == fakeApp.standardizedFileURL,
      "valid app bundle resolved for LaunchServices launch")
    let symApp = temp.appendingPathComponent("SymlinkEdge.app")
    try FileManager.default.createSymbolicLink(at: symApp, withDestinationURL: fakeApp)
    let symAppExe = symApp.appendingPathComponent("Contents/MacOS/Microsoft Edge")
    try ValidationTests.check(
      EdgeCDP.verifiedAppBundle(for: symAppExe) == nil, "symlinked app bundle rejected")
    try ValidationTests.rejects("verifiedExecutable rejects symlinked .app bundle") {
      _ = try EdgeCDP.verifiedExecutable(at: symAppExe.path)
    }
    let symContentsApp = temp.appendingPathComponent("SymContents.app")
    try FileManager.default.createDirectory(at: symContentsApp, withIntermediateDirectories: true)
    try FileManager.default.createSymbolicLink(
      at: symContentsApp.appendingPathComponent("Contents"),
      withDestinationURL: fakeApp.appendingPathComponent("Contents"))
    try ValidationTests.rejects("verifiedExecutable rejects symlinked Contents directory") {
      _ = try EdgeCDP.verifiedExecutable(
        at: symContentsApp.appendingPathComponent("Contents/MacOS/Microsoft Edge").path)
    }
    let symMacOSApp = temp.appendingPathComponent("SymMacOS.app")
    try FileManager.default.createDirectory(
      at: symMacOSApp.appendingPathComponent("Contents"), withIntermediateDirectories: true)
    try FileManager.default.createSymbolicLink(
      at: symMacOSApp.appendingPathComponent("Contents/MacOS"),
      withDestinationURL: fakeMacOS)
    try ValidationTests.rejects("verifiedExecutable rejects symlinked MacOS directory") {
      _ = try EdgeCDP.verifiedExecutable(
        at: symMacOSApp.appendingPathComponent("Contents/MacOS/Microsoft Edge").path)
    }

    // Login hint validation & Copilot URL construction
    try ValidationTests.check(EdgeCDP.isValidLoginHint("user@example.invalid"), "valid login hint")
    for bad in ["", "not-an-email", "user@nodot", "a b@example.invalid", "user@example.invalid\n"] {
      try ValidationTests.check(!EdgeCDP.isValidLoginHint(bad), "invalid login hint rejected")
    }
    let url = try EdgeCDP.copilotURL(loginHint: "user@example.invalid")
    let parsedURL = URLComponents(url: url, resolvingAgainstBaseURL: false)
    let queryMap = Dictionary(
      uniqueKeysWithValues: (parsedURL?.queryItems ?? []).map { ($0.name, $0.value ?? "") })
    try ValidationTests.check(
      url.host == "copilot.cloud.microsoft" && url.path == "/home"
        && queryMap.count == 1 && queryMap["login_hint"] == "user@example.invalid",
      "copilot login_hint URL")

    // DevToolsActivePort parsing
    let parsedPort = EdgeCDP.parseDevToolsActivePort("9222\n/devtools/browser/abc\n")
    try ValidationTests.check(parsedPort?.port == 9222, "valid DevToolsActivePort")
    try ValidationTests.check(
      EdgeCDP.parseDevToolsActivePort("80\n/devtools/browser/abc\n") == nil, "low port rejected")
    try ValidationTests.check(
      EdgeCDP.parseDevToolsActivePort("9222\n/other/path\n") == nil, "non-devtools path rejected")

    // Token endpoint host & Graph token response parsing
    try ValidationTests.check(
      EdgeCDP.isTokenEndpointURL(
        "https://login.microsoftonline.com/common/oauth2/v2.0/token?brk_client_id=1"),
      "Entra token endpoint matched")
    for badURL in [
      "https://evil.invalid/common/oauth2/v2.0/token",
      "https://user@login.microsoftonline.com/common/oauth2/v2.0/token",
      "https://login.microsoftonline.com:8443/common/oauth2/v2.0/token",
      "http://login.microsoftonline.com/common/oauth2/v2.0/token",
    ] {
      try ValidationTests.check(
        !EdgeCDP.isTokenEndpointURL(badURL), "unsafe token endpoint rejected")
    }
    let validBody = Data(
      #"{"token_type":"Bearer","access_token":"eyJhbGciOiJub25lIn0.eyJ0aWQiOiIxIn0.sig","expires_in":3600,"scope":"openid https://graph.microsoft.com/User.Read https://graph.microsoft.com/People.Read"}"#
        .utf8)
    let token = EdgeCDP.parseGraphTokenResponse(
      validBody, now: 1000, loginHint: "user@example.invalid")
    try ValidationTests.check(
      token != nil && token?.expiresAt == 4600 && token?.isFresh(now: 4400) == true
        && token?.isFresh(now: 4500) == false,
      "Graph token parsed with expiry bounds")
    for rejectedBody in [
      #"{"access_token":"eyJhbGciOiJub25lIn0.eyJ0aWQiOiIxIn0.sig","expires_in":3600,"scope":"openid profile"}"#,
      #"{"access_token":"eyJhbGciOiJub25lIn0.eyJ0aWQiOiIxIn0.sig","expires_in":3600,"scope":"https://substrate.office.com/User.Read https://substrate.office.com/People.Read"}"#,
      #"{"token_type":"pop","access_token":"eyJhbGciOiJub25lIn0.eyJ0aWQiOiIxIn0.sig","expires_in":3600,"scope":"User.Read People.Read"}"#,
      #"{"access_token":"eyJhbGciOiJub25lIn0.eyJ0aWQiOiIxIn0.sig","expires_in":60,"scope":"User.Read People.Read"}"#,
      #"{"access_token":"eyJhbGciOiJub25lIn0.eyJ0aWQiOiIxIn0.sig","scope":"User.Read People.Read"}"#,
      #"{"access_token":"not-a-three-part-jwt","expires_in":3600,"scope":"User.Read People.Read"}"#,
      #"{"access_token":"bad token\r\n","expires_in":3600,"scope":"User.Read People.Read"}"#,
    ] {
      try ValidationTests.check(
        EdgeCDP.parseGraphTokenResponse(
          Data(rejectedBody.utf8), now: 1000, loginHint: "user@example.invalid") == nil,
        "invalid/non-Graph/short-expiry/PoP token rejected")
    }

    // Token cache lifecycle & epoch guard against racing invalidations
    let cache = EdgeTokenCache()
    let epoch0 = cache.currentEpoch()
    cache.store(token!)
    try ValidationTests.check(
      cache.current(for: "USER@EXAMPLE.INVALID", now: 1100) != nil,
      "token cache matches hint case-insensitively")
    try ValidationTests.check(
      cache.current(for: "other@example.invalid", now: 1100) == nil,
      "token cache isolates accounts")
    cache.invalidate()
    try ValidationTests.check(
      cache.current(for: "user@example.invalid", now: 1100) == nil, "token cache invalidation")
    try ValidationTests.check(
      !cache.storeIfCurrent(token!, expectedEpoch: epoch0),
      "stale epoch cannot repopulate invalidated cache")
    try ValidationTests.check(
      cache.storeIfCurrent(token!, expectedEpoch: cache.currentEpoch()),
      "current epoch stores into cache")

    // Synthetic accounts discovery & --token-stdin framing round-trip via WorkerRequest
    let fixtureRoot = temp.appendingPathComponent("worker-edge")
    let app = fixtureRoot.appendingPathComponent("Fixture.app")
    let contents = app.appendingPathComponent("Contents")
    let auth = fixtureRoot.appendingPathComponent("auth")
    try FileManager.default.createDirectory(at: contents, withIntermediateDirectories: true)
    try FileManager.default.createDirectory(at: auth, withIntermediateDirectories: true)
    let accountsJSON =
      #"{"version":1,"accounts":[{"username":"a@example.invalid","displayName":"Alex","tenant":"00000000-0000-4000-8000-000000000001"}]}"#
    let accountsLen = accountsJSON.utf8.count
    let snapshotJSON = try String(
      data: JSONEncoder().encode(PeopleSnapshot.preview), encoding: .utf8)!
    let snapshotLen = snapshotJSON.utf8.count
    let owner = PeopleSnapshot(
      version: 1, tenant: PeopleSnapshot.preview.tenant, owner: PeopleSnapshot.preview.owner,
      refreshed: PeopleSnapshot.preview.refreshed, people: [])
    let ownerJSON = try String(data: JSONEncoder().encode(owner), encoding: .utf8)!
    let orgReply = PersonaFixtures.reply(.organization)
    let orgJSON = try String(data: JSONEncoder().encode(orgReply), encoding: .utf8)!
    let orgLen = orgJSON.utf8.count
    let signInReply = PersonaFixtures.reply(.organization, managerStatus: .signInRequired)
    let signInJSON = try String(data: JSONEncoder().encode(signInReply), encoding: .utf8)!
    let signInLen = signInJSON.utf8.count
    let scriptText = """
      #!/bin/sh
      /bin/dd bs=8 count=1 of=/dev/null 2>/dev/null
      if [ "$1" = "--accounts" ]; then
        printf 'OCPS01\\r\\n'
        python3 -c 'import struct,sys; sys.stdout.buffer.write(struct.pack("<I", \(accountsLen)))'
        printf '%s' '\(accountsJSON)'
        exit 0
      fi
      if { [ "$1" = "--snapshot" ] || [ "$1" = "--people-verify" ]; } && [ "$2" = "--token-stdin" ]; then
        TOK=$(python3 -c '
      import struct, sys
      n = struct.unpack("<I", sys.stdin.buffer.read(4))[0]
      tok = sys.stdin.buffer.read(n).decode("ascii")
      exp = struct.unpack("<Q", sys.stdin.buffer.read(8))[0]
      assert exp > 0
      print(tok)
      ') || exit 2
        if [ "$TOK" = "eyJhbGciOiJub25lIn0.YmFkY2xhaW1z.sig" ]; then
          printf '{"stage":"supplied_token_claims","code":0}\\n' >&2
          exit 2
        fi
        printf 'OCPS01\\r\\n'
        if [ "$1" = "--people-verify" ]; then
          python3 -c 'import struct,sys; sys.stdout.buffer.write(struct.pack("<I", \(ownerJSON.utf8.count)))'
          printf '%s' '\(ownerJSON)'
          exit 0
        fi
        python3 -c 'import struct,sys; sys.stdout.buffer.write(struct.pack("<I", \(snapshotLen)))'
        printf '%s' '\(snapshotJSON)'
        exit 0
      fi
      if [ "$1" = "--organization" ] && [ "$2" = "--token-stdin" ]; then
        TOK=$(python3 -c '
      import json, struct, sys
      n = struct.unpack("<I", sys.stdin.buffer.read(4))[0]
      tok = sys.stdin.buffer.read(n).decode("ascii")
      exp = struct.unpack("<Q", sys.stdin.buffer.read(8))[0]
      blen = struct.unpack("<I", sys.stdin.buffer.read(4))[0]
      body = json.loads(sys.stdin.buffer.read(blen))
      assert exp > 0 and "tenant" in body and "personID" in body
      print(tok)
      ') || exit 2
        if [ "$TOK" = "eyJhbGciOiJub25lIn0.c2lnbmlu.sig" ]; then
          printf 'OCPS01\\r\\n'
          python3 -c 'import struct,sys; sys.stdout.buffer.write(struct.pack("<I", \(signInLen)))'
          printf '%s' '\(signInJSON)'
          exit 0
        fi
        printf 'OCPS01\\r\\n'
        python3 -c 'import struct,sys; sys.stdout.buffer.write(struct.pack("<I", \(orgLen)))'
        printf '%s' '\(orgJSON)'
        exit 0
      fi
      exit 2
      """
    let script = Data(scriptText.utf8)
    let sdk = Data("Synthetic library; never loaded.".utf8)
    let name = "mac-auth-000000000002"
    let executable = auth.appendingPathComponent(name)
    try script.write(to: executable)
    try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: executable.path)
    try sdk.write(to: auth.appendingPathComponent("libmsalruntime.dylib"))
    func digest(_ data: Data) -> String {
      SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }
    let info: [String: Any] = [
      "CFBundleIdentifier": "org.pnp.companions.edge-fixture",
      "CFBundlePackageType": "APPL",
      "CompanionClientID": "00000000-0000-4000-8000-000000000001",
      "CompanionWorkerName": name,
      "CompanionWorkerSHA256": digest(script),
      "CompanionSDK_SHA256": digest(sdk),
      "CompanionAuthMode": "edge",
    ]
    try PropertyListSerialization.data(fromPropertyList: info, format: .xml, options: 0)
      .write(to: contents.appendingPathComponent("Info.plist"))
    guard let bundle = Bundle(url: app) else { throw SnapshotError.invalidData }
    let request = WorkerRequest(bundle: bundle, deadline: 5)
    try ValidationTests.check(try request.authMode() == .edge, "bundle edge auth mode")
    let discovered = try request.discoverAccounts()
    try ValidationTests.check(
      discovered.count == 1 && discovered[0].username == "a@example.invalid",
      "accounts discovery IPC decoding")
    // Verify the same WorkerRequest instance remains usable after discoverAccounts() and sends --token-stdin frame
    let futureToken = EdgeToken(
      accessToken: "eyJhbGciOiJub25lIn0.eyJ0aWQiOiIxIn0.sig",
      expiresAt: UInt64(Date().timeIntervalSince1970) + 3600,
      loginHint: "a@example.invalid")
    EdgeTokenCache.shared.store(futureToken)
    defer { EdgeTokenCache.shared.invalidate() }
    let snapshot = try request.run(loginHint: "a@example.invalid")
    try ValidationTests.check(
      snapshot.people.count == PeopleSnapshot.preview.people.count,
      "reused WorkerRequest --token-stdin framing")
    let verified = try request.verifyOwner(loginHint: "a@example.invalid")
    try ValidationTests.check(
      verified.accountKey == snapshot.accountKey && verified.people.isEmpty && !request.isCancelled,
      "Edge owner verification uses supplied token without a People fetch")
    var published = false
    try request.whileActive { published = true }
    try ValidationTests.check(published, "successful Edge cleanup permits guarded publication")

    // Verify runDetails in edge mode sends both token frame and PersonaRequest body
    let detailInput = try PersonaRequest(
      snapshot: PersonaFixtures.snapshot, person: PersonaFixtures.person)
    let orgResult = try request.runDetails(
      detailInput, section: .organization, loginHint: "a@example.invalid")
    try ValidationTests.check(orgResult.status == .ready, "edge mode runDetails framing")

    // Verify signInRequired sub-status invalidates EdgeTokenCache
    EdgeTokenCache.shared.store(
      EdgeToken(
        accessToken: "eyJhbGciOiJub25lIn0.c2lnbmlu.sig",
        expiresAt: UInt64(Date().timeIntervalSince1970) + 3600,
        loginHint: "a@example.invalid"))
    _ = try request.runDetails(detailInput, section: .organization, loginHint: "a@example.invalid")
    try ValidationTests.check(
      EdgeTokenCache.shared.current(for: "a@example.invalid") == nil,
      "signInRequired detail reply invalidates cached Edge token")

    // Verify supplied_token_claims diagnostic is decoded and invalidates EdgeTokenCache
    EdgeTokenCache.shared.store(
      EdgeToken(
        accessToken: "eyJhbGciOiJub25lIn0.YmFkY2xhaW1z.sig",
        expiresAt: UInt64(Date().timeIntervalSince1970) + 3600,
        loginHint: "a@example.invalid"))
    var sawClaimsFailure = false
    do {
      _ = try request.run(loginHint: "a@example.invalid")
    } catch WorkerError.diagnostic(let failure) {
      sawClaimsFailure = failure.stage == .suppliedTokenClaims
    }
    try ValidationTests.check(
      sawClaimsFailure && EdgeTokenCache.shared.current(for: "a@example.invalid") == nil,
      "supplied_token_claims diagnostic decoded and invalidates EdgeTokenCache")

    try ValidationTests.rejects("edge mode rejects missing login hint") {
      _ = try request.run(loginHint: nil)
    }
  }

  @MainActor
  static func runModelTests() throws {
    let model = PeopleModel(
      dependencies: PeopleDependencies(
        store: nil, reloadWidgets: {},
        authentication: PeopleAuthentication(mode: { .edge })))
    model.snapshot = PeopleSnapshot.preview
    model.selectedKey = PeopleSnapshot.preview.people[0].key(in: PeopleSnapshot.preview)
    model.query = "jamie"
    model.selectEdgeAccount("not-an-email")
    try ValidationTests.check(
      model.snapshot != nil && model.message == EdgeAuthError.invalidHint.message,
      "invalid account hint keeps state intact")
    model.switchEdgeAccount()
    try ValidationTests.check(
      model.snapshot == nil && model.selectedKey == nil && model.query.isEmpty,
      "switchEdgeAccount clears cached model state before re-picking")
    model.cancel()
  }
}
