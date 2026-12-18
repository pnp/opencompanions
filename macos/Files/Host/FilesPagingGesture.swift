import AppKit
import SwiftUI

struct FilesPagingGesture: NSViewRepresentable {
  let scrolled: () -> Void

  func makeNSView(context: Context) -> PagingProbe { PagingProbe(scrolled: scrolled) }
  func updateNSView(_ view: PagingProbe, context: Context) { view.scrolled = scrolled }
  static func dismantleNSView(_ view: PagingProbe, coordinator: ()) { view.stop() }

  final class PagingProbe: NSView {
    var scrolled: () -> Void
    private var monitor: Any?

    init(scrolled: @escaping () -> Void) {
      self.scrolled = scrolled
      super.init(frame: .zero)
    }

    required init?(coder: NSCoder) { nil }
    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    override func viewDidMoveToWindow() {
      super.viewDidMoveToWindow()
      stop()
      guard window != nil else { return }
      monitor = NSEvent.addLocalMonitorForEvents(matching: [.scrollWheel, .keyDown]) {
        [weak self] event in
        if let self, let window = self.window, window.isVisible, event.window === window,
          self.isScrollInput(event, in: window)
        {
          self.scrolled()
        }

        return event
      }
    }

    private func isScrollInput(_ event: NSEvent, in window: NSWindow) -> Bool {
      if event.type == .scrollWheel {
        return bounds.contains(convert(event.locationInWindow, from: nil))
      }
      guard [UInt16(125), 121, 119].contains(event.keyCode),
        let responder = window.firstResponder as? NSView,
        let scroll = responder.enclosingScrollView
      else { return false }
      return scroll.convert(scroll.bounds, to: window.contentView)
        .intersects(convert(bounds, to: window.contentView))
    }

    func stop() {
      if let monitor { NSEvent.removeMonitor(monitor) }
      monitor = nil
    }
  }
}
