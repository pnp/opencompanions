import AppKit
import Darwin
import Foundation
import SwiftUI
import WidgetKit

@main
enum PeopleApp {
  private static func resolveCLIHint() throws -> String? {
    let request = WorkerRequest()
    guard try request.authMode() == .edge else { return nil }
    guard EdgeCDP.isInstalled() else { throw PeopleWorkerError.edgeRequired }
    if let arg = CommandLine.arguments.first(where: { $0.hasPrefix("--hint=") }) {
      let value = String(arg.dropFirst("--hint=".count))
      guard EdgeCDP.isValidLoginHint(value) else { throw EdgeAuthError.invalidHint }
      return value
    }
    if let saved = EdgeAuthStore.configured()?.readHint() {
      return saved
    }
    let discovered: [DiscoveredAccount]
    do {
      discovered = try request.discoverAccounts()
    } catch WorkerError.configuration {
      throw WorkerError.configuration
    } catch WorkerError.invalidArtifact {
      throw WorkerError.invalidArtifact
    } catch WorkerError.cancelled {
      throw WorkerError.cancelled
    } catch WorkerError.timedOut {
      throw WorkerError.timedOut
    } catch {
      discovered = []
    }
    if discovered.count == 1 {
      return discovered[0].username
    }
    throw PeopleWorkerError.accountSelectionRequired
  }

  @MainActor
  static func main() {
    signal(SIGPIPE, SIG_IGN)
    if CommandLine.arguments.contains("--check-photos") {
      do {
        try checkPhotos()
        exit(0)
      } catch {
        print("{\"photo_check\":\"failed\"}")
        exit(2)
      }
    }
    if CommandLine.arguments.contains("--check-details") {
      do {
        let hint = try resolveCLIHint()
        let snapshot = try WorkerRequest().run(loginHint: hint)
        guard let person = snapshot.people.first(where: { !$0.email.isEmpty }) else {
          throw SnapshotError.invalidData
        }
        let request = try PersonaRequest(snapshot: snapshot, person: person)
        for section in [PersonaSection.organization, .files] {
          let reply = try WorkerRequest().runDetails(request, section: section, loginHint: hint)
          let count = reply.organization?.reports.count ?? reply.files?.items.count ?? 0
          print(
            "{\"section\":\"\(section.rawValue)\",\"status\":\"\(reply.status.rawValue)\",\"count\":\(count)}"
          )
          guard reply.status == .ready else { throw SnapshotError.invalidData }
        }
        exit(0)
      } catch PeopleWorkerError.edgeRequired {
        print("{\"persona_check\":\"edge_not_installed\"}")
        exit(2)
      } catch PeopleWorkerError.accountSelectionRequired {
        print("{\"persona_check\":\"account_selection_required\"}")
        exit(2)
      } catch WorkerError.diagnostic(let failure) {
        print(
          "{\"persona_check\":\"failed\",\"stage\":\"\(failure.stage.rawValue)\",\"code\":\(failure.code)}"
        )
        exit(2)
      } catch WorkerError.timedOut {
        print("{\"persona_check\":\"timed_out\"}")
        exit(2)
      } catch {
        print("{\"persona_check\":\"failed\"}")
        exit(2)
      }
    }
    if CommandLine.arguments.contains("--refresh-only") {
      do {
        let hint = try resolveCLIHint()
        let store = try SharedStore.configured()
        let snapshot = try refreshHome(store: store, loginHint: hint)
        print("{\"refresh\":\"passed\",\"people_count\":\(snapshot.people.count)}")
        exit(0)
      } catch PeopleWorkerError.edgeRequired {
        print("{\"refresh\":\"edge_not_installed\"}")
        exit(2)
      } catch PeopleWorkerError.accountSelectionRequired {
        print("{\"refresh\":\"account_selection_required\"}")
        exit(2)
      } catch SnapshotError.staleRefresh {
        print("{\"refresh\":\"superseded\"}")
        exit(2)
      } catch WorkerError.diagnostic(let failure) {
        print(
          "{\"refresh\":\"failed\",\"stage\":\"\(failure.stage.rawValue)\",\"code\":\(failure.code)}"
        )
        exit(2)
      } catch WorkerError.timedOut {
        print("{\"refresh\":\"timed_out\"}")
        exit(2)
      } catch WorkerError.helperExit(let code) {
        print("{\"refresh\":\"native_worker_failed\",\"code\":\(code)}")
        exit(2)
      } catch SnapshotError.keychain(let code) {
        print("{\"refresh\":\"keychain_failed\",\"code\":\(code)}")
        exit(2)
      } catch {
        print("{\"refresh\":\"failed\"}")
        exit(2)
      }
    }
    let application = NSApplication.shared
    let delegate = PeopleAppDelegate()
    application.delegate = delegate
    application.setActivationPolicy(.accessory)
    application.run()
    withExtendedLifetime(delegate) {}
  }

