import CryptoKit
import Foundation

enum WorkerError: Error {
  case configuration
  case invalidArtifact
  case invalidFrame
  case helperExit(Int32)
  case diagnostic(WorkerFailure)
  case timedOut
  case cancelled
}

struct WorkerToken: Sendable {
  let accessToken: String
  let expiresAt: UInt64
}

final class WorkerRequest: @unchecked Sendable {
  private let lock = NSLock()
  let id = UUID()
  private var child: Process?
  private var input: Pipe?
  private var cancelled = false
  private var timedOut = false
  let bundle: Bundle
  let deadline: TimeInterval
  private var cancellationHandler: (@Sendable () -> Void)?

  init(bundle: Bundle = .main, deadline: TimeInterval = 30) {
    self.bundle = bundle
    self.deadline = deadline
  }

  var isCancelled: Bool {
    lock.lock()
    defer { lock.unlock() }
    return cancelled
  }

  func whileActive(_ operation: () throws -> Void) throws {
    lock.lock()
    defer { lock.unlock() }
    guard !cancelled else { throw WorkerError.cancelled }
    try operation()
  }

  func cancel(dueToTimeout: Bool = false) {
    stop(markCancelled: true, dueToTimeout: dueToTimeout)
  }

  func onCancel(_ handler: @escaping @Sendable () -> Void) throws {
    lock.lock()
    defer { lock.unlock() }
    guard !cancelled else { throw WorkerError.cancelled }
    cancellationHandler = handler
  }

  private func stop(
    markCancelled: Bool, dueToTimeout: Bool = false, expected: Process? = nil
  ) {
    lock.lock()
    if let expected, child !== expected {
      lock.unlock()
      return
    }
    if markCancelled {
      if !cancelled { timedOut = dueToTimeout }
      cancelled = true
    }
    let process = child
    let pipe = input
    let handler = markCancelled ? cancellationHandler : nil
    if markCancelled { cancellationHandler = nil }
    child = nil
    input = nil
    lock.unlock()
    try? pipe?.fileHandleForWriting.close()
    if process?.isRunning == true { process?.terminate() }
    if let handler {
      DispatchQueue.global(qos: .utility).async(execute: handler)
    }
  }

  private func verifiedArtifact(_ name: String, hash: String, directory: URL, maximum: Int) throws
    -> URL
  {
    let url = directory.appendingPathComponent(name, isDirectory: false)
    let attributes = try url.resourceValues(forKeys: [
      .isRegularFileKey, .isSymbolicLinkKey, .fileSizeKey,
    ])
    guard attributes.isRegularFile == true, attributes.isSymbolicLink != true,
      let size = attributes.fileSize, size > 0, size <= maximum,
      hash.count == 64
    else { throw WorkerError.invalidArtifact }
    let actual = SHA256.hash(data: try Data(contentsOf: url)).map { String(format: "%02x", $0) }
      .joined()
    guard actual == hash else { throw WorkerError.invalidArtifact }
    return url
  }

  private func workerDirectory(_ info: [String: Any], name: String, auth: URL) throws -> URL? {
    guard let layout = info["CompanionWorkerLayout"] else { return nil }
    guard layout as? String == "app-bundle-v1",
      let infoHash = info["CompanionWorkerInfoSHA256"] as? String
    else { throw WorkerError.configuration }
    let app = auth.appendingPathComponent(name + ".app", isDirectory: true)
    let contents = app.appendingPathComponent("Contents", isDirectory: true)
    let binaries = contents.appendingPathComponent("MacOS", isDirectory: true)
    for path in [auth, app, contents, binaries] {
      let attributes = try path.resourceValues(forKeys: [.isDirectoryKey, .isSymbolicLinkKey])
      guard attributes.isDirectory == true, attributes.isSymbolicLink != true else {
        throw WorkerError.invalidArtifact
      }
    }
    let infoURL = try verifiedArtifact(
      "Info.plist", hash: infoHash, directory: contents, maximum: 16_384)
    guard
      let metadata = try PropertyListSerialization.propertyList(
        from: Data(contentsOf: infoURL), format: nil) as? [String: Any],
      metadata["CFBundleExecutable"] as? String == "companion-auth-macos",
      metadata["CFBundlePackageType"] as? String == "APPL",
      (metadata["CFBundleIdentifier"] as? String)?.hasPrefix("org.pnp.companions.auth.") == true,
      !FileManager.default.fileExists(
        atPath: binaries.appendingPathComponent("libmsalruntime.dylib").path)
    else { throw WorkerError.invalidArtifact }
    return binaries
  }

