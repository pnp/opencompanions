import AppKit
import Foundation
import SwiftUI
import WidgetKit

@MainActor
final class PeopleModel: ObservableObject {
  @Published var snapshot: PeopleSnapshot?
  @Published var query = ""
  @Published var selectedKey: String?
  @Published var refreshing = false
  @Published var authorized = false
  @Published var message = "Connecting to Microsoft 365"
  @Published var detailSection = PersonaSection.overview
  @Published var details: PersonaReply?
  @Published var detailsLoading = false
  @Published var detailMessage: String?
  @Published var photos: PhotoCache?
  @Published var photoStatus: String?
  @Published var edgeInstallRequired = false
  @Published var accountPickerAccounts: [DiscoveredAccount]?
  @Published var manualAccountPrompt = false
  private var photoRequest: (any PeopleWorker)?
  private var photoQueue: [(PersonRecord, PersonaRequest)] = []
  private var photoAttempts = Set<String>()
  private var photoGeneration = 0
  private var photoBackoff: Date?
  private var detailRequest: (any PeopleWorker)?
  private var detailGeneration = 0
  private var detailTicket: RefreshTicket?
  private var relatedPerson: PersonRecord?
  private var selectionTicket: RefreshTicket?
  private var history: [PersonRecord] = []
  private var detailCache: [String: (PersonaReply, RefreshTicket)] = [:]
  private var request: (any PeopleWorker)?
  private var generation = 0
  let dependencies: PeopleDependencies
  var store: (any PeopleStore)? { dependencies.store }
  var activeEdgeHint: String?
  var authenticationMode: AuthMode?
  var isEdgeMode: Bool { authenticationMode == .edge }
  var resolvedEdgeHint: String? { isEdgeMode ? activeEdgeHint : nil }
  private var authorizationTicket: RefreshTicket?
  private var displayTicket: RefreshTicket?
  private var refreshControl: PeopleRefreshControl?
  private var verification: (any PeopleWorker)?
  private var verificationGeneration = 0
  private var automaticallyRefresh = true
  private var rejectedAccounts = Set<String>()
  @Published private(set) var verifying = false

  init(dependencies: PeopleDependencies = .live()) {
    self.dependencies = dependencies
    authenticationMode = try? dependencies.authentication.mode()
    activeEdgeHint = isEdgeMode ? dependencies.authentication.readHint() : nil
    do {
      guard let store else { throw SnapshotError.missingConfiguration }
      if let cached = try store.read() {
        let cachedPhotos = try PhotoCache.readOptional {
          try store.readPhotos(account: cached.accountKey)
        }
        let ticket = try store.peopleTicket(for: cached)
        snapshot = cached
        photos = cachedPhotos
        displayTicket = ticket
        message = "Cached people"
      }
    } catch {
      message = "The shared cache is unavailable. Try again."
    }
  }

  var homeIsStale: Bool {
    guard let snapshot else { return true }
    return !PeopleCachePolicy.isFresh(snapshot, now: dependencies.now())
  }

  func reopen() {
    guard synchronizeAuthentication() else { return }
    do {
      guard let store else { throw SnapshotError.missingConfiguration }
      let persisted = try store.read()
      if let account = persisted?.accountKey, rejectedAccounts.contains(account) {
        dropAccount()
        message = "Work account changed. Clear the local cache to reconnect."
        return
      }
      let previous = snapshot
      let persistedTicket = try persisted.map { try store.peopleTicket(for: $0) }
      let ownerChanged = previous?.accountKey != persisted?.accountKey
      let changed =
        ownerChanged || previous?.refreshed != persisted?.refreshed
        || previous?.people != persisted?.people
      let activeTicket = refreshControl?.ticket
      let invalidRequest = try activeTicket.map { try !store.isCurrent($0) } ?? false
      let invalidAuthorization = try authorizationTicket.map { try !store.isCurrent($0) } ?? false
      let ownRefresh = refreshing && (activeTicket == nil || !invalidRequest)
      let invalidDisplay =
        !ownRefresh && (displayTicket.map { $0.revision != persistedTicket?.revision } ?? false)
      if changed || invalidRequest || invalidAuthorization || invalidDisplay { cancel() }
      cancelVerification()
      authorized = false
      authorizationTicket = nil
      snapshot = persisted
      displayTicket = persistedTicket
      photos = try persisted.flatMap { value in
        try PhotoCache.readOptional { try store.readPhotos(account: value.accountKey) }
      }
      if ownerChanged || selected == nil { selectedKey = nil }
      if persisted == nil, previous != nil {
        automaticallyRefresh = false
        message = "The shared cache was cleared. Refresh to reconnect."
        return
      }
      if automaticallyRefresh && (snapshot == nil || homeIsStale) {
        refresh(force: false)
      } else if snapshot != nil && !refreshing {
        message = "Cached people"
      }
    } catch {
      cancel()
      snapshot = nil
      photos = nil
      selectedKey = nil
      message = "The shared cache is unavailable. Try again."
    }
  }

