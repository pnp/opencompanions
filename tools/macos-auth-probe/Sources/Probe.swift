import AuthenticationServices
import Foundation
import MSAL

final class Probe {
  private let started = ProcessInfo.processInfo.systemUptime
  private let evidence = BrokerEvidence()
  private var application: MSALPublicClientApplication?
  private var graph: GraphRead?
  private var finished = false

  func start() {
    DispatchQueue.main.asyncAfter(deadline: .now() + 60) { [self] in
      finish("deadline_exceeded", exitCode: 2)
    }
    MSALGlobalConfig.loggerConfig.logLevel = .info
    MSALGlobalConfig.loggerConfig.setLogCallback { [evidence] _, message, containsPII in
      guard !containsPII, let message else { return }
      evidence.observe(message)
    }
    MSALGlobalConfig.telemetryConfig.piiEnabled = false
    MSALGlobalConfig.httpConfig.retryCount = 0
    MSALGlobalConfig.httpConfig.timeoutIntervalForRequest = 15

    guard let bundle = Bundle.main.bundleIdentifier,
      let client = Bundle.main.object(forInfoDictionaryKey: "ProbeClientID") as? String,
      UUID(uuidString: client) != nil,
      let authorityURL = URL(string: "https://login.microsoftonline.com/organizations")
    else {
      finish("invalid_bundle_configuration", exitCode: 2)
      return
    }
    let provider = ASAuthorizationSingleSignOnProvider(identityProvider: authorityURL)
    report("native_sso_readiness", fields: ["available": provider.canPerformAuthorization])
    guard provider.canPerformAuthorization else {
      finish("native_sso_unavailable", exitCode: 2)
      return
    }
    do {
      let authority = try MSALAADAuthority(url: authorityURL)
      let configuration = MSALPublicClientApplicationConfig(
        clientId: client, redirectUri: "msauth.\(bundle)://auth", authority: authority)
      // Use this probe's private cache, never an installed Microsoft app's cache.
      configuration.cacheConfig.keychainSharingGroup = bundle
      configuration.extendedLifetimeEnabled = false
      application = try MSALPublicClientApplication(configuration: configuration)
    } catch {
      fail("msal_configuration", error: error)
      return
    }
    let parameters = MSALAccountEnumerationParameters()
    parameters.returnOnlySignedInAccounts = false
    parameters.completionBlockQueue = .main
    application?.accountsFromDevice(for: parameters) { [self] accounts, error in
      guard let accounts else {
        fail("account_enumeration", error: error)
        return
      }
      report("account_enumeration", fields: ["count": accounts.count])
      guard accounts.count == 1, let account = accounts.first else {
        finish(
          accounts.isEmpty ? "sign_in_required" : "explicit_account_selection_required",
          exitCode: 2)
        return
      }
      acquire(account)
    }
  }

  private func acquire(_ account: MSALAccount) {
    let parameters = MSALSilentTokenParameters(
      scopes: ["https://graph.microsoft.com/.default"], account: account)
    parameters.forceRefresh = true
    parameters.allowUsingLocalCachedRtWhenSsoExtFailed = false
    parameters.completionBlockQueue = .main
    application?.acquireTokenSilent(with: parameters) { [self] result, error in
      report("native_broker_path", fields: ["silent_extension_flow_observed": evidence.observed])
      guard let result else {
        fail("silent_acquisition", error: error)
        return
      }
      guard evidence.observed else {
        finish("broker_route_not_proven", exitCode: 2)
        return
      }
      guard result.account.identifier == account.identifier,
        let expires = result.expiresOn, expires > Date(),
        !result.extendedLifeTimeToken,
        result.authenticationScheme.caseInsensitiveCompare("Bearer") == .orderedSame,
        !result.accessToken.isEmpty,
        let tenant = result.tenantProfile.tenantId, UUID(uuidString: tenant) != nil,
        let object = result.tenantProfile.identifier, UUID(uuidString: object) != nil
      else {
        finish("invalid_token_or_owner", exitCode: 2)
        return
      }
      report("native_token_acquired")
      readOwner(token: result.accessToken, object: object)
    }
  }

  private func readOwner(token: String, object: String) {
    graph = GraphRead(path: "/v1.0/me?$select=id", token: token) { [self] result in
      switch result {
      case .success(let data):
        guard let owner = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
          let id = owner["id"] as? String,
          id.caseInsensitiveCompare(object) == .orderedSame
        else {
          finish("graph_owner_mismatch", exitCode: 3)
          return
        }
        report("graph_owner_verified")
        readPeople(token: token)
      case .failure(let failure):
        report("graph_owner_failed", fields: failure.fields)
        finish("graph_owner_failed", exitCode: 3)
      }
    }
    graph?.start()
  }

