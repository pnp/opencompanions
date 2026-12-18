import CryptoKit
import Foundation

enum WorkerFailureTests {
  static func run() throws {
    let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: root) }
    let sdk = Data("Synthetic library; never loaded.".utf8)

    for (index, test) in [
      (#"{"stage":"graph_http","code":503,"token":"must-not-escape"}"#, false),
      (#"{"stage":"http_transport","code":28}"#, false),
      (#"{"stage":"unknown-private-message","code":3}"#, false),
      ("", true),
    ].enumerated() {
      let directory = root.appendingPathComponent(String(index))
      let app = directory.appendingPathComponent("Fixture.app")
      let contents = app.appendingPathComponent("Contents")
      let auth = directory.appendingPathComponent("auth")
      try FileManager.default.createDirectory(at: contents, withIntermediateDirectories: true)
      try FileManager.default.createDirectory(at: auth, withIntermediateDirectories: true)
      let operation = test.1 ? "exec /bin/sleep 5" : "printf '%s\\n' '\(test.0)' >&2\nexit 3"
      let script = Data(
        ("#!/bin/sh\n/bin/dd bs=8 count=1 of=/dev/null 2>/dev/null\n" + operation + "\n").utf8)
      let name = "mac-auth-000000000001"
      let executable = auth.appendingPathComponent(name)
      try script.write(to: executable)
      try FileManager.default.setAttributes(
        [.posixPermissions: 0o700], ofItemAtPath: executable.path)
      try sdk.write(to: auth.appendingPathComponent("libmsalruntime.dylib"))
      func digest(_ data: Data) -> String {
        SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
      }
      let info = [
        "CFBundleIdentifier": "org.pnp.companions.worker-fixture\(index)",
        "CFBundlePackageType": "APPL",
        "CompanionClientID": "00000000-0000-4000-8000-000000000001",
        "CompanionWorkerName": name,
        "CompanionWorkerSHA256": digest(script),
        "CompanionSDK_SHA256": digest(sdk),
      ]
      try PropertyListSerialization.data(fromPropertyList: info, format: .xml, options: 0)
        .write(to: contents.appendingPathComponent("Info.plist"))
      guard let bundle = Bundle(url: app) else { throw SnapshotError.invalidData }
      let request = WorkerRequest(bundle: bundle, deadline: test.1 ? 0.1 : 5)
      var caught = false
      do {
        _ = try request.run()
      } catch WorkerError.diagnostic(let failure) {
        caught =
          index == 0
          ? failure.stage == .graph && failure.code == 503
          : index == 1 && failure.stage == .transport && failure.code == 28
      } catch WorkerError.helperExit(let code) {
        caught = index == 2 && code == 3
      } catch WorkerError.timedOut {
        caught = test.1
      }
      try ValidationTests.check(caught, "real process diagnostic/timeout handoff")
    }
  }
}
