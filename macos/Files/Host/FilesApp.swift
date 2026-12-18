import AppKit
import Darwin
import SwiftUI
import WidgetKit

@main
enum FilesApp {
  @MainActor static func main() {
    signal(SIGPIPE, SIG_IGN)
    if CommandLine.arguments.contains("--check-people-cache") {
      do {
        guard let snapshot = try FilesStore.configured().read() else {
          throw SnapshotError.invalidData
        }
        let request = FilesRequest(
          query: "", kind: .all, offset: 0,
          tenant: snapshot.tenant, owner: snapshot.owner)
        let bytes = try WorkerRequest(deadline: 85).runFrame(
          arguments: ["--files-verify"], requestBody: request.encoded())
        _ = try FilesSnapshot.decodePage(bytes, request: request, smart: false)
        let people = try FilesPeopleCache.read(account: snapshot.accountKey)
        print(
          "{\"shared_people_cache\":\"\(people.isEmpty ? "miss" : "hit")\",\"count\":\(people.count)}"
        )
        exit(0)
      } catch {
        print("{\"shared_people_cache\":\"failed\"}")
        exit(2)
      }
    }
    if CommandLine.arguments.contains("--refresh-only") {
      do {
        let store = try FilesStore.configured()
        let previous = try store.read()
        let ticket = try store.beginRefresh()
        var request = FilesRequest(
          query: "", kind: .all, offset: 0,
          tenant: previous?.tenant, owner: previous?.owner)
        request.types = FileKind.documents
        request.showAll = false
        let data = try WorkerRequest(deadline: 85).runFrame(
          arguments: ["--files-search"], requestBody: request.encoded())
        let snapshot = try FilesSnapshot.decodePage(data, request: request, smart: false)
        try store.write(snapshot, for: ticket)
        WidgetCenter.shared.reloadTimelines(ofKind: "OpenCompanionFiles")
        print("{\"files_refresh\":\"passed\",\"count\":\(snapshot.files.count)}")
        exit(0)
      } catch WorkerError.diagnostic(let failure) {
        print(
          "{\"files_refresh\":\"failed\",\"stage\":\"\(failure.stage.rawValue)\",\"code\":\(failure.code)}"
        )
        exit(2)
      } catch {
        print("{\"files_refresh\":\"failed\"}")
        exit(2)
      }
    }
    if CommandLine.arguments.contains("--check-storage")
      || CommandLine.arguments.contains("--read-storage-fixture")
    {
      do {
        var store = try FilesStore.configured()
        store.namespace = "storage-probe"
        if CommandLine.arguments.contains("--check-storage") {
          try store.clear()
          let old = try store.beginRefresh()
          let current = try store.beginRefresh()
          do {
            try store.write(.preview, for: old)
            throw SnapshotError.invalidData
          } catch SnapshotError.staleRefresh {}
          try store.write(.preview, for: current)
          let selected = FilesSnapshot.preview.files[0]
          let replacement = FilesSnapshot(
            version: 1, tenant: FilesSnapshot.preview.tenant, owner: FilesSnapshot.preview.owner,
            refreshed: FilesSnapshot.preview.refreshed, query: "", kind: .all, offset: 0,
            source: "graph", more: false, files: [])
          try store.write(replacement, for: store.beginRefresh())
          do {
            _ = try store.detailTicket(account: replacement.accountKey) {
              $0.files.contains(selected)
            }
            throw SnapshotError.invalidData
          } catch SnapshotError.staleRefresh {}
          try store.write(.preview, for: store.beginRefresh())
        }
        guard try store.read()?.files.count == FilesSnapshot.preview.files.count else {
          throw SnapshotError.invalidData
        }
        print("{\"files_encrypted_storage\":\"passed\"}")
        exit(0)
      } catch {
        print("{\"files_encrypted_storage\":\"failed\"}")
        exit(2)
      }
    }
    let application = NSApplication.shared
    let delegate = FilesAppDelegate()
    application.delegate = delegate
    application.setActivationPolicy(.accessory)
    application.run()
    withExtendedLifetime(delegate) {}
  }
}

@MainActor
final class FilesAppDelegate: NSObject, NSApplicationDelegate, NSWindowDelegate {
  private let model = FilesModel()
  private var window: NSWindow?
  private var statusItem: NSStatusItem?

  func applicationDidFinishLaunching(_ notification: Notification) {
    PublicFileIcons.shared.onBatchCompletion = {
      WidgetCenter.shared.reloadTimelines(ofKind: "OpenCompanionFiles")
    }
    let main = NSMenu()
    let app = NSMenuItem()
    app.submenu = NSMenu()
    app.submenu?.addItem(
      withTitle: "Quit Files", action: #selector(NSApplication.terminate(_:)),
      keyEquivalent: "q")
    main.addItem(app)
    let edit = NSMenuItem()
    edit.submenu = NSMenu(title: "Edit")
    for (name, action, key) in [
      ("Cut", #selector(NSText.cut(_:)), "x"),
      ("Copy", #selector(NSText.copy(_:)), "c"),
      ("Paste", #selector(NSText.paste(_:)), "v"),
      ("Select All", #selector(NSText.selectAll(_:)), "a"),
    ] { edit.submenu?.addItem(withTitle: name, action: action, keyEquivalent: key) }
    main.addItem(edit)
    NSApp.mainMenu = main
    let status = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
    status.button?.image = NSImage(
      systemSymbolName: "doc.on.doc", accessibilityDescription: "Files")
    status.button?.target = self
    status.button?.action = #selector(toggle)
    statusItem = status
    show(reset: false)
    model.start()
  }

  func application(_ application: NSApplication, open urls: [URL]) {
    show(reset: false)
    for url in urls.prefix(1) { model.route(url) }
  }

  func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool
  {
    show(reset: !flag)
    return true
  }

  func applicationWillTerminate(_ notification: Notification) { model.shutdown() }
  func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { false }
  func windowShouldClose(_ sender: NSWindow) -> Bool {
    sender.orderOut(nil)
    return false
  }
  func applicationDidResignActive(_ notification: Notification) { window?.orderOut(nil) }

  @objc private func toggle() {
    if CompanionWindow.shouldHideOnToggle(window) { window?.orderOut(nil) } else { show() }
  }

  private func show(reset: Bool = true) {
    if reset && window != nil { model.reopen() }
    if window == nil {
      let window = NSWindow(
        contentRect: NSRect(x: 0, y: 0, width: 480, height: 580),
        styleMask: [.titled, .closable, .resizable, .fullSizeContentView],
        backing: .buffered, defer: false)
      CompanionWindow.configure(window)
      window.title = "Files"
      window.titleVisibility = .hidden
      window.titlebarAppearsTransparent = true
      window.isReleasedWhenClosed = false
      window.contentView = NSHostingView(
        rootView: FilesView(
          model: model,
          dismiss: { [weak self] in self?.window?.orderOut(nil) },
          quit: { NSApp.terminate(nil) }))
      window.delegate = self
      window.center()
      self.window = window
    }
    CompanionWindow.present(window)
    model.focusRequest = UUID()
  }
}