  private static func checkPhotos() throws {
    let hint = try resolveCLIHint()
    let store = try SharedStore.configured()
    let snapshot = try refreshHome(store: store, loginHint: hint)
    guard let person = snapshot.people.first(where: { !$0.email.isEmpty }) else {
      throw SnapshotError.invalidData
    }
    let input = try PersonaRequest(snapshot: snapshot, person: person, section: .photo)
    let photoTicket = try store.detailTicket(account: snapshot.accountKey)
    let reply = try WorkerRequest().runDetails(input, section: .photo, loginHint: hint)
    guard reply.status == .ready, let photo = reply.photo else { throw SnapshotError.invalidData }
    let data = try photo.decoded()
    _ = try store.writePhoto(
      CachedPhoto(address: person.email, fetched: reply.refreshed, data: data),
      person: person, for: photoTicket)
    guard let cache = try store.readPhotos(account: snapshot.accountKey),
      let entry = cache.entries[person.key(in: snapshot)], entry.data == data, entry.isFresh()
    else { throw SnapshotError.invalidData }
    print(
      "{\"photo_check\":\"passed\",\"photo_bytes\":\(data?.count ?? 0),\"missing\":\(photo.missing)}"
    )
  }

  private static func refreshHome(store: SharedStore, loginHint: String?) throws -> PeopleSnapshot {
    let worker = WorkerRequest()
    let result = try PeopleRefreshCoordinator.refresh(
      store: store, account: nil, force: true, fetch: { try worker.run(loginHint: loginHint) },
      cancelled: { worker.isCancelled }, publish: { try worker.whileActive($0) })
    switch result.outcome {
    case .inFlight: throw PeopleRefreshError.inFlight
    case .peerUnavailable: throw PeopleRefreshError.peerUnavailable
    default: break
    }
    guard let snapshot = result.resources?.snapshot else { throw SnapshotError.staleRefresh }
    if result.didFetch { WidgetCenter.shared.reloadTimelines(ofKind: "OpenCompanionPeople") }
    return snapshot
  }
}

@MainActor
final class PeopleAppDelegate: NSObject, NSApplicationDelegate, NSWindowDelegate {
  private let model = PeopleModel()
  private var window: NSWindow?
  private var statusItem: NSStatusItem?
  private var presentingAlert = false

  func applicationDidFinishLaunching(_ notification: Notification) {
    let menu = NSMenu()
    let item = NSMenuItem()
    let applicationMenu = NSMenu()
    applicationMenu.addItem(
      withTitle: "Quit People", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
    item.submenu = applicationMenu
    menu.addItem(item)
    let editItem = NSMenuItem()
    let editMenu = NSMenu(title: "Edit")
    editMenu.addItem(withTitle: "Cut", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
    editMenu.addItem(withTitle: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
    editMenu.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
    editMenu.addItem(
      withTitle: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
    editItem.submenu = editMenu
    menu.addItem(editItem)
    NSApp.mainMenu = menu
    let status = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
    if let button = status.button {
      button.image = NSImage(systemSymbolName: "person.2.fill", accessibilityDescription: "People")
      button.toolTip = "People"
      button.target = self
      button.action = #selector(statusClicked(_:))
      button.sendAction(on: [.leftMouseUp, .rightMouseUp])
    }
    statusItem = status
    show()
  }

  // Dismissal keeps People resident. Reopen checks the shared cache before
  // deciding whether a background refresh is needed.
  @objc private func statusClicked(_ sender: NSStatusBarButton) {
    let event = NSApp.currentEvent
    if event?.type == .rightMouseUp || event?.modifierFlags.contains(.control) == true {
      let menu = NSMenu()
      let open = menu.addItem(
        withTitle: "Open People", action: #selector(openFromMenu), keyEquivalent: "")
      open.target = self
      menu.addItem(.separator())
      menu.addItem(
        withTitle: "Quit People", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q"
      )
      menu.popUp(positioning: nil, at: NSPoint(x: 0, y: sender.bounds.height + 4), in: sender)
    } else if CompanionWindow.shouldHideOnToggle(window) {
      hide()
    } else {
      show()
    }
  }

  @objc private func openFromMenu() { show() }

  private func hide() {
    window?.orderOut(nil)
  }

  private func show() {
    model.reopen()
    if window == nil {
      let view = PeopleView(
        model: model,
        dismiss: { [weak self] in self?.hide() },
        quit: { NSApp.terminate(nil) },
        clear: { [weak self] in self?.clearCache() }
      )
      let window = NSWindow(
        contentRect: NSRect(x: 0, y: 0, width: 390, height: 560),
        styleMask: [.titled, .closable, .fullSizeContentView],
        backing: .buffered, defer: false
      )
      CompanionWindow.configure(window)
      window.title = "People"
      window.titleVisibility = .hidden
      window.titlebarAppearsTransparent = true
      window.isReleasedWhenClosed = false
      window.contentView = NSHostingView(rootView: view)
      window.delegate = self
      window.center()
      self.window = window
    }
    CompanionWindow.present(window)
  }

  private func clearCache() {
    presentingAlert = true
    defer { presentingAlert = false }
    let alert = NSAlert()
    alert.messageText = "Clear the local People cache?"
    alert.informativeText =
      "This removes cached people and profile photos shared with Files and the People widget. It does not sign out Company Portal."
    alert.addButton(withTitle: "Cancel")
    alert.addButton(withTitle: "Clear cache")
    if alert.runModal() == .alertSecondButtonReturn { model.clear() }
  }

  func application(_ application: NSApplication, open urls: [URL]) {
    show()
    for url in urls { model.route(url) }
  }

  func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool
  {
    show()
    return true
  }

  func applicationDidResignActive(_ notification: Notification) {
    if !presentingAlert { hide() }
  }

  func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { false }

  func applicationWillTerminate(_ notification: Notification) {
    model.cancel()
    EdgeCDP.terminateAllActive()
  }
}
