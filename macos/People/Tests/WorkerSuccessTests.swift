import CryptoKit
import Foundation

enum WorkerSuccessTests {
  static func run() throws -> Int {
    let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    let contents = root.appendingPathComponent("Fixture.app/Contents")
    let auth = root.appendingPathComponent("auth")
    try FileManager.default.createDirectory(at: contents, withIntermediateDirectories: true)
    try FileManager.default.createDirectory(at: auth, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: root) }
    let script = Data(
      """
      #!/bin/sh
      /bin/dd bs=8 count=1 of=/dev/null 2>/dev/null
      if [ "$1" = "--delayed" ]; then /bin/sleep 0.5; fi
      exec /bin/cat "$(dirname "$0")/reply"

      """.utf8)
    let sdk = Data("Synthetic library; never loaded.".utf8)
    let name = "mac-auth-000000000001"
    let executable = auth.appendingPathComponent(name)
    try script.write(to: executable)
    try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: executable.path)
    try sdk.write(to: auth.appendingPathComponent("libmsalruntime.dylib"))
    func digest(_ data: Data) -> String {
      SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }
    let info = [
      "CFBundleIdentifier": "org.pnp.companions.worker-success-fixture",
      "CFBundlePackageType": "APPL",
      "CompanionClientID": "00000000-0000-4000-8000-000000000001",
      "CompanionWorkerName": name,
      "CompanionWorkerSHA256": digest(script),
      "CompanionSDK_SHA256": digest(sdk),
    ]
    try PropertyListSerialization.data(fromPropertyList: info, format: .xml, options: 0)
      .write(to: contents.appendingPathComponent("Info.plist"))
    guard let bundle = Bundle(url: root.appendingPathComponent("Fixture.app")) else {
      throw SnapshotError.invalidData
    }
    let base = PeopleSnapshot.preview
    let value = PeopleSnapshot(
      version: 1, tenant: base.tenant, owner: base.owner,
      refreshed: UInt64(Date().timeIntervalSince1970), people: base.people)
    let body = try JSONEncoder().encode(value)
    var length = UInt32(body.count).littleEndian
    var frame = Data("OCPS01\r\n".utf8)
    withUnsafeBytes(of: &length) { frame.append(contentsOf: $0) }
    frame.append(body)
    try frame.write(to: auth.appendingPathComponent("reply"))
    let store = FixturePeopleStore(nil, photos: nil)
    let worker = WorkerRequest(bundle: bundle, deadline: 1)
    let cancellationStarted = DispatchSemaphore(value: 0)
    let cancellationReleased = DispatchSemaphore(value: 0)
    let cancellationFinished = DispatchSemaphore(value: 0)
    try worker.onCancel {
      cancellationStarted.signal()
      _ = cancellationReleased.wait(timeout: .now() + 5)
      cancellationFinished.signal()
    }
    let result = try PeopleRefreshCoordinator.refresh(
      store: store, account: value.accountKey, fetch: { try worker.run() },
      cancelled: { worker.isCancelled }, publish: { try worker.whileActive($0) })
    guard result.didFetch, store.writes == 1, !worker.isCancelled else {
      throw NSError(domain: "WorkerSuccess", code: 1)
    }
    guard cancellationStarted.wait(timeout: .now() + 0.02) == .timedOut else {
      throw NSError(domain: "WorkerSuccess", code: 5)
    }
    Thread.sleep(forTimeInterval: 0.7)
    let delayed = try worker.runFrame(arguments: ["--delayed"], requestBody: nil)
    guard delayed == body, !worker.isCancelled else {
      throw NSError(domain: "WorkerSuccess", code: 6)
    }
    let reused = try PeopleRefreshCoordinator.refresh(
      store: store, account: value.accountKey, fetch: { throw WorkerError.invalidFrame })
    guard reused.outcome == .freshCache, store.writes == 1 else {
      throw NSError(domain: "WorkerSuccess", code: 2)
    }
    let cancelledStore = FixturePeopleStore(nil, photos: nil)
    do {
      _ = try PeopleRefreshCoordinator.refresh(
        store: cancelledStore, account: value.accountKey, fetch: { try worker.run() },
        cancelled: { worker.isCancelled },
        publish: {
          let start = Date()
          worker.cancel()
          guard Date().timeIntervalSince(start) < 1 else {
            throw NSError(domain: "WorkerSuccess", code: 7)
          }
          try worker.whileActive($0)
        })
      throw NSError(domain: "WorkerSuccess", code: 3)
    } catch WorkerError.cancelled {
      guard cancelledStore.writes == 0 else { throw NSError(domain: "WorkerSuccess", code: 4) }
    }
    guard cancellationStarted.wait(timeout: .now() + 1) == .success else {
      throw NSError(domain: "WorkerSuccess", code: 8)
    }
    cancellationReleased.signal()
    guard cancellationFinished.wait(timeout: .now() + 1) == .success else {
      throw NSError(domain: "WorkerSuccess", code: 9)
    }
    return 7
      + (try bundledTransport(root: root, script: script, sdk: sdk, frame: frame, body: body))
  }

  private static func bundledTransport(root: URL, script: Data, sdk: Data, frame: Data, body: Data)
    throws -> Int
  {
    func digest(_ data: Data) -> String {
      SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }
    let name = "mac-auth-000000000002"
    let helper = root.appendingPathComponent("auth/\(name).app/Contents")
    let binaries = helper.appendingPathComponent("MacOS")
    let executable = binaries.appendingPathComponent("companion-auth-macos")
    try FileManager.default.createDirectory(at: binaries, withIntermediateDirectories: true)
    try script.write(to: executable)
    try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: executable.path)
    try frame.write(to: binaries.appendingPathComponent("reply"))
    let helperInfo = try PropertyListSerialization.data(
      fromPropertyList: [
        "CFBundleIdentifier": "org.pnp.companions.auth.people",
        "CFBundleExecutable": "companion-auth-macos", "CFBundlePackageType": "APPL",
      ], format: .xml, options: 0)
    let infoURL = helper.appendingPathComponent("Info.plist")
    try helperInfo.write(to: infoURL)
    let host = root.appendingPathComponent("BundledFixture.app")
    try FileManager.default.createDirectory(
      at: host.appendingPathComponent("Contents"), withIntermediateDirectories: true)
    try PropertyListSerialization.data(
      fromPropertyList: [
        "CFBundleIdentifier": "org.pnp.companions.bundled-worker-fixture",
        "CFBundlePackageType": "APPL",
        "CompanionClientID": "00000000-0000-4000-8000-000000000001",
        "CompanionWorkerName": name, "CompanionWorkerSHA256": digest(script),
        "CompanionSDK_SHA256": digest(sdk), "CompanionWorkerLayout": "app-bundle-v1",
        "CompanionWorkerInfoSHA256": digest(helperInfo),
      ], format: .xml, options: 0
    ).write(to: host.appendingPathComponent("Contents/Info.plist"))
    guard let bundle = Bundle(url: host) else { throw SnapshotError.invalidData }
    func request() throws -> Data {
      try WorkerRequest(bundle: bundle).runFrame(arguments: ["--snapshot"], requestBody: nil)
    }
    guard try request() == body else { throw NSError(domain: "BundledWorker", code: 1) }
    try (helperInfo + Data(" ".utf8)).write(to: infoURL)
    do {
      _ = try request()
      throw NSError(domain: "BundledWorker", code: 2)
    } catch WorkerError.invalidArtifact {}
    try helperInfo.write(to: infoURL)
    let shadow = binaries.appendingPathComponent("libmsalruntime.dylib")
    try sdk.write(to: shadow)
    do {
      _ = try request()
      throw NSError(domain: "BundledWorker", code: 3)
    } catch WorkerError.invalidArtifact {}
    try FileManager.default.removeItem(at: shadow)
    let moved = helper.appendingPathComponent("SavedMacOS")
    try FileManager.default.moveItem(at: binaries, to: moved)
    try FileManager.default.createSymbolicLink(at: binaries, withDestinationURL: moved)
    do {
      _ = try request()
      throw NSError(domain: "BundledWorker", code: 4)
    } catch WorkerError.invalidArtifact {}
    return 4
  }
}
