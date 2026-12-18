import AppKit
import Foundation

@main struct PublicIconStorageProbe {
  @MainActor static func main() throws {
    let arguments = CommandLine.arguments
    guard arguments.count == 3, UUID(uuidString: arguments[2]) != nil,
      let directory = PublicFileIconCache.application().directory
    else { throw NSError(domain: "PublicIconStorageProbe.arguments", code: 1) }
    let root = directory.appendingPathComponent("probe-" + arguments[2], isDirectory: true)
    let cache = PublicFileIconCache(directory: root)
    let mode = arguments[1]
    #if !FILES_WIDGET
      if mode == "write" {
        guard
          let bitmap = NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: 48, pixelsHigh: 48, bitsPerSample: 8,
            samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
            bytesPerRow: 192, bitsPerPixel: 32), let pixels = bitmap.bitmapData
        else { throw NSError(domain: "PublicIconStorageProbe.fixture", code: 1) }
        memset(pixels, 255, 48 * 48 * 4)
        guard let data = bitmap.representation(using: .png, properties: [:]) else {
          throw NSError(domain: "PublicIconStorageProbe.fixture", code: 2)
        }
        cache.write(data, asset: "docx")
      } else if mode == "corrupt" {
        try Data("invalid public image".utf8).write(to: root.appendingPathComponent("docx.png"))
      } else if mode == "cleanup" {
        try FileManager.default.removeItem(at: root)
        return
      }
    #endif
    let icons = PublicFileIcons(cache: cache, allowNetwork: false)
    guard (icons.image(for: "docx") != nil) == (mode == "write" || mode == "read") else {
      throw NSError(domain: "PublicIconStorageProbe.sharedImage", code: 1)
    }
    print("{\"public_artwork\":\"passed\"}")
  }
}
