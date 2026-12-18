import Foundation
import LocalAuthentication
import Security

enum AuthMode: String, Equatable, Sendable {
  case broker
  case edge

  static func parse(infoDictionary: [String: Any]) throws -> AuthMode {
    guard let raw = infoDictionary["CompanionAuthMode"] else { return .broker }
    guard let value = raw as? String else { throw WorkerError.configuration }
    switch value {
    case "", "broker": return .broker
    case "edge": return .edge
    default: throw WorkerError.configuration
    }
  }
}

struct DiscoveredAccount: Decodable, Equatable, Identifiable, Sendable {
  let username: String
  let displayName: String
  let tenant: String
  var id: String { username.lowercased() }
}

struct DiscoveredAccountsReply: Decodable, Equatable, Sendable {
  let version: Int
  let accounts: [DiscoveredAccount]
}

struct EdgeToken: Sendable {
  let accessToken: String
  let expiresAt: UInt64
  let loginHint: String

  func isFresh(now: UInt64 = UInt64(Date().timeIntervalSince1970)) -> Bool {
    expiresAt > now && expiresAt - now >= 120
  }
}

enum EdgeAuthError: Error, Equatable, Sendable {
  case edgeNotInstalled
  case accountRequired
  case invalidHint
  case launchFailed
  case cdpUnavailable
  case signInTimedOut
  case tokenNotFound
  case cancelled

  var message: String {
    switch self {
    case .edgeNotInstalled:
      return "Microsoft Edge is required for Edge sign-in. Download Microsoft Edge and try again."
    case .accountRequired:
      return "Choose a Microsoft 365 account to sign in with Microsoft Edge."
    case .invalidHint:
      return "Enter a valid work email address to sign in."
    case .launchFailed:
      return "Microsoft Edge could not start in headless mode. Try again."
    case .cdpUnavailable:
      return "Could not connect to Microsoft Edge for sign-in. Try again."
    case .signInTimedOut:
      return "Microsoft Edge sign-in timed out. Check your network or switch account and try again."
    case .tokenNotFound:
      return
        "Microsoft Edge did not return a Microsoft Graph token. Check your account and try again."
    case .cancelled:
      return "Sign-in cancelled."
    }
  }
}

/// Stores the selected `login_hint` UPN in the shared Data Protection Keychain.
struct EdgeAuthStore: Sendable {
  let keychainGroup: String
  let service: String
  private let account = "edge-login-hint"

  static func configured(bundle: Bundle = .main) -> Self? {
    guard let keychain = bundle.object(forInfoDictionaryKey: "CompanionKeychainGroup") as? String,
      !keychain.isEmpty, !keychain.contains("$(")
    else { return nil }
    return Self(keychainGroup: keychain, service: keychain + ".people-v1")
  }

  func readHint() -> String? {
    let context = LAContext()
    context.interactionNotAllowed = true
    var query: [String: Any] = [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: service,
      kSecAttrAccount as String: account,
      kSecUseAuthenticationContext as String: context,
      kSecReturnData as String: true,
      kSecMatchLimit as String: kSecMatchLimitOne,
    ]
    #if !OPENCOMPANION_LOCAL_DEV_KEYCHAIN
      query[kSecAttrAccessGroup as String] = keychainGroup
      query[kSecUseDataProtectionKeychain as String] = true
    #endif
    var result: CFTypeRef?
    let status = SecItemCopyMatching(query as CFDictionary, &result)
    guard status == errSecSuccess, let data = result as? Data,
      let value = String(data: data, encoding: .utf8),
      EdgeCDP.isValidLoginHint(value)
    else { return nil }
    return value
  }

  func saveHint(_ hint: String) throws {
    let trimmed = hint.trimmingCharacters(in: .whitespacesAndNewlines)
    guard EdgeCDP.isValidLoginHint(trimmed) else { throw EdgeAuthError.invalidHint }
    clearHint()
    let context = LAContext()
    context.interactionNotAllowed = true
    var attributes: [String: Any] = [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: service,
      kSecAttrAccount as String: account,
      kSecUseAuthenticationContext as String: context,
      kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
      kSecAttrSynchronizable as String: false,
      kSecValueData as String: Data(trimmed.utf8),
    ]
    #if !OPENCOMPANION_LOCAL_DEV_KEYCHAIN
      attributes[kSecAttrAccessGroup as String] = keychainGroup
      attributes[kSecUseDataProtectionKeychain as String] = true
    #endif
    let status = SecItemAdd(attributes as CFDictionary, nil)
    guard status == errSecSuccess else { throw SnapshotError.keychain(status) }
  }

  func clearHint() {
    let context = LAContext()
    context.interactionNotAllowed = true
    var query: [String: Any] = [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: service,
      kSecAttrAccount as String: account,
      kSecUseAuthenticationContext as String: context,
    ]
    #if !OPENCOMPANION_LOCAL_DEV_KEYCHAIN
      query[kSecAttrAccessGroup as String] = keychainGroup
      query[kSecUseDataProtectionKeychain as String] = true
    #endif
    _ = SecItemDelete(query as CFDictionary)
  }
}

/// Thread-safe in-memory token cache so detail and photo calls avoid relaunching Edge.
final class EdgeTokenCache: @unchecked Sendable {
  static let shared = EdgeTokenCache()
  private let lock = NSLock()
  private let acquireLock = NSLock()
  private var cached: EdgeToken?
  private var epoch: UInt64 = 0

  func current(for loginHint: String, now: UInt64 = UInt64(Date().timeIntervalSince1970))
    -> EdgeToken?
  {
    lock.lock()
    defer { lock.unlock() }
    guard let token = cached, token.loginHint.caseInsensitiveCompare(loginHint) == .orderedSame,
      token.isFresh(now: now)
    else { return nil }
    return token
  }

  func store(_ token: EdgeToken) {
    lock.lock()
    cached = token
    lock.unlock()
  }

  func invalidate() {
    lock.lock()
    cached = nil
    epoch &+= 1
    lock.unlock()
  }

  /// Stores `token` only if no invalidation happened since `expectedEpoch`.
  @discardableResult
  func storeIfCurrent(_ token: EdgeToken, expectedEpoch: UInt64) -> Bool {
    lock.lock()
    defer { lock.unlock() }
    guard epoch == expectedEpoch else { return false }
    cached = token
    return true
  }

  func currentEpoch() -> UInt64 {
    lock.lock()
    defer { lock.unlock() }
    return epoch
  }

  /// Reuses a fresh token or runs at most one headless Edge sign-in at a time.
  func acquire(
    loginHint: String,
    requestID: UUID = UUID(),
    executablePath: String = EdgeCDP.defaultExecutablePath,
    timeout: TimeInterval = 35,
    isCancelled: @escaping @Sendable () -> Bool = { false }
  ) throws -> EdgeToken {
    if let fresh = current(for: loginHint) { return fresh }
    acquireLock.lock()
    defer { acquireLock.unlock() }
    if isCancelled() { throw EdgeAuthError.cancelled }
    if let fresh = current(for: loginHint) { return fresh }
    let startEpoch = currentEpoch()
    let token = try EdgeCDP.acquireToken(
      loginHint: loginHint, requestID: requestID, executablePath: executablePath, timeout: timeout,
      isCancelled: isCancelled)
    guard !isCancelled(), storeIfCurrent(token, expectedEpoch: startEpoch) else {
      throw EdgeAuthError.cancelled
    }
    return token
  }
}