  var people: [PersonRecord] {
    guard let snapshot else { return [] }
    let text = query.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !text.isEmpty else { return snapshot.people }
    return snapshot.people.filter { person in
      [person.name, person.title, person.email, person.department]
        .contains(where: { $0.localizedStandardContains(text) })
    }
  }

  var selected: PersonRecord? {
    guard let snapshot, let selectedKey else { return nil }
    if let relatedPerson, relatedPerson.key(in: snapshot) == selectedKey { return relatedPerson }
    return snapshot.people.first { $0.key(in: snapshot) == selectedKey }
  }

  var backLabel: String { history.isEmpty ? "Back to people" : "Back to previous profile" }

  func refresh(force: Bool = true, forceAccountPicker: Bool = false) {
    guard synchronizeAuthentication() else { return }
    guard !refreshing else { return }
    automaticallyRefresh = true
    cancelVerification()
    cancelPhotos()
    resetDetails()
    detailCache.removeAll()
    relatedPerson = nil
    selectionTicket = nil
    history.removeAll()
    edgeInstallRequired = false
    accountPickerAccounts = nil
    manualAccountPrompt = false
    generation += 1
    let current = generation
    let task = dependencies.worker()
    guard let store else {
      authorized = false
      authorizationTicket = nil
      message = "The shared cache is unavailable. Try again."
      return
    }
    let control = PeopleRefreshControl()
    refreshControl = control
    let account = snapshot?.accountKey
    let now = dependencies.now()
    request = task
    refreshing = true
    authorized = false
    authorizationTicket = nil
    let savedHint = forceAccountPicker ? nil : self.resolvedEdgeHint
    let edgeMode = self.isEdgeMode
    let authentication = dependencies.authentication
    if edgeMode {
      if let savedHint {
        message =
          authentication.hasToken(savedHint)
          ? "Refreshing securely" : "Signing in with Microsoft Edge…"
      } else {
        message = "Checking available accounts…"
      }
    } else {
      message = "Refreshing securely"
    }
    DispatchQueue.global(qos: .userInitiated).async { [weak self] in
      let result = Result<RefreshOutcome, Error> {
        var hint = savedHint
        if edgeMode {
          guard authentication.edgeInstalled() else { throw PeopleWorkerError.edgeRequired }
          if hint == nil {
            let discovered = try Self.discoverAccountsIfAvailable(with: task)
            if !forceAccountPicker && discovered.count == 1 {
              let single = discovered[0].username
              hint = single
              DispatchQueue.main.async { [weak self] in
                guard let self, self.generation == current, self.refreshing else { return }
                self.message = "Signing in with Microsoft Edge…"
              }
            } else if !discovered.isEmpty {
              return .pickAccount(discovered)
            } else {
              return .promptManualAccount
            }
          }
        }
        let refreshed = try PeopleRefreshCoordinator.refresh(
          store: store, account: account, force: force, now: now,
          fetch: { try task.run(loginHint: hint) },
          cancelled: { task.isCancelled }, control: control,
          publish: { try task.whileActive($0) })
        return .snapshot(refreshed, hint)
      }
      DispatchQueue.main.async { [weak self] in
        guard let self, self.generation == current else { return }
        self.request = nil
        self.refreshControl = nil
        self.refreshing = false
        do {
          guard let refreshed = try self.acceptRefreshOutcome(result.get()) else { return }
          guard let resources = refreshed.resources else {
            if let previous = self.snapshot, let persisted = try store.read(),
              previous.accountKey == persisted.accountKey
            {
              self.displayTicket = try store.peopleTicket(for: persisted)
              self.snapshot = persisted
              self.message =
                refreshed.inFlight
                ? "Cached people. Another companion is refreshing."
                : "Cached people. The other refresh did not produce fresh data."
            } else if refreshed.inFlight {
              self.message = "Another companion is refreshing people. Reopen to check."
            } else {
              self.dropAccount()
              self.message = "No shared people are available. Refresh to try again."
            }
            return
          }
          guard try store.isCurrent(resources.ticket) else { throw SnapshotError.staleRefresh }
          let value = resources.snapshot
          let acceptedTicket = resources.ticket
          if !refreshed.didFetch, self.rejectedAccounts.contains(value.accountKey) {
            self.dropAccount()
            self.message = "Work account changed. Clear the local cache to reconnect."
            return
          }
          self.snapshot = value
          self.photos = resources.photos
          self.authorizationTicket = refreshed.didFetch ? acceptedTicket : nil
          self.displayTicket = acceptedTicket
          self.authorized = refreshed.didFetch
          if refreshed.didFetch { self.rejectedAccounts.removeAll() }
          if self.selected == nil { self.selectedKey = nil }
          switch refreshed.outcome {
          case .fetched, .freshCache, .peerRefresh:
            self.message = value.people.isEmpty ? "No relevant people yet" : "Up to date"
          case .inFlight:
            self.message = "Cached people. Another companion is refreshing."
          case .peerUnavailable:
            self.message = "Cached people. The other refresh did not produce fresh data."
          }
          if refreshed.didFetch {
            self.dependencies.reloadWidgets()
            for person in value.people.prefix(8) { self.loadPhoto(person) }
          }
        } catch SnapshotError.staleRefresh {
          self.dropAccount()
          self.message = "A newer refresh or cache clear superseded this request."
        } catch SnapshotError.coordination {
          self.message = "The shared cache is busy or unavailable. Try refreshing again."
        } catch SnapshotError.accountChanged {
          self.dropAccount(rejecting: control.ticket?.account ?? account)
          self.message = "Work account changed. Clear the local cache to reconnect."
        } catch SnapshotError.keychain(let code) {
          self.message = "Secure storage unavailable (\(code))."
        } catch PeopleWorkerError.edgeRequired {
          self.edgeInstallRequired = true
          self.message = EdgeAuthError.edgeNotInstalled.message
        } catch PeopleWorkerError.accountSelectionRequired {
          self.manualAccountPrompt = true
          self.message = EdgeAuthError.accountRequired.message
        } catch PeopleWorkerError.edgeSignIn(let failure) {
          self.message = failure.message
        } catch WorkerError.diagnostic(let failure) {
          if failure.ownerChanged {
            self.dropAccount(rejecting: control.ticket?.account ?? account)
          }
          self.message = failure.message
        } catch WorkerError.timedOut {
          self.message = "People refresh timed out. Try again."
        } catch WorkerError.helperExit(let code) {
          self.message = "People refresh failed (worker \(code)). The cause was not reported."
        } catch WorkerError.invalidArtifact {
          self.message = "The native auth files are missing or changed. Rebuild the test package."
        } catch WorkerError.configuration {
          self.message = "This build is missing its approved authentication configuration."
        } catch WorkerError.cancelled {
          self.message = "Refresh cancelled"
        } catch is CancellationError {
          self.message = "Refresh cancelled"
        } catch {
          self.message = "Unable to refresh. Cached data is unchanged."
        }
      }
    }
  }

