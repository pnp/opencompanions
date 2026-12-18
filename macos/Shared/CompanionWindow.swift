import AppKit

@MainActor
enum CompanionWindow {
  static func configure(_ window: NSWindow) {
    var behavior = window.collectionBehavior
    behavior.remove(.canJoinAllSpaces)
    behavior.insert(.moveToActiveSpace)
    window.collectionBehavior = behavior
  }

  static func shouldHideOnToggle(_ window: NSWindow?, applicationActive: Bool? = nil)
    -> Bool
  {
    window?.isVisible == true && window?.isOnActiveSpace == true
      && (applicationActive ?? NSApp.isActive)
  }

  static func present(
    _ window: NSWindow?,
    activate: @MainActor () -> Void = { NSApp.activate(ignoringOtherApps: true) }
  ) {
    guard let window else { return }
    window.makeKeyAndOrderFront(nil)
    activate()
  }
}
