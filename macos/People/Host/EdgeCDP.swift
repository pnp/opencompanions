import AppKit
import Darwin
import Foundation

/// Drives installed Microsoft Edge in headless mode over loopback CDP to acquire a Graph token.
enum EdgeCDP {
  static let defaultAppBundlePath = "/Applications/Microsoft Edge.app"
  static let defaultExecutablePath =
    "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge"
  static let downloadURL = URL(string: "https://aka.ms/edge-download")!
  private static let maxTokenBytes = 16 * 1024

  static func isInstalled(at path: String = defaultExecutablePath) -> Bool {
    (try? verifiedExecutable(at: path)) != nil
  }

  private static func isRegularDirectoryNotSymlink(_ url: URL) -> Bool {
    guard let values = try? url.resourceValues(forKeys: [.isDirectoryKey, .isSymbolicLinkKey])
    else { return false }
    return values.isDirectory == true && values.isSymbolicLink != true
  }

  static func verifiedExecutable(at path: String = defaultExecutablePath) throws -> URL {
    let url = URL(fileURLWithPath: path, isDirectory: false)
    let macosDir = url.deletingLastPathComponent()
    let contentsDir = macosDir.deletingLastPathComponent()
    let bundleURL = contentsDir.deletingLastPathComponent()
    // Reject symlinks anywhere along an .app bundle hierarchy so a symlinked bundle cannot execute.
    if macosDir.lastPathComponent == "MacOS",
      contentsDir.lastPathComponent == "Contents",
      bundleURL.pathExtension == "app"
    {
      guard isRegularDirectoryNotSymlink(bundleURL),
        isRegularDirectoryNotSymlink(contentsDir),
        isRegularDirectoryNotSymlink(macosDir)
      else { throw EdgeAuthError.edgeNotInstalled }
    }
    guard let values = try? url.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey]),
      values.isRegularFile == true, values.isSymbolicLink != true,
      FileManager.default.isExecutableFile(atPath: url.path)
    else { throw EdgeAuthError.edgeNotInstalled }
    return url
  }

  static func verifiedAppBundle(for executableURL: URL) -> URL? {
    let macosDir = executableURL.deletingLastPathComponent()
    let contentsDir = macosDir.deletingLastPathComponent()
    let bundleURL = contentsDir.deletingLastPathComponent()
    guard macosDir.lastPathComponent == "MacOS",
      contentsDir.lastPathComponent == "Contents",
      bundleURL.pathExtension == "app",
      isRegularDirectoryNotSymlink(bundleURL),
      isRegularDirectoryNotSymlink(contentsDir),
      isRegularDirectoryNotSymlink(macosDir)
    else { return nil }
    return bundleURL
  }

  static func isValidLoginHint(_ hint: String) -> Bool {
    let trimmed = hint.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !trimmed.isEmpty, trimmed.count <= 254, trimmed == hint else { return false }
    let parts = trimmed.split(separator: "@", omittingEmptySubsequences: false)
    guard parts.count == 2, !parts[0].isEmpty, parts[1].contains(".") else { return false }
    return trimmed.unicodeScalars.allSatisfy { scalar in
      scalar.isASCII && scalar.value > 0x20 && scalar.value < 0x7F
    }
  }

  static func copilotURL(loginHint: String) throws -> URL {
    guard isValidLoginHint(loginHint) else { throw EdgeAuthError.invalidHint }
    var components = URLComponents(string: "https://copilot.cloud.microsoft/home")!
    components.queryItems = [
      URLQueryItem(name: "login_hint", value: loginHint)
    ]
    guard let url = components.url else { throw EdgeAuthError.invalidHint }
    return url
  }

  static func parseDevToolsActivePort(_ text: String) -> (port: Int, path: String)? {
    let lines = text.split(whereSeparator: \.isNewline).map(String.init)
    guard lines.count >= 2, let port = Int(lines[0]), (1024...65_535).contains(port),
      lines[1].hasPrefix("/devtools/")
    else { return nil }
    return (port, lines[1])
  }

  static func isTokenEndpointURL(_ raw: String) -> Bool {
    guard let url = URL(string: raw),
      url.scheme?.lowercased() == "https",
      url.host?.lowercased() == "login.microsoftonline.com",
      url.user == nil, url.password == nil,
      url.port == nil || url.port == 443
    else { return false }
    return url.path.contains("/oauth2/v2.0/token")
  }

  static func parseGraphTokenResponse(_ data: Data, now: UInt64, loginHint: String) -> EdgeToken? {
    guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
      let accessToken = object["access_token"] as? String,
      !accessToken.isEmpty, accessToken.utf8.count <= maxTokenBytes,
      accessToken.utf8.allSatisfy({ byte in
        (byte >= 0x30 && byte <= 0x39) || (byte >= 0x41 && byte <= 0x5A)
          || (byte >= 0x61 && byte <= 0x7A) || byte == 0x2D || byte == 0x5F || byte == 0x2E
      }),
      let scope = object["scope"] as? String
    else { return nil }
    let segments = accessToken.split(separator: ".", omittingEmptySubsequences: false)
    guard segments.count == 3, segments.allSatisfy({ !$0.isEmpty }) else { return nil }
    if let tokenType = object["token_type"] as? String,
      tokenType.caseInsensitiveCompare("Bearer") != .orderedSame
    {
      return nil
    }
    let graphPrefix = "https://graph.microsoft.com/"
    var graphScopes = Set<String>()
    for rawToken in scope.split(separator: " ") {
      let token = String(rawToken)
      let lowered = token.lowercased()
      if lowered.hasPrefix(graphPrefix) {
        graphScopes.insert(String(token.dropFirst(graphPrefix.count)))
      } else if !token.contains("/") {
        graphScopes.insert(token)
      }
    }
    guard graphScopes.contains("People.Read"), graphScopes.contains("User.Read") else { return nil }
    let rawExpires: UInt64
    if let number = object["expires_in"] as? Int, number >= 120 {
      rawExpires = UInt64(number)
    } else if let text = object["expires_in"] as? String, let number = UInt64(text), number >= 120 {
      rawExpires = number
    } else {
      return nil
    }
    let clamped = min(rawExpires, 86_400)
    return EdgeToken(
      accessToken: accessToken,
      expiresAt: now.saturatingAdd(clamped),
      loginHint: loginHint)
  }

  private final class ActiveEntry: @unchecked Sendable {
    let pid: pid_t
    let process: Process?
    let runningApp: NSRunningApplication?
    let profileDir: URL
    private let cleanupLock = NSLock()
    private var cleaned = false

    init(pid: pid_t, process: Process?, runningApp: NSRunningApplication?, profileDir: URL) {
      self.pid = pid
      self.process = process
      self.runningApp = runningApp
      self.profileDir = profileDir
    }

    var isAlive: Bool {
      if let process { return process.isRunning }
      return pid > 0 && kill(pid, 0) == 0
    }

    static func terminatePID(_ pid: pid_t, profileDir: URL) {
      if pid > 0 && kill(pid, 0) == 0 {
        _ = kill(pid, SIGTERM)
        let stopDeadline = Date().addingTimeInterval(1.5)
        while kill(pid, 0) == 0 && Date() < stopDeadline {
          Thread.sleep(forTimeInterval: 0.05)
        }
        if kill(pid, 0) == 0 {
          _ = kill(pid, SIGKILL)
        }
      }
      for _ in 0..<5 {
        if !FileManager.default.fileExists(atPath: profileDir.path) { break }
        if (try? FileManager.default.removeItem(at: profileDir)) != nil { break }
        Thread.sleep(forTimeInterval: 0.1)
      }
    }

    func stopAndCleanOnce() {
      cleanupLock.lock()
      defer { cleanupLock.unlock() }
      guard !cleaned else { return }
      cleaned = true
      if isAlive && pid > 0 {
        // Use POSIX signals directly instead of NSRunningApplication.terminate() to avoid
        // AppleEvents TCC checks while still allowing graceful Chromium shutdown.
        _ = kill(pid, SIGTERM)
        let stopDeadline = Date().addingTimeInterval(1.5)
        while isAlive && Date() < stopDeadline {
          Thread.sleep(forTimeInterval: 0.05)
        }
        if isAlive {
          _ = kill(pid, SIGKILL)
        }
      }
      process?.waitUntilExit()
      for _ in 0..<5 {
        if !FileManager.default.fileExists(atPath: profileDir.path) { break }
        if (try? FileManager.default.removeItem(at: profileDir)) != nil { break }
        Thread.sleep(forTimeInterval: 0.1)
      }
    }
  }

  private final class PendingLaunch: @unchecked Sendable {
    let profileDir: URL
    private let lock = NSLock()
    private let cleanupLock = NSLock()
    private var app: NSRunningApplication?
    private var abandoned = false
    private var promoted = false
    let semaphore = DispatchSemaphore(value: 0)

    init(profileDir: URL) { self.profileDir = profileDir }

    func complete(with running: NSRunningApplication?) {
      lock.lock()
      let shouldKill = abandoned
      if !shouldKill { app = running }
      lock.unlock()
      semaphore.signal()
      if shouldKill, let running, running.processIdentifier > 0 {
        cleanupLock.lock()
        ActiveEntry.terminatePID(running.processIdentifier, profileDir: profileDir)
        cleanupLock.unlock()
      }
    }

    func abandonAndCleanOnce() {
      cleanupLock.lock()
      defer { cleanupLock.unlock() }
      lock.lock()
      let wasPromoted = promoted
      abandoned = true
      let running = app
      app = nil
      lock.unlock()
      guard !wasPromoted else { return }
      if let running, running.processIdentifier > 0 {
        ActiveEntry.terminatePID(running.processIdentifier, profileDir: profileDir)
      }
    }

    func takeForPromotion() -> NSRunningApplication? {
      lock.lock()
      defer { lock.unlock() }
      guard !abandoned, !promoted, let running = app, running.processIdentifier > 0 else {
        return nil
      }
      promoted = true
      app = nil
      return running
    }
  }

  private final class ActiveProcessRegistry: @unchecked Sendable {
    static let shared = ActiveProcessRegistry()
    private let lock = NSLock()
    private var entries: [UUID: ActiveEntry] = [:]
    private var pendingLaunches: [UUID: PendingLaunch] = [:]
    private var shuttingDown = false

    func registerPending(id: UUID, pending: PendingLaunch) -> Bool {
      lock.lock()
      defer { lock.unlock() }
      guard !shuttingDown else { return false }
      pendingLaunches[id] = pending
      return true
    }

    /// Atomically swaps a completed pending launch into `entries` with no unregistered gap.
    func promotePending(id: UUID, pending: PendingLaunch) -> ActiveEntry? {
      lock.lock()
      defer { lock.unlock() }
      guard !shuttingDown, pendingLaunches[id] === pending,
        let running = pending.takeForPromotion()
      else {
        return nil
      }
      let entry = ActiveEntry(
        pid: running.processIdentifier, process: nil, runningApp: running,
        profileDir: pending.profileDir)
      entries[id] = entry
      pendingLaunches.removeValue(forKey: id)
      return entry
    }

    func abandonAndUnregisterPending(id: UUID, pending: PendingLaunch) {
      pending.abandonAndCleanOnce()
      lock.lock()
      if pendingLaunches[id] === pending { pendingLaunches.removeValue(forKey: id) }
      lock.unlock()
    }

    func register(
      id: UUID, pid: pid_t, process: Process?, runningApp: NSRunningApplication?, profileDir: URL
    ) -> ActiveEntry? {
      let entry = ActiveEntry(
        pid: pid, process: process, runningApp: runningApp, profileDir: profileDir)
      lock.lock()
      if shuttingDown {
        lock.unlock()
        entry.stopAndCleanOnce()
        return nil
      }
      entries[id] = entry
      lock.unlock()
      return entry
    }

    func cleanAndUnregister(id: UUID, entry: ActiveEntry) {
      entry.stopAndCleanOnce()
      lock.lock()
      if entries[id] === entry { entries.removeValue(forKey: id) }
      lock.unlock()
    }

    func terminate(id: UUID) {
      lock.lock()
      let pending = pendingLaunches[id]
      lock.unlock()
      if let pending { abandonAndUnregisterPending(id: id, pending: pending) }
      // Read `entries` only after abandoning `pending` so any entry promoted in between is caught.
      lock.lock()
      let entry = entries[id]
      lock.unlock()
      if let entry { cleanAndUnregister(id: id, entry: entry) }
    }

    func terminateAll() {
      lock.lock()
      shuttingDown = true
      let pendingSnapshot = Array(pendingLaunches)
      lock.unlock()
      for (id, pending) in pendingSnapshot { abandonAndUnregisterPending(id: id, pending: pending) }
      lock.lock()
      let entrySnapshot = Array(entries)
      lock.unlock()
      for (id, entry) in entrySnapshot { cleanAndUnregister(id: id, entry: entry) }
    }
  }

  static func terminateActive(for id: UUID) {
    ActiveProcessRegistry.shared.terminate(id: id)
  }

  static func terminateAllActive() {
    ActiveProcessRegistry.shared.terminateAll()
  }

  private static func launchAndRegisterEdgeApp(
    bundleURL: URL, arguments: [String], requestID: UUID, profileDir: URL, deadline: Date,
    isCancelled: @escaping @Sendable () -> Bool
  ) throws -> ActiveEntry {
    let config = NSWorkspace.OpenConfiguration()
    config.createsNewApplicationInstance = true
    config.activates = false
    config.hides = true
    config.addsToRecentItems = false
    config.arguments = arguments

    let pending = PendingLaunch(profileDir: profileDir)
    guard !isCancelled(),
      ActiveProcessRegistry.shared.registerPending(id: requestID, pending: pending)
    else { throw EdgeAuthError.cancelled }
    var promoted = false
    defer {
      if !promoted {
        ActiveProcessRegistry.shared.abandonAndUnregisterPending(id: requestID, pending: pending)
      }
    }

    NSWorkspace.shared.openApplication(at: bundleURL, configuration: config) { running, _ in
      pending.complete(with: running)
    }

    let launchDeadline = min(deadline, Date().addingTimeInterval(10))
    while Date() < launchDeadline {
      if isCancelled() { throw EdgeAuthError.cancelled }
      if pending.semaphore.wait(timeout: .now() + 0.1) == .success {
        guard !isCancelled(),
          let entry = ActiveProcessRegistry.shared.promotePending(id: requestID, pending: pending)
        else {
          throw isCancelled() ? EdgeAuthError.cancelled : EdgeAuthError.launchFailed
        }
        promoted = true
        return entry
      }
    }
    throw isCancelled() ? EdgeAuthError.cancelled : EdgeAuthError.launchFailed
  }

  static func acquireToken(
    loginHint: String,
    requestID: UUID = UUID(),
    executablePath: String = defaultExecutablePath,
    timeout: TimeInterval = 35,
    isCancelled: @escaping @Sendable () -> Bool = { false }
  ) throws -> EdgeToken {
    if isCancelled() { throw EdgeAuthError.cancelled }
    let executable = try verifiedExecutable(at: executablePath)
    let targetURL = try copilotURL(loginHint: loginHint)
    let profileDir = FileManager.default.temporaryDirectory.appendingPathComponent(
      "oc-edge-\(UUID().uuidString)", isDirectory: true)
    try FileManager.default.createDirectory(
      at: profileDir, withIntermediateDirectories: true,
      attributes: [.posixPermissions: 0o700])
    var launchedEntry: ActiveEntry?
    defer {
      if let entry = launchedEntry {
        ActiveProcessRegistry.shared.cleanAndUnregister(id: requestID, entry: entry)
      } else {
        try? FileManager.default.removeItem(at: profileDir)
      }
    }

    let arguments = [
      "--headless=new",
      "--remote-debugging-port=0",
      "--user-data-dir=\(profileDir.path)",
      "--no-first-run",
      "--no-default-browser-check",
      "--disable-sync",
      "--disable-component-update",
      "--disable-background-networking",
      "--deny-permission-prompts",
      "--use-fake-device-for-media-stream",
      "about:blank",
    ]
    let deadline = Date().addingTimeInterval(timeout)
    let entry: ActiveEntry
    if let bundleURL = verifiedAppBundle(for: executable) {
      // Launch via LaunchServices so macOS attributes Edge's TCC checks to com.microsoft.edgemac
      // rather than People.app (preventing App Management / camera / microphone attribution).
      entry = try launchAndRegisterEdgeApp(
        bundleURL: bundleURL, arguments: arguments, requestID: requestID, profileDir: profileDir,
        deadline: deadline, isCancelled: isCancelled)
    } else {
      let process = Process()
      process.executableURL = executable
      process.arguments = arguments
      process.standardInput = FileHandle.nullDevice
      process.standardOutput = FileHandle.nullDevice
      process.standardError = FileHandle.nullDevice
      do {
        try process.run()
      } catch {
        throw EdgeAuthError.launchFailed
      }
      guard
        let registered = ActiveProcessRegistry.shared.register(
          id: requestID, pid: process.processIdentifier, process: process, runningApp: nil,
          profileDir: profileDir)
      else { throw EdgeAuthError.cancelled }
      entry = registered
    }
    launchedEntry = entry

    let portFile = profileDir.appendingPathComponent("DevToolsActivePort")
    var port: Int?
    let portDeadline = min(deadline, Date().addingTimeInterval(10))
    while Date() < portDeadline {
      if isCancelled() { throw EdgeAuthError.cancelled }
      if !entry.isAlive { throw EdgeAuthError.launchFailed }
      if let text = try? String(contentsOf: portFile, encoding: .utf8),
        let parsed = parseDevToolsActivePort(text)
      {
        port = parsed.port
        break
      }
      Thread.sleep(forTimeInterval: 0.1)
    }
    guard let debugPort = port else { throw EdgeAuthError.cdpUnavailable }

    let config = URLSessionConfiguration.ephemeral
    config.httpShouldSetCookies = false
    config.requestCachePolicy = .reloadIgnoringLocalAndRemoteCacheData
    config.connectionProxyDictionary = [:]
    let session = URLSession(configuration: config)
    defer { session.invalidateAndCancel() }

    guard
      let pageWS = discoverPageWebSocket(
        port: debugPort, session: session, deadline: deadline, isCancelled: isCancelled)
    else {
      if isCancelled() { throw EdgeAuthError.cancelled }
      throw EdgeAuthError.cdpUnavailable
    }

    return try runCDPSession(
      wsURL: pageWS, targetURL: targetURL, loginHint: loginHint, session: session,
      deadline: deadline, isCancelled: isCancelled)
  }

  private static func discoverPageWebSocket(
    port: Int, session: URLSession, deadline: Date, isCancelled: @escaping @Sendable () -> Bool
  ) -> URL? {
    final class FoundBox: @unchecked Sendable {
      private let lock = NSLock()
      private var value: URL?
      func set(_ url: URL) {
        lock.lock()
        value = url
        lock.unlock()
      }
      func get() -> URL? {
        lock.lock()
        defer { lock.unlock() }
        return value
      }
    }
    guard let listURL = URL(string: "http://127.0.0.1:\(port)/json/list") else { return nil }
    let listDeadline = min(deadline, Date().addingTimeInterval(5))
    while Date() < listDeadline {
      if isCancelled() { return nil }
      let semaphore = DispatchSemaphore(value: 0)
      let box = FoundBox()
      let task = session.dataTask(with: listURL) { data, _, _ in
        defer { semaphore.signal() }
        guard let data,
          let targets = try? JSONSerialization.jsonObject(with: data) as? [[String: Any]]
        else { return }
        for target in targets {
          guard target["type"] as? String == "page",
            let raw = target["webSocketDebuggerUrl"] as? String,
            let url = URL(string: raw),
            url.scheme == "ws",
            url.host == "127.0.0.1" || url.host == "localhost",
            url.user == nil, url.password == nil,
            url.port == port,
            url.path.hasPrefix("/devtools/page/")
          else { continue }
          box.set(url)
          return
        }
      }
      task.resume()
      if semaphore.wait(timeout: .now() + 1.5) == .timedOut {
        task.cancel()
      }
      if let found = box.get() { return found }
      Thread.sleep(forTimeInterval: 0.1)
    }
    return nil
  }

  private static func runCDPSession(
    wsURL: URL, targetURL: URL, loginHint: String, session: URLSession,
    deadline: Date, isCancelled: @escaping @Sendable () -> Bool
  ) throws -> EdgeToken {
    final class State: @unchecked Sendable {
      let lock = NSLock()
      let done = DispatchSemaphore(value: 0)
      var nextId = 1
      var tokenRequests = Set<String>()
      var bodyCalls = Set<Int>()
      var result: Result<EdgeToken, EdgeAuthError>?

      func finish(_ value: Result<EdgeToken, EdgeAuthError>) {
        lock.lock()
        let first = result == nil
        if first { result = value }
        lock.unlock()
        if first { done.signal() }
      }

      func nextCommandId() -> Int {
        lock.lock()
        defer { lock.unlock() }
        let id = nextId
        nextId += 1
        return id
      }
    }

    let state = State()
    let task = session.webSocketTask(with: wsURL)
    task.maximumMessageSize = 4 * 1024 * 1024
    task.resume()
    defer { task.cancel(with: .normalClosure, reason: nil) }

    func sendCommand(_ method: String, params: [String: Any] = [:], trackBody: Bool = false) {
      let id = state.nextCommandId()
      if trackBody {
        state.lock.lock()
        state.bodyCalls.insert(id)
        state.lock.unlock()
      }
      let payload: [String: Any] = ["id": id, "method": method, "params": params]
      guard let data = try? JSONSerialization.data(withJSONObject: payload),
        let text = String(data: data, encoding: .utf8)
      else { return }
      task.send(.string(text)) { _ in }
    }

    func receiveNext() {
      task.receive { outcome in
        switch outcome {
        case .failure:
          state.finish(.failure(isCancelled() ? .cancelled : .cdpUnavailable))
        case .success(let message):
          let data: Data
          switch message {
          case .string(let text): data = Data(text.utf8)
          case .data(let raw): data = raw
          @unknown default: data = Data()
          }
          if let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
            if let method = json["method"] as? String,
              let params = json["params"] as? [String: Any]
            {
              if method == "Network.responseReceived",
                let reqId = params["requestId"] as? String,
                let response = params["response"] as? [String: Any],
                let status = response["status"] as? Int, status == 200,
                let url = response["url"] as? String, isTokenEndpointURL(url)
              {
                state.lock.lock()
                state.tokenRequests.insert(reqId)
                state.lock.unlock()
              } else if method == "Network.loadingFinished",
                let reqId = params["requestId"] as? String
              {
                state.lock.lock()
                let match = state.tokenRequests.remove(reqId) != nil
                state.lock.unlock()
                if match {
                  sendCommand(
                    "Network.getResponseBody", params: ["requestId": reqId], trackBody: true)
                }
              }
            } else if let id = json["id"] as? Int,
              let res = json["result"] as? [String: Any],
              let body = res["body"] as? String
            {
              state.lock.lock()
              let tracked = state.bodyCalls.remove(id) != nil
              state.lock.unlock()
              if tracked {
                let encoded = res["base64Encoded"] as? Bool ?? false
                let bodyData = encoded ? (Data(base64Encoded: body) ?? Data()) : Data(body.utf8)
                let now = UInt64(Date().timeIntervalSince1970)
                if let token = parseGraphTokenResponse(bodyData, now: now, loginHint: loginHint) {
                  state.finish(.success(token))
                  return
                }
              }
            }
          }
          state.lock.lock()
          let finished = state.result != nil
          state.lock.unlock()
          if !finished { receiveNext() }
        }
      }
    }

    receiveNext()
    sendCommand("Page.enable")
    sendCommand("Network.enable")
    sendCommand("Page.navigate", params: ["url": targetURL.absoluteString])

    while Date() < deadline {
      if isCancelled() {
        state.finish(.failure(.cancelled))
        break
      }
      if state.done.wait(timeout: .now() + 0.1) == .success {
        break
      }
    }
    if isCancelled() { throw EdgeAuthError.cancelled }
    state.lock.lock()
    let finalResult = state.result ?? .failure(.signInTimedOut)
    state.lock.unlock()
    return try finalResult.get()
  }
}

extension UInt64 {
  fileprivate func saturatingAdd(_ other: UInt64) -> UInt64 {
    let (sum, overflow) = addingReportingOverflow(other)
    return overflow ? UInt64.max : sum
  }
}