  func cancel() {
    cancelVerification()
    cancelPhotos()
    resetDetails()
    detailCache.removeAll()
    relatedPerson = nil
    selectionTicket = nil
    history.removeAll()
    generation += 1
    refreshControl?.cancel()
    request?.cancel(dueToTimeout: false)
    request = nil
    refreshing = false
    authorized = false
    authorizationTicket = nil
    refreshControl = nil
  }

  func dropAccount(rejecting account: String? = nil) {
    if let account { rejectedAccounts.insert(account) }
    automaticallyRefresh = false
    cancel()
    snapshot = nil
    displayTicket = nil
    photos = nil
    selectedKey = nil
  }

  func clear() {
    let expectedAccount = snapshot?.accountKey ?? refreshControl?.ticket?.account
    cancel()
    dependencies.authentication.invalidateToken()
    dependencies.authentication.clearHint()
    activeEdgeHint = nil
    edgeInstallRequired = false
    accountPickerAccounts = nil
    manualAccountPrompt = false
    do {
      guard let store else { throw SnapshotError.missingConfiguration }
      let state = try store.peopleRefreshState()
      if let owner = state.snapshot?.accountKey {
        guard expectedAccount.map({ $0 == owner }) ?? true,
          expectedAccount != nil || rejectedAccounts.isEmpty || rejectedAccounts.contains(owner)
        else { throw SnapshotError.staleRefresh }
      }
      let ticket =
        try state.snapshot.map { try store.peopleTicket(for: $0) }
        ?? store.beginPeopleRefresh(matching: state)
      try store.clear(for: ticket)
      automaticallyRefresh = false
      rejectedAccounts.removeAll()
      snapshot = nil
      displayTicket = nil
      photos = nil
      selectedKey = nil
      query = ""
      message = "Local cache cleared. Refresh to reconnect."
      dependencies.reloadWidgets()
    } catch SnapshotError.staleRefresh {
      dropAccount()
      message = "The shared cache changed. Reopen before clearing it."
    } catch {
      message = "The local cache could not be cleared."
    }
  }

