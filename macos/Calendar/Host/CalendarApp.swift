import AppKit
import Darwin
import SwiftUI

#if !CALENDAR_TESTS
  @main
  enum CalendarApp {
    @MainActor static func main() {
      signal(SIGPIPE, SIG_IGN)
      if let code = CalendarDiagnostics.run(arguments: CommandLine.arguments) { exit(code) }
      let application = NSApplication.shared
      let delegate = CalendarAppDelegate()
      application.delegate = delegate
      application.setActivationPolicy(.accessory)
      application.run()
      withExtendedLifetime(delegate) {}
    }
  }
#endif

@MainActor
final class CalendarAppDelegate: NSObject, NSApplicationDelegate, NSWindowDelegate {
  private let model = CalendarModel()
  private var window: NSWindow?
  private var statusItem: NSStatusItem?
  private var clock: Timer?
  private var started = false

  func applicationDidFinishLaunching(_ notification: Notification) {
    installMenu()
    let status = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
    status.button?.image = NSImage(
      systemSymbolName: "calendar", accessibilityDescription: "Calendar")
    status.button?.target = self
    status.button?.action = #selector(toggle)
    statusItem = status
    show(reopen: false)
    model.start()
    started = true
  }

  func application(_ application: NSApplication, open urls: [URL]) {
    show(reopen: started)
    for url in urls.prefix(1) { model.route(url) }
  }

  func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool
  {
    show(reopen: !flag && started)
    return true
  }

  func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { false }
  func applicationWillTerminate(_ notification: Notification) {
    stopClock()
    model.shutdown()
  }

  func windowShouldClose(_ sender: NSWindow) -> Bool {
    hide()
    return false
  }

  func windowDidMiniaturize(_ notification: Notification) { stopClock() }
  func windowDidDeminiaturize(_ notification: Notification) { startClock() }
  func applicationDidResignActive(_ notification: Notification) {
    if window?.attachedSheet == nil { hide() }
  }

  @objc private func toggle() {
    if CompanionWindow.shouldHideOnToggle(window) { hide() } else { show(reopen: started) }
  }

  private func hide() {
    stopClock()
    window?.orderOut(nil)
  }

  private func show(reopen: Bool) {
    let wasVisible = window?.isVisible == true
    if window == nil {
      let window = NSWindow(
        contentRect: NSRect(x: 0, y: 0, width: 470, height: 650),
        styleMask: [.titled, .closable, .resizable, .fullSizeContentView],
        backing: .buffered, defer: false)
      CompanionWindow.configure(window)
      window.title = "Calendar"
      window.titleVisibility = .hidden
      window.titlebarAppearsTransparent = true
      window.isReleasedWhenClosed = false
      window.contentMinSize = NSSize(width: 420, height: 500)
      window.contentView = NSHostingView(
        rootView: CalendarView(
          model: model,
          dismiss: { [weak self] in self?.hide() },
          quit: { NSApp.terminate(nil) }))
      window.delegate = self
      window.center()
      self.window = window
    }
    if reopen && !wasVisible { model.reopen() }
    CompanionWindow.present(window)
    startClock()
  }

  private func startClock() {
    guard clock == nil, window?.isVisible == true, window?.isMiniaturized == false else { return }
    model.tick()
    clock = Timer.scheduledTimer(withTimeInterval: 30, repeats: true) { [weak self] _ in
      MainActor.assumeIsolated {
        guard let self, self.window?.isVisible == true, self.window?.isMiniaturized == false else {
          self?.stopClock()
          return
        }
        self.model.tick()
      }
    }
    clock?.tolerance = 3
  }

  private func stopClock() {
    clock?.invalidate()
    clock = nil
  }

  private func installMenu() {
    let menu = NSMenu()
    let app = NSMenuItem()
    app.submenu = NSMenu()
    app.submenu?.addItem(
      withTitle: "Quit Calendar", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q"
    )
    menu.addItem(app)
    let edit = NSMenuItem()
    edit.submenu = NSMenu(title: "Edit")
    for (name, action, key) in [
      ("Cut", #selector(NSText.cut(_:)), "x"),
      ("Copy", #selector(NSText.copy(_:)), "c"),
      ("Paste", #selector(NSText.paste(_:)), "v"),
      ("Select All", #selector(NSText.selectAll(_:)), "a"),
    ] {
      edit.submenu?.addItem(withTitle: name, action: action, keyEquivalent: key)
    }
    menu.addItem(edit)
    NSApp.mainMenu = menu
  }
}
