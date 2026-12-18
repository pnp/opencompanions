import AppKit
import SwiftUI
import UniformTypeIdentifiers

struct FileTypeIcon: View {
  let name: String
  var size: CGFloat = CompanionStyle.widgetAvatar

  static func contentType(for name: String) -> UTType {
    let ext = (name as NSString).pathExtension.lowercased()
    guard !ext.isEmpty, ext.utf8.count <= 16,
      ext.utf8.allSatisfy({ (97...122).contains($0) || (48...57).contains($0) })
    else { return .data }
    return UTType(filenameExtension: ext) ?? .data
  }

  var body: some View {
    Image(nsImage: NSWorkspace.shared.icon(for: Self.contentType(for: name)))
      .resizable().interpolation(.high)
      .frame(width: size, height: size)
      .accessibilityHidden(true)
  }
}