  func select(_ person: PersonRecord) {
    guard let snapshot, snapshot.people.contains(person) else { return }
    resetDetails()
    relatedPerson = nil
    selectionTicket = nil
    history.removeAll()
    selectedKey = person.key(in: snapshot)
    verifySelection()
  }

  func verifySelected() { verifySelection() }

  func photo(for person: PersonRecord) -> Data? {
    guard let snapshot else { return nil }
    return photos?.photo(for: person, in: snapshot, now: dependencies.now())
  }

  private func cancelPhotos() {
    photoGeneration += 1
    photoRequest?.cancel(dueToTimeout: false)
    photoRequest = nil
    photoQueue.removeAll()
    photoAttempts.removeAll()
    photoBackoff = nil
    photoStatus = nil
  }

  func loadPhoto(_ person: PersonRecord) {
    guard authorized, authorizationTicket != nil, let snapshot,
      photoBackoff.map({ $0 <= dependencies.now() }) ?? true,
      authorizationIsCurrent()
    else { return }
    let key = person.key(in: snapshot)
    if photos?.accountKey == snapshot.accountKey, let cached = photos?.entries[key],
      cached.address == person.email, cached.isFresh(now: dependencies.now())
    {
      return
    }
    guard !photoAttempts.contains(key), photoQueue.count < 32 else { return }
    let organization = details?.organization
    let directory =
      relatedPerson == person || organization?.manager == person
      || organization?.reports.contains(person) == true
    guard
      let input = try? PersonaRequest(
        snapshot: snapshot, person: person, section: .photo,
        directoryID: directory ? person.id : nil)
    else { return }
    photoAttempts.insert(key)
    if selected?.id == person.id {
      photoQueue.insert((person, input), at: 0)
    } else {
      photoQueue.append((person, input))
    }
    nextPhoto()
  }

  private enum PhotoFailure: Error {
    case unavailable(DetailStatus)
    case storage
  }

