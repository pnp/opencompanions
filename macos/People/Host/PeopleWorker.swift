import Foundation

enum PeopleWorkerError: Error {
  case edgeRequired
  case accountSelectionRequired
  case edgeSignIn(EdgeAuthError)
}

extension WorkerRequest {
  func authMode() throws -> AuthMode {
    try AuthMode.parse(infoDictionary: bundle.infoDictionary ?? [:])
  }

  func discoverAccounts() throws -> [DiscoveredAccount] {
    let data = try runFrame(arguments: ["--accounts"], requestBody: nil)
    let reply = try JSONDecoder().decode(DiscoveredAccountsReply.self, from: data)
    guard reply.version == 1, reply.accounts.count <= 64,
      reply.accounts.allSatisfy({ EdgeCDP.isValidLoginHint($0.username) }),
      Set(reply.accounts.map(\.id)).count == reply.accounts.count
    else { throw WorkerError.invalidFrame }
    return reply.accounts
  }

  private func resolveEdgeToken(loginHint: String?) throws -> WorkerToken {
    guard let hint = loginHint, EdgeCDP.isValidLoginHint(hint) else {
      throw PeopleWorkerError.accountSelectionRequired
    }
    let requestID = id
    try onCancel { EdgeCDP.terminateActive(for: requestID) }
    do {
      let token = try EdgeTokenCache.shared.acquire(
        loginHint: hint, requestID: id, timeout: max(deadline, 35),
        isCancelled: { self.isCancelled })
      guard !isCancelled else { throw WorkerError.cancelled }
      return WorkerToken(accessToken: token.accessToken, expiresAt: token.expiresAt)
    } catch EdgeAuthError.edgeNotInstalled {
      throw PeopleWorkerError.edgeRequired
    } catch EdgeAuthError.cancelled {
      throw WorkerError.cancelled
    } catch let error as EdgeAuthError {
      throw PeopleWorkerError.edgeSignIn(error)
    }
  }

  private func peopleFrame(_ argument: String, loginHint: String?, body: Data? = nil) throws
    -> Data
  {
    let mode = try authMode()
    let token = mode == .edge ? try resolveEdgeToken(loginHint: loginHint) : nil
    do {
      return try runFrame(
        arguments: token == nil ? [argument] : [argument, "--token-stdin"],
        requestBody: body, suppliedToken: token)
    } catch WorkerError.diagnostic(let failure)
      where mode == .edge && failure.invalidatesEdgeToken
    {
      EdgeTokenCache.shared.invalidate()
      throw WorkerError.diagnostic(failure)
    }
  }

  func run() throws -> PeopleSnapshot { try run(loginHint: nil) }

  func run(loginHint: String?) throws -> PeopleSnapshot {
    try PeopleSnapshot.decode(peopleFrame("--snapshot", loginHint: loginHint))
  }

  func verifyOwner() throws -> PeopleSnapshot { try verifyOwner(loginHint: nil) }

  func verifyOwner(loginHint: String?) throws -> PeopleSnapshot {
    let value = try PeopleSnapshot.decode(
      peopleFrame("--people-verify", loginHint: loginHint))
    guard value.people.isEmpty else { throw WorkerError.invalidFrame }
    return value
  }

  func runDetails(_ request: PersonaRequest, section: PersonaSection) throws -> PersonaReply {
    try runDetails(request, section: section, loginHint: nil)
  }

  func runDetails(_ request: PersonaRequest, section: PersonaSection, loginHint: String?) throws
    -> PersonaReply
  {
    guard section != .overview else { throw WorkerError.configuration }
    let body = try JSONEncoder().encode(request)
    let data = try peopleFrame("--" + section.rawValue, loginHint: loginHint, body: body)
    let reply = try JSONDecoder().decode(PersonaReply.self, from: data).validated(
      for: request, section: section)
    if try authMode() == .edge,
      reply.status == .signInRequired
        || reply.organization?.managerStatus == .signInRequired
        || reply.organization?.reportsStatus == .signInRequired
    {
      EdgeTokenCache.shared.invalidate()
    }
    return reply
  }

  static func decodeFrame(_ bytes: Data) throws -> PeopleSnapshot {
    try PeopleSnapshot.decode(frameBody(bytes))
  }
}
