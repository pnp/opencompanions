import AppKit
import CryptoKit
import Foundation
import ImageIO
import UniformTypeIdentifiers

enum PhotoImage {
  static let maximumBytes = 16_384
  private static let images: NSCache<NSString, NSImage> = {
    let cache = NSCache<NSString, NSImage>()
    cache.countLimit = 64
    cache.totalCostLimit = 4 * 1024 * 1024
    return cache
  }()

  static func image(_ data: Data) -> NSImage? {
    guard !data.isEmpty, data.count <= maximumBytes else { return nil }
    let key = SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined() as NSString
    if let image = images.object(forKey: key) { return image }
    guard
      let source = CGImageSourceCreateWithData(
        data as CFData, [kCGImageSourceShouldCache: false] as CFDictionary),
      CGImageSourceGetCount(source) == 1,
      let type = CGImageSourceGetType(source) as String?,
      [UTType.jpeg.identifier, UTType.png.identifier].contains(type),
      let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
      let width = properties[kCGImagePropertyPixelWidth] as? Int,
      let height = properties[kCGImagePropertyPixelHeight] as? Int,
      (1...512).contains(width), (1...512).contains(height),
      let thumbnail = CGImageSourceCreateThumbnailAtIndex(
        source, 0,
        [
          kCGImageSourceCreateThumbnailFromImageAlways: true,
          kCGImageSourceThumbnailMaxPixelSize: 128,
          kCGImageSourceCreateThumbnailWithTransform: true,
        ] as CFDictionary)
    else { return nil }
    let image = NSImage(
      cgImage: thumbnail, size: NSSize(width: thumbnail.width, height: thumbnail.height))
    images.setObject(image, forKey: key, cost: thumbnail.width * thumbnail.height * 4)
    return image
  }
}

struct PhotoDetails: Codable, Sendable {
  let missing: Bool
  let hex: String?

  func decoded() throws -> Data? {
    if missing {
      guard hex == nil else { throw SnapshotError.invalidData }
      return nil
    }
    guard let hex, !hex.isEmpty, hex.utf8.count <= PhotoImage.maximumBytes * 2,
      hex.utf8.count.isMultiple(of: 2)
    else { throw SnapshotError.invalidData }
    let characters = Array(hex.utf8)
    func nibble(_ byte: UInt8) -> UInt8? {
      switch byte {
      case 48...57: return byte - 48
      case 97...102: return byte - 87
      default: return nil
      }
    }
    var data = Data(capacity: characters.count / 2)
    for index in stride(from: 0, to: characters.count, by: 2) {
      guard let high = nibble(characters[index]), let low = nibble(characters[index + 1])
      else { throw SnapshotError.invalidData }
      data.append(high << 4 | low)
    }
    guard PhotoImage.image(data) != nil else { throw SnapshotError.invalidData }
    return data
  }
}

struct CachedPhoto: Codable, Sendable {
  let address: String
  let fetched: UInt64
  let data: Data?

  func isFresh(now: Date = Date()) -> Bool {
    let age = now.timeIntervalSince1970 - Double(fetched)
    return age >= 0 && age < 48 * 3600
  }
}

struct PhotoCache: Codable, Sendable {
  static let maximumBytes = 1_500_000
  static let maximumEntries = 64
  let version: Int
  let tenant: String
  let owner: String
  var entries: [String: CachedPhoto]
  var accountKey: String { tenant.lowercased() + "/" + owner.lowercased() }

  static func readOptional(_ operation: () throws -> PhotoCache?) throws -> PhotoCache? {
    do {
      return try operation()
    } catch SnapshotError.invalidData {
      return nil
    } catch is DecodingError {
      return nil
    } catch CryptoKitError.authenticationFailure, CryptoKitError.incorrectParameterSize {
      return nil
    }
  }

  func validated() throws -> Self {
    guard version == 1, entries.count <= Self.maximumEntries else {
      throw SnapshotError.invalidData
    }
    _ = try PeopleSnapshot(
      version: 1, tenant: tenant, owner: owner, refreshed: UInt64(Date().timeIntervalSince1970),
      people: []
    ).validated()
    for (key, photo) in entries {
      guard key.utf8.count == 64,
        key.utf8.allSatisfy({ (48...57).contains($0) || (97...102).contains($0) }),
        photo.address.utf8.count <= 320, photo.fetched > 0,
        Double(photo.fetched) <= Date().timeIntervalSince1970 + 300,
        photo.data == nil || PhotoImage.image(photo.data!) != nil
      else { throw SnapshotError.invalidData }
    }
    return self
  }

  func photo(for person: PersonRecord, in snapshot: PeopleSnapshot, now: Date = Date()) -> Data? {
    guard accountKey == snapshot.accountKey,
      let entry = entries[person.key(in: snapshot)], entry.address == person.email,
      entry.isFresh(now: now)
    else { return nil }
    return entry.data
  }
}