  private func nextPhoto() {
    guard photoRequest == nil, !photoQueue.isEmpty, let store, let snapshot else { return }
    let (person, input) = photoQueue.removeFirst()
    let task = dependencies.worker()
    photoRequest = task
    let generation = photoGeneration
    let hint = resolvedEdgeHint
    DispatchQueue.global(qos: .utility).async { [weak self] in
      let result = Result {
        let ticket = try store.peopleTicket(for: snapshot)
        let reply = try task.runDetails(input, section: .photo, loginHint: hint)
        guard reply.status == .ready, let photo = reply.photo else {
          throw PhotoFailure.unavailable(reply.status)
        }
        let entry = CachedPhoto(
          address: person.email, fetched: reply.refreshed, data: try photo.decoded())
        return (entry, ticket)
      }
      DispatchQueue.main.async { [weak self] in
        guard let self, self.photoGeneration == generation,
          self.snapshot?.accountKey == snapshot.accountKey
        else { return }
        self.photoRequest = nil
        do {
          let (entry, ticket) = try result.get()
          do {
            try task.whileActive {
              self.photos = try store.writePhoto(entry, person: person, for: ticket)
            }
          } catch SnapshotError.staleRefresh {
            throw SnapshotError.staleRefresh
          } catch {
            throw PhotoFailure.storage
          }
        } catch PhotoFailure.unavailable(let status) {
          if [.permissionRequired, .signInRequired, .throttled].contains(status) {
            self.photoStatus = "Photos: " + status.message
            self.photoBackoff = self.dependencies.now().addingTimeInterval(300)
            self.photoQueue.removeAll()
          }
        } catch PhotoFailure.storage {
          self.photoStatus =
            "Photo storage is unavailable. Try refreshing, or clear the local cache."
          self.photoBackoff = self.dependencies.now().addingTimeInterval(300)
          self.photoQueue.removeAll()
        } catch PeopleWorkerError.edgeRequired {
          self.edgeInstallRequired = true
          self.photoStatus = "Photos: " + EdgeAuthError.edgeNotInstalled.message
          self.photoBackoff = self.dependencies.now().addingTimeInterval(300)
          self.photoQueue.removeAll()
        } catch PeopleWorkerError.edgeSignIn(let failure) {
          self.photoStatus = "Photos: " + failure.message
          self.photoBackoff = self.dependencies.now().addingTimeInterval(300)
          self.photoQueue.removeAll()
        } catch PeopleWorkerError.accountSelectionRequired {
          self.photoStatus = "Photos: " + EdgeAuthError.accountRequired.message
          self.photoBackoff = self.dependencies.now().addingTimeInterval(300)
          self.photoQueue.removeAll()
        } catch WorkerError.timedOut {
          self.photoStatus = "Photos timed out. Try refreshing later."
          self.photoBackoff = self.dependencies.now().addingTimeInterval(300)
          self.photoQueue.removeAll()
        } catch WorkerError.diagnostic(let failure) {
          self.photoStatus = "Photos: " + failure.message
          if failure.ownerChanged {
            self.dropAccount(rejecting: snapshot.accountKey)
            self.message = failure.message
          }
          self.photoBackoff = self.dependencies.now().addingTimeInterval(300)
          self.photoQueue.removeAll()
        } catch SnapshotError.staleRefresh {
          self.dropAccount()
        } catch {
          self.photoStatus = "Some profile photos are unavailable. Initials are shown."
        }
        if self.photoQueue.isEmpty {
          self.dependencies.reloadWidgets()
        } else {
          self.nextPhoto()
        }
      }
    }
  }

  private func resetDetails() {
    detailGeneration += 1
    detailRequest?.cancel(dueToTimeout: false)
    detailRequest = nil
    details = nil
    detailsLoading = false
    detailMessage = nil
    detailTicket = nil
    detailSection = .overview
  }

  func back() {
    cancelVerification()
    resetDetails()
    guard let snapshot, let previous = history.popLast() else {
      relatedPerson = nil
      selectionTicket = nil
      selectedKey = nil
      return
    }
    relatedPerson = snapshot.people.contains(previous) ? nil : previous
    selectedKey = previous.key(in: snapshot)
  }