  func runFrame(
    arguments: [String], requestBody: Data?, maximumReplyBytes: Int = 262_144,
    suppliedToken: WorkerToken? = nil
  ) throws
    -> Data
  {
    guard (1...2_097_152).contains(maximumReplyBytes) else { throw WorkerError.invalidFrame }
    let info = bundle.infoDictionary ?? [:]
    guard let client = info["CompanionClientID"] as? String, UUID(uuidString: client) != nil,
      let name = info["CompanionWorkerName"] as? String,
      name.range(of: #"^mac-auth-[a-f0-9]{12}$"#, options: .regularExpression) != nil,
      let workerHash = info["CompanionWorkerSHA256"] as? String,
      let sdkHash = info["CompanionSDK_SHA256"] as? String
    else { throw WorkerError.configuration }
    let directory = bundle.bundleURL.deletingLastPathComponent()
      .appendingPathComponent("auth", isDirectory: true)
    let bundledDirectory = try workerDirectory(info, name: name, auth: directory)
    let executable = try verifiedArtifact(
      bundledDirectory == nil ? name : "companion-auth-macos", hash: workerHash,
      directory: bundledDirectory ?? directory, maximum: 2_000_000)
    _ = try verifiedArtifact(
      "libmsalruntime.dylib", hash: sdkHash, directory: directory, maximum: 20_000_000)
    let process = Process()
    let request = Pipe()
    let output = Pipe()
    let diagnostics = Pipe()
    process.executableURL = executable
    process.arguments = arguments
    var environment = ProcessInfo.processInfo.environment.filter {
      !$0.key.hasPrefix("DYLD_") && !$0.key.hasPrefix("OPENCOMPANION_")
    }
    environment["OPENCOMPANION_AUTH_CLIENT_ID"] = client
    process.environment = environment
    process.standardInput = request
    process.standardOutput = output
    process.standardError = diagnostics

    lock.lock()
    guard !cancelled else {
      lock.unlock()
      throw WorkerError.cancelled
    }
    child = process
    input = request
    do {
      try process.run()
    } catch {
      child = nil
      input = nil
      lock.unlock()
      throw error
    }
    lock.unlock()

    let diagnostic = WorkerDiagnostics()
    let drained = DispatchGroup()
    drained.enter()
    DispatchQueue.global(qos: .utility).async {
      defer {
        diagnostic.finish()
        try? diagnostics.fileHandleForReading.close()
        drained.leave()
      }
      while let bytes = try? diagnostics.fileHandleForReading.read(upToCount: 4096), !bytes.isEmpty
      {
        diagnostic.append(bytes)
      }
    }
    let timeout = DispatchWorkItem { [weak self, weak process] in
      guard let process else { return }
      self?.stop(markCancelled: true, dueToTimeout: true, expected: process)
    }
    DispatchQueue.global(qos: .utility).asyncAfter(deadline: .now() + deadline, execute: timeout)
    defer {
      timeout.cancel()
      stop(markCancelled: false, expected: process)
      try? output.fileHandleForReading.close()
    }
    try request.fileHandleForWriting.write(contentsOf: Data("OCPS01\r\n".utf8))
    if let suppliedToken {
      let tokenBytes = Data(suppliedToken.accessToken.utf8)
      guard !tokenBytes.isEmpty, tokenBytes.count <= 16_384 else { throw WorkerError.invalidFrame }
      var tokenLength = UInt32(tokenBytes.count).littleEndian
      try withUnsafeBytes(of: &tokenLength) {
        try request.fileHandleForWriting.write(contentsOf: Data($0))
      }
      try request.fileHandleForWriting.write(contentsOf: tokenBytes)
      var expires = suppliedToken.expiresAt.littleEndian
      try withUnsafeBytes(of: &expires) {
        try request.fileHandleForWriting.write(contentsOf: Data($0))
      }
    }
    if let requestBody {
      guard !requestBody.isEmpty, requestBody.count <= 4096 else { throw WorkerError.invalidFrame }
      var length = UInt32(requestBody.count).littleEndian
      try withUnsafeBytes(of: &length) {
        try request.fileHandleForWriting.write(contentsOf: Data($0))
      }
      try request.fileHandleForWriting.write(contentsOf: requestBody)
    }
    var bytes = Data()
    while let chunk = try output.fileHandleForReading.read(upToCount: 4096), !chunk.isEmpty {
      guard bytes.count + chunk.count <= maximumReplyBytes + 12 else {
        throw WorkerError.invalidFrame
      }
      bytes.append(chunk)
    }
    process.waitUntilExit()
    lock.lock()
    let wasCancelled = cancelled
    let didTimeOut = timedOut
    lock.unlock()
    if didTimeOut { throw WorkerError.timedOut }
    if wasCancelled { throw WorkerError.cancelled }
    guard process.terminationReason == .exit, process.terminationStatus == 0 else {
      if process.terminationReason == .exit,
        drained.wait(timeout: .now() + 1) == .success,
        let failure = diagnostic.result(exitCode: process.terminationStatus)
      {
        throw WorkerError.diagnostic(failure)
      }
      throw WorkerError.helperExit(process.terminationStatus)
    }
    return try Self.frameBody(bytes, maximumBytes: maximumReplyBytes)
  }

  static func frameBody(_ bytes: Data, maximumBytes: Int = 262_144) throws -> Data {
    let magic = Data("OCPS01\r\n".utf8)
    guard bytes.count >= 12, bytes.starts(with: magic) else { throw WorkerError.invalidFrame }
    let length = bytes[8..<12].enumerated().reduce(UInt32(0)) {
      $0 | (UInt32($1.element) << UInt32(8 * $1.offset))
    }
    guard (1...2_097_152).contains(maximumBytes), length <= maximumBytes,
      bytes.count == 12 + Int(length)
    else { throw WorkerError.invalidFrame }
    return Data(bytes.dropFirst(12))
  }
}
