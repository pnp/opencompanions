import SwiftUI

// Shared native roles keep companion views legible in system appearance modes.
enum CompanionStyle {
  static let ink = Color.primary
  static let secondaryInk = Color.secondary
  static let accent = Color.accentColor
  static let canvas = Color(nsColor: .windowBackgroundColor)
  static let divider = Color(nsColor: .separatorColor)
  static let avatarSurface = accent.opacity(0.12)
  static let hoverSurface = accent.opacity(0.08)
  static let fileIconSurface = Color(nsColor: .controlBackgroundColor)
  static let title = Font.title2.weight(.semibold)
  static let profileName = Font.title2.weight(.semibold)
  static let name = Font.body.weight(.semibold)
  static let widgetName = Font.subheadline.weight(.semibold)
  static let smallName = Font.headline
  static let body = Font.body
  static let detail = Font.callout
  static let caption = Font.caption
  static let label = Font.caption.weight(.medium)
  static let symbol = Font.title3
  static let tight: CGFloat = 4
  static let compact: CGFloat = 8
  static let gap: CGFloat = 12
  static let inset: CGFloat = 16
  static let panelInset: CGFloat = 20
  static let section: CGFloat = 24
  static let controlHeight: CGFloat = 32
  static let rowHeight: CGFloat = 44
  static let radius: CGFloat = 10
  static let avatar: CGFloat = 40
  static let widgetAvatar: CGFloat = 32
  static let portrait: CGFloat = 64

  static func initials(size: CGFloat) -> Font {
    .system(size: size * 0.34, weight: .semibold, design: .rounded)
  }
}