  func selectSection(_ section: PersonaSection, retry: Bool = false) {
    guard synchronizeAuthentication() else { return }
    guard PersonaSection.tabs.contains(section) else { return }
    resetDetails()
    detailSection = section
    guard section != .overview else { return }
    guard authorized, authorizationIsCurrent(), let snapshot, let person = selected, let store
    else {
      detailMessage = "Select the profile again to verify your work account."
      return
    }
    guard
      let input = try? PersonaRequest(
        snapshot: snapshot, person: person, section: section, directoryID: relatedPerson?.id)
    else {
      detailMessage = "This person has no supported directory email address."
      return
    }
    let key = snapshot.accountKey + "\0" + person.id + "\0" + person.email + "\0" + section.rawValue
    if !retry, let (reply, ticket) = detailCache[key],
      dependencies.now().timeIntervalSince1970 - Double(reply.refreshed) < 300,
      (try? store.isCurrent(ticket)) == true
    {
      details = reply
      detailTicket = ticket
      return
    }
    let task = dependencies.worker()
    let generation = detailGeneration
    let hint = resolvedEdgeHint
    detailRequest = task
    detailsLoading = true
    DispatchQueue.global(qos: .userInitiated).async { [weak self] in
      let result = Result {
        let ticket = try store.peopleTicket(for: snapshot)
        let reply = try task.runDetails(input, section: section, loginHint: hint)
        guard try store.isCurrent(ticket) else { throw SnapshotError.staleRefresh }
        return (reply, ticket)
      }
      DispatchQueue.main.async { [weak self] in
        guard let self, self.detailGeneration == generation,
          self.snapshot?.accountKey == snapshot.accountKey, self.selected?.id == person.id,
          self.selected?.email == person.email, self.detailSection == section
        else { return }
        self.detailsLoading = false
        self.detailRequest = nil
        do {
          let (reply, ticket) = try result.get()
          guard !task.isCancelled else { throw WorkerError.cancelled }
          guard try store.isCurrent(ticket) else { throw SnapshotError.staleRefresh }
          self.details = reply
          self.detailTicket = ticket
          if reply.status == .ready {
            if self.detailCache.count >= 32 { self.detailCache.removeAll() }
            self.detailCache[key] = (reply, ticket)
          }
        } catch SnapshotError.staleRefresh {
          self.dropAccount()
          self.detailMessage = "The account or shared cache changed. Refresh People."
        } catch PeopleWorkerError.edgeRequired {
          self.edgeInstallRequired = true
          self.detailMessage = EdgeAuthError.edgeNotInstalled.message
        } catch PeopleWorkerError.edgeSignIn(let failure) {
          self.detailMessage = failure.message
        } catch WorkerError.diagnostic(let failure) {
          self.detailMessage = failure.message
          if failure.ownerChanged {
            self.dropAccount(rejecting: snapshot.accountKey)
            self.message = failure.message
          }
        } catch WorkerError.timedOut {
          self.detailMessage = "The detail request timed out. Try again."
        } catch WorkerError.helperExit(let code) {
          self.detailMessage =
            "The detail request failed (worker \(code)). The cause was not reported."
        } catch WorkerError.cancelled {
          self.detailMessage = "The detail request was cancelled."
        } catch {
          self.detailMessage = "These details could not be loaded. Try again."
        }
      }
    }
  }

  private func detailsAreCurrent() -> Bool {
    guard authorized, authorizationIsCurrent(), let ticket = detailTicket, let store,
      (try? store.isCurrent(ticket)) == true
    else {
      details = nil
      detailMessage = "The shared cache changed. Refresh People."
      return false
    }
    return true
  }

  func selectRelated(_ person: PersonRecord) {
    guard let organization = details?.organization,
      organization.manager == person || organization.reports.contains(person),
      detailsAreCurrent(), let snapshot, let current = selected, history.count < 20
    else { return }
    history.append(current)
    let ticket = detailTicket
    resetDetails()
    relatedPerson = person
    selectionTicket = ticket
    selectedKey = person.key(in: snapshot)
    loadPhoto(person)
  }

  func openFile(_ file: RelatedFile) {
    guard details?.files?.items.contains(where: { $0.id == file.id && $0.url == file.url }) == true,
      detailsAreCurrent(), let value = file.url, RelatedFile.isAllowedURL(value),
      let url = URL(string: value)
    else { return }
    verifySelection(opening: url, detail: detailTicket)
  }

