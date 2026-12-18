import Foundation

struct PeopleAuthentication: Sendable {
  var mode: @Sendable () throws -> AuthMode = { .broker }
  var readHint: @Sendable () -> String? = { nil }
  var saveHint: @Sendable (String) throws -> Void = { _ in }
  var clearHint: @Sendable () -> Void = {}
  var edgeInstalled: @Sendable () -> Bool = { false }
  var hasToken: @Sendable (String) -> Bool = { _ in false }
  var invalidateToken: @Sendable () -> Void = {}

  static func live() -> Self {
    let store = EdgeAuthStore.configured()
    return Self(
      mode: { try AuthMode.parse(infoDictionary: Bundle.main.infoDictionary ?? [:]) },
      readHint: { store?.readHint() },
      saveHint: { hint in
        guard let store else { throw SnapshotError.missingConfiguration }
        try store.saveHint(hint)
      },
      clearHint: { store?.clearHint() },
      edgeInstalled: { EdgeCDP.isInstalled() },
      hasToken: { EdgeTokenCache.shared.current(for: $0) != nil },
      invalidateToken: { EdgeTokenCache.shared.invalidate() })
  }
}

extension PeopleModel {
  enum RefreshOutcome {
    case snapshot(PeopleRefreshResult, String?)
    case pickAccount([DiscoveredAccount])
    case promptManualAccount
  }

  func acceptRefreshOutcome(_ outcome: RefreshOutcome) throws -> PeopleRefreshResult? {
    switch outcome {
    case .pickAccount(let accounts):
      accountPickerAccounts = accounts
      message = EdgeAuthError.accountRequired.message
    case .promptManualAccount:
      manualAccountPrompt = true
      message = EdgeAuthError.accountRequired.message
    case .snapshot(let result, let hint):
      if let hint {
        if activeEdgeHint == nil { try dependencies.authentication.saveHint(hint) }
        activeEdgeHint = hint
      }
      return result
    }
    return nil
  }

  nonisolated static func discoverAccountsIfAvailable(with task: any PeopleWorker) throws
    -> [DiscoveredAccount]
  {
    do {
      return try task.discoverAccounts()
    } catch WorkerError.configuration {
      throw WorkerError.configuration
    } catch WorkerError.invalidArtifact {
      throw WorkerError.invalidArtifact
    } catch WorkerError.cancelled {
      throw WorkerError.cancelled
    } catch WorkerError.timedOut {
      throw WorkerError.timedOut
    } catch {
      return []
    }
  }

  func synchronizeAuthentication() -> Bool {
    do {
      let mode = try dependencies.authentication.mode()
      let hint = mode == .edge ? dependencies.authentication.readHint() : nil
      guard mode != authenticationMode || hint?.lowercased() != activeEdgeHint?.lowercased()
      else { return true }
      authenticationMode = mode
      activeEdgeHint = hint
      try resetAuthenticationCache()
      message = "Authentication changed. Refresh to reconnect."
    } catch {
      dropAccount()
      message = "The authentication settings or shared cache are unavailable."
    }
    return false
  }

  private func resetAuthenticationCache() throws {
    let previous = snapshot
    dropAccount()
    dependencies.authentication.invalidateToken()
    accountPickerAccounts = nil
    manualAccountPrompt = false
    edgeInstallRequired = false
    query = ""
    guard let store else { throw SnapshotError.missingConfiguration }
    let state = try store.peopleRefreshState()
    guard
      state.snapshot?.accountKey == nil
        || state.snapshot?.accountKey == previous?.accountKey
    else { throw SnapshotError.staleRefresh }
    let ticket =
      try state.snapshot.map { try store.peopleTicket(for: $0) }
      ?? store.beginPeopleRefresh(matching: state)
    try store.clear(for: ticket)
    dependencies.reloadWidgets()
  }

  @discardableResult
  func selectEdgeAccount(_ username: String) -> Bool {
    guard isEdgeMode else { return false }
    let hint = username.trimmingCharacters(in: .whitespacesAndNewlines)
    guard EdgeCDP.isValidLoginHint(hint) else {
      message = EdgeAuthError.invalidHint.message
      return false
    }
    do {
      if activeEdgeHint?.caseInsensitiveCompare(hint) != .orderedSame {
        try resetAuthenticationCache()
      } else {
        cancel()
      }
      try dependencies.authentication.saveHint(hint)
      activeEdgeHint = hint
      accountPickerAccounts = nil
      manualAccountPrompt = false
      edgeInstallRequired = false
      dependencies.authentication.invalidateToken()
      refresh()
      return true
    } catch {
      message = "Could not change the selected account. Reopen and try again."
      return false
    }
  }

  func switchEdgeAccount() {
    guard isEdgeMode else { return }
    do {
      try resetAuthenticationCache()
      dependencies.authentication.clearHint()
      activeEdgeHint = nil
      refresh(forceAccountPicker: true)
    } catch {
      message = "Could not change the selected account. Reopen and try again."
    }
  }
}
