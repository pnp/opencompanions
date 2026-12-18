import AppKit

enum PhotoFixtures {
  static func people() -> PeopleSnapshot {
    let value = PeopleSnapshot.preview
    return PeopleSnapshot(
      version: value.version, tenant: value.tenant, owner: value.owner,
      refreshed: value.refreshed,
      people: value.people.enumerated().map { index, person in
        PersonRecord(
          id: person.id, name: person.name, title: person.title, department: person.department,
          office: person.office, email: "synthetic-\(index)@example.invalid",
          chatURL: nil, mailURL: nil)
      })
  }

  static func image(width: Int = 48, height: Int = 48) throws -> Data {
    guard
      let bitmap = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: width, pixelsHigh: height, bitsPerSample: 8,
        samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
        bytesPerRow: 0, bitsPerPixel: 0), let bytes = bitmap.bitmapData
    else {
      throw SnapshotError.invalidData
    }
    for y in 0..<height {
      for x in 0..<width {
        let index = y * bitmap.bytesPerRow + x * 4
        let light = (x / 8 + y / 8).isMultiple(of: 2)
        bytes[index] = light ? 180 : 40
        bytes[index + 1] = light ? 210 : 100
        bytes[index + 2] = light ? 230 : 140
        bytes[index + 3] = 255
      }
    }
    guard let data = bitmap.representation(using: .png, properties: [:]) else {
      throw SnapshotError.invalidData
    }
    return data
  }
}
