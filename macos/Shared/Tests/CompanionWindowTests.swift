import AppKit
import Foundation

@MainActor
private final class WindowSpy: NSWindow {
  var simulatedVisible = true
  var simulatedActiveSpace = true
  var operations: [String] = []
  override var isVisible: Bool { simulatedVisible }
  override var isOnActiveSpace: Bool { simulatedActiveSpace }
  override func makeKeyAndOrderFront(_ sender: Any?) { operations.append("front") }
}

@MainActor
private func checkPolicy() throws -> Int {
  NSApp.setActivationPolicy(.prohibited)
  let window = WindowSpy(
    contentRect: NSRect(x: 0, y: 0, width: 300, height: 200),
    styleMask: [.titled, .closable], backing: .buffered, defer: false)
  window.isReleasedWhenClosed = false
  var checks = 0
  func check(_ condition: Bool, line: Int = #line) throws {
    guard condition else { throw NSError(domain: "CompanionWindowCheck", code: line) }
    checks += 1
  }
  window.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
  CompanionWindow.configure(window)
  try check(window.collectionBehavior.contains(.moveToActiveSpace))
  try check(!window.collectionBehavior.contains(.canJoinAllSpaces))
  try check(window.collectionBehavior.contains(.fullScreenAuxiliary))
  CompanionWindow.present(window) { window.operations.append("activate") }
  try check(window.operations == ["front", "activate"])
  window.simulatedActiveSpace = false
  try check(!CompanionWindow.shouldHideOnToggle(window, applicationActive: true))
  window.simulatedActiveSpace = true
  try check(CompanionWindow.shouldHideOnToggle(window, applicationActive: true))
  try check(!CompanionWindow.shouldHideOnToggle(window, applicationActive: false))
  window.simulatedVisible = false
  try check(!CompanionWindow.shouldHideOnToggle(window, applicationActive: true))
  return checks
}

@MainActor
private final class SpacesProbe: NSObject, NSApplicationDelegate, NSWindowDelegate {
  private var window: NSWindow!
  private var statusItem: NSStatusItem!
  private var observer: NSObjectProtocol?
  private let state = NSTextField(labelWithString: "")
  private var changes = 0
  private var presentations = 0
  private var changesAtPresentation = 0
  private let legacy = Bundle.main.object(forInfoDictionaryKey: "ProbeMode") as? String == "before"

  func applicationDidFinishLaunching(_ notification: Notification) {
    window = NSWindow(
      contentRect: NSRect(x: 0, y: 0, width: 420, height: 230),
      styleMask: [.titled, .closable], backing: .buffered, defer: false)
    window.title = legacy ? "Companion Spaces Before" : "Companion Spaces After"
    window.isReleasedWhenClosed = false
    window.delegate = self
    if !legacy { CompanionWindow.configure(window) }
    let description = NSTextField(
      wrappingLabelWithString:
        "Synthetic window only. Switch to another desktop, then click this test's menu-bar item.")
    let hide = NSButton(title: "Hide", target: self, action: #selector(hideWindow))
    let quit = NSButton(title: "Quit test", target: self, action: #selector(quitTest))
    let stack = NSStackView(views: [description, state, hide, quit])
    stack.orientation = .vertical
    stack.alignment = .leading
    stack.spacing = 12
    stack.edgeInsets = NSEdgeInsets(top: 18, left: 18, bottom: 18, right: 18)
    window.contentView = stack
    window.center()
    statusItem = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
    statusItem.button?.title = legacy ? "Spaces Before" : "Spaces After"
    statusItem.button?.setAccessibilityLabel(statusItem.button?.title)
    statusItem.button?.target = self
    statusItem.button?.action = #selector(toggle)
    observer = NSWorkspace.shared.notificationCenter.addObserver(
      forName: NSWorkspace.activeSpaceDidChangeNotification, object: nil, queue: .main
    ) { [weak self] _ in
      MainActor.assumeIsolated {
        guard let self else { return }
        self.changes += 1
        self.updateState()
      }
    }
    show()
  }

  private func updateState() {
    state.stringValue =
      "Space changes: \(changes)\nPresentations: \(presentations)\nChanges since presentation: \(changes - changesAtPresentation)"
  }

  private func show() {
    presentations += 1
    changesAtPresentation = changes
    updateState()
    if legacy {
      NSApp.activate(ignoringOtherApps: true)
      window.makeKeyAndOrderFront(nil)
    } else {
      CompanionWindow.present(window)
    }
  }

  @objc private func toggle() {
    let hide =
      legacy
      ? window.isVisible && NSApp.isActive
      : CompanionWindow.shouldHideOnToggle(window)
    if hide { hideWindow() } else { show() }
  }
  @objc private func hideWindow() { window.orderOut(nil) }
  @objc private func quitTest() { NSApp.terminate(nil) }
  func applicationDidResignActive(_ notification: Notification) { hideWindow() }
  func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool
  {
    show()
    return true
  }
  func windowShouldClose(_ sender: NSWindow) -> Bool {
    hideWindow()
    return false
  }
  func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { false }
  func applicationWillTerminate(_ notification: Notification) {
    if let observer { NSWorkspace.shared.notificationCenter.removeObserver(observer) }
  }
}

@main
enum CompanionWindowTests {
  @MainActor static func main() throws {
    let app = NSApplication.shared
    if Bundle.main.object(forInfoDictionaryKey: "ProbeMode") != nil {
      app.setActivationPolicy(.accessory)
      let delegate = SpacesProbe()
      app.delegate = delegate
      app.run()
      withExtendedLifetime(delegate) {}
    } else {
      let checks = try checkPolicy()
      print(
        "{\"window_policy_checks\":\(checks),\"result\":\"passed\",\"spaces_interaction\":\"not_run\"}"
      )
    }
  }
}