  func route(_ url: URL) {
    guard let parts = URLComponents(url: url, resolvingAgainstBaseURL: false),
      parts.scheme == "opencompanion-people", parts.query == nil, parts.fragment == nil,
      parts.user == nil, parts.password == nil, parts.port == nil
    else { return }
    cancelVerification()
    resetDetails()
    relatedPerson = nil
    selectionTicket = nil
    history.removeAll()
    if parts.host == "home", parts.path.isEmpty || parts.path == "/" {
      selectedKey = nil
    } else if parts.host == "person" {
      let key = String(parts.path.dropFirst())
      if key.range(of: #"^[a-f0-9]{64}$"#, options: .regularExpression) != nil {
        if let snapshot, let person = snapshot.people.first(where: { $0.key(in: snapshot) == key })
        {
          select(person)
        }
      }
    }
  }

  func open(_ value: String?) {
    guard authorized, authorizationIsCurrent(), let person = selected,
      let value, value == person.chatURL || value == person.mailURL,
      PeopleSnapshot.isAllowedAction(value),
      let url = URL(string: value)
    else { return }
    if relatedPerson != nil {
      guard let selectionTicket, let store, (try? store.isCurrent(selectionTicket)) == true else {
        message = "The shared cache changed. Refresh People."
        authorized = false
        return
      }
    }
    verifySelection(opening: url)
  }

  private func authorizationIsCurrent() -> Bool {
    guard let authorizationTicket, let store,
      (try? store.isCurrent(authorizationTicket)) == true
    else {
      dropAccount()
      message = "The account or shared cache changed. Refresh People."
      return false
    }
    return true
  }

  private func cancelVerification() {
    verificationGeneration += 1
    verification?.cancel(dueToTimeout: false)
    verification = nil
    verifying = false
  }

  private func verifySelection(opening url: URL? = nil, detail: RefreshTicket? = nil) {
    guard synchronizeAuthentication() else { return }
    cancelVerification()
    authorized = false
    authorizationTicket = nil
    guard !refreshing, let snapshot, let person = selected, let store else { return }
    let ticket: RefreshTicket
    do {
      ticket = try store.peopleTicket(for: snapshot)
      if let detail, try !store.isCurrent(detail) { throw SnapshotError.staleRefresh }
    } catch {
      dropAccount()
      message = "The shared cache changed or is unavailable. Refresh People."
      return
    }
    let task = dependencies.worker()
    verification = task
    verifying = true
    message = "Verifying your work account"
    let current = verificationGeneration
    let hint = resolvedEdgeHint
    DispatchQueue.global(qos: .userInitiated).async { [weak self] in
      let result = Result { try task.verifyOwner(loginHint: hint) }
      DispatchQueue.main.async { [weak self] in
        guard let self, self.verificationGeneration == current,
          self.snapshot?.accountKey == snapshot.accountKey, self.selected == person
        else { return }
        self.verification = nil
        self.verifying = false
        do {
          let owner = try result.get()
          guard !task.isCancelled else { throw WorkerError.cancelled }
          guard owner.accountKey == snapshot.accountKey else { throw SnapshotError.accountChanged }
          guard try store.isCurrent(ticket) else { throw SnapshotError.staleRefresh }
          self.authorizationTicket = ticket
          self.authorized = true
          self.rejectedAccounts.removeAll()
          self.message = "Work account verified"
          if let url { self.dependencies.open(url) }
          self.loadPhoto(person)
        } catch SnapshotError.accountChanged {
          self.dropAccount(rejecting: snapshot.accountKey)
          self.message = "Work account changed. Clear the local cache to reconnect."
        } catch SnapshotError.staleRefresh {
          self.dropAccount()
          self.message = "The shared cache changed. Refresh People."
        } catch PeopleWorkerError.edgeRequired {
          self.edgeInstallRequired = true
          self.message = EdgeAuthError.edgeNotInstalled.message
        } catch PeopleWorkerError.accountSelectionRequired {
          self.manualAccountPrompt = true
          self.message = EdgeAuthError.accountRequired.message
        } catch PeopleWorkerError.edgeSignIn(let failure) {
          self.message = failure.message
        } catch WorkerError.diagnostic(let failure) {
          if failure.ownerChanged { self.dropAccount(rejecting: snapshot.accountKey) }
          self.message = failure.message
        } catch {
          self.message = "Your work account could not be verified. Select the profile to try again."
        }
      }
    }
  }
}