  private func readPeople(token: String) {
    graph = GraphRead(
      path: "/v1.0/me/people?$top=3&$select=id,displayName", token: token
    ) { [self] result in
      switch result {
      case .success(let data):
        guard let body = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
          let people = body["value"] as? [[String: Any]], people.count <= 3,
          people.allSatisfy({ $0["id"] is String && $0["displayName"] is String })
        else {
          finish("invalid_people_response", exitCode: 3)
          return
        }
        report("graph_people_read", fields: ["count": people.count])
        finish("success", exitCode: 0)
      case .failure(let failure):
        report("graph_people_failed", fields: failure.fields)
        finish("graph_people_failed", exitCode: 3)
      }
    }
    graph?.start()
  }

  private func fail(_ stage: String, error: Error?) {
    report(stage, fields: sanitizedError(error))
    let error = error as NSError?
    let interaction =
      error?.domain == MSALErrorDomain
      && error?.code == MSALError.interactionRequired.rawValue
    finish(interaction ? "interaction_required_no_ui_started" : "\(stage)_failed", exitCode: 2)
  }

  private func report(_ stage: String, fields: [String: Any] = [:]) {
    var record = fields
    record["stage"] = stage
    record["elapsed_ms"] = Int((ProcessInfo.processInfo.systemUptime - started) * 1000)
    guard let data = try? JSONSerialization.data(withJSONObject: record, options: [.sortedKeys])
    else { return }
    FileHandle.standardOutput.write(data + Data([10]))
  }

  private func finish(_ status: String, exitCode: Int32) {
    guard !finished else { return }
    finished = true
    graph?.cancel()
    report("finished", fields: ["status": status])
    exit(exitCode)
  }
}

final class BrokerEvidence {
  private let lock = NSLock()
  private var silentExtension = false

  func observe(_ message: String) {
    // Pinned MSAL 2.18.1 source marker; never forward the original SDK message.
    if message.contains("Beginning silent broker extension flow.") {
      lock.lock()
      silentExtension = true
      lock.unlock()
    }
  }

  var observed: Bool {
    lock.lock()
    defer { lock.unlock() }
    return silentExtension
  }
}

func sanitizedError(_ error: Error?) -> [String: Any] {
  guard let error = error as NSError? else { return ["error": "missing_error"] }
  let domains = [
    MSALErrorDomain, NSURLErrorDomain, NSOSStatusErrorDomain, NSCocoaErrorDomain,
    "MSIDErrorDomain", "com.apple.AuthenticationServices.AuthorizationError",
    "com.apple.AppSSO.AuthorizationError",
  ]
  var result: [String: Any] = [
    "domain": domains.contains(error.domain) ? error.domain : "other",
    "code": error.code,
  ]
  if let code = error.userInfo[MSALInternalErrorCodeKey] as? NSNumber {
    result["internal_code"] = code.intValue
  }
  if let status = error.userInfo[MSALHTTPResponseCodeKey] as? NSNumber {
    result["http_status"] = status.intValue
  }
  let oauth = error.userInfo[MSALOAuthErrorKey] as? String
  if let oauth,
    [
      "invalid_grant", "invalid_client", "invalid_scope", "interaction_required",
      "consent_required", "unauthorized_client", "access_denied",
    ].contains(oauth)
  {
    result["oauth_error"] = oauth
  }
  var current: NSError? = error
  var codes = Set<String>()
  var terms = Set<String>()
  var underlying: [[String: Any]] = []
  for _ in 0..<4 {
    guard let item = current else { break }
    underlying.append([
      "domain": domains.contains(item.domain) ? item.domain : "other",
      "code": item.code,
    ])
    for value in item.userInfo.values {
      guard let text = value as? String else { continue }
      codes.formUnion(aadstsCodes(text))
      for term in [
        "signature", "keychain", "entitlement", "broker", "extension",
        "xpc", "redirect", "bundle", "team", "denied", "unsupported",
        "parameter", "connection", "registration",
      ] where text.lowercased().contains(term) {
        terms.insert(term)
      }
    }
    current = item.userInfo[NSUnderlyingErrorKey] as? NSError
  }
  if !codes.isEmpty { result["aadsts"] = codes.sorted() }
  if !terms.isEmpty { result["diagnostic_terms"] = terms.sorted() }
  if underlying.count > 1 { result["causes"] = underlying }
  return result
}

func aadstsCodes(_ text: String) -> [String] {
  guard let pattern = try? NSRegularExpression(pattern: #"\bAADSTS[0-9]{5,9}\b"#) else {
    return []
  }
  let range = NSRange(text.startIndex..., in: text)
  return pattern.matches(in: text, range: range).compactMap {
    Range($0.range, in: text).map { String(text[$0]) }
  }
}
