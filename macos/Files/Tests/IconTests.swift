import AppKit
import Foundation

@MainActor enum FilesIconTests {
  @discardableResult static func run() throws -> Int {
    var checks = 0
    func check(_ condition: @autoclosure () throws -> Bool, line: Int = #line) throws {
      guard try condition() else { throw NSError(domain: "FilesIconTests", code: line) }
      checks += 1
    }

    guard
      let bitmap = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: 48, pixelsHigh: 48, bitsPerSample: 8,
        samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
        bytesPerRow: 48 * 4, bitsPerPixel: 32), let pixels = bitmap.bitmapData
    else { throw NSError(domain: "FilesIconTests.fixture", code: 1) }
    memset(pixels, 255, 48 * 48 * 4)
    guard let png = bitmap.representation(using: .png, properties: [:]) else {
      throw NSError(domain: "FilesIconTests.fixture", code: 2)
    }
    try check(FileIconPolicy.image(png) != nil)
    for asset in ["", "../docx", "docx.png", "/docx", "DOCX", "docx?token=secret", "unknown"] {
      try check(FileIconPolicy.url(for: asset) == nil)
    }
    var wrong = png
    wrong[0] = 0
    try check(!FileIconPolicy.validPNG(wrong))
    wrong = png
    wrong[19] = 49
    try check(!FileIconPolicy.validPNG(wrong))
    wrong = png
    wrong[23] = 0
    try check(!FileIconPolicy.validPNG(wrong))
    wrong = png
    wrong[11] = 12
    try check(!FileIconPolicy.validPNG(wrong))
    wrong = png
    wrong.append(contentsOf: repeatElement(0, count: FileIconPolicy.maximumBytes))
    try check(!FileIconPolicy.validPNG(wrong))
    try check(!FileIconPolicy.validPNG(Data(png.prefix(24))))
    try check(!FileIconPolicy.validPNG(Data(png.dropLast())))
    wrong = png
    wrong.append(0)
    try check(!FileIconPolicy.validPNG(wrong))

    let url = FileIconPolicy.url(for: "docx")!
    func response(
      url: URL = FileIconPolicy.url(for: "docx")!, status: Int = 200,
      length: Int = 100, type: String = "image/png"
    ) -> HTTPURLResponse {
      HTTPURLResponse(
        url: url, statusCode: status, httpVersion: "HTTP/1.1",
        headerFields: ["Content-Type": type, "Content-Length": String(length)])!
    }
    var stream = FileIconResponse(expectedURL: url)
    try check(!stream.append(png))
    for denied in [
      response(status: 302), response(status: 401),
      response(url: URL(string: "https://example.invalid/docx.png")!),
      response(url: URL(string: url.absoluteString + "?token=secret")!),
      response(length: FileIconPolicy.maximumBytes + 1), response(type: "text/html"),
    ] { try check(!stream.receive(denied)) }
    try check(stream.receive(response(length: png.count)))
    try check(stream.append(Data(png.prefix(20))))
    try check(stream.append(Data(png.dropFirst(20))))
    try check(stream.data == png)
    try check(!stream.append(Data(count: FileIconPolicy.maximumBytes)))
    try check(stream.data.isEmpty && !stream.accepted)
    try check(!stream.append(png))

    let root = URL(fileURLWithPath: FileManager.default.currentDirectoryPath)
      .appendingPathComponent("target/files-icon-tests-" + UUID().uuidString, isDirectory: true)
    let manager = FileManager.default
    try manager.createDirectory(at: root, withIntermediateDirectories: true)
    defer { try? manager.removeItem(at: root) }
    let directory = root.appendingPathComponent("cache", isDirectory: true)
    let cache = PublicFileIconCache(directory: directory)
    cache.write(png, asset: "docx")
    try check(cache.read("docx", now: Date())?.data == png)
    try check(cache.read("../docx", now: Date()) == nil)
    cache.write(png, asset: "../escaped")
    try check(!manager.fileExists(atPath: root.appendingPathComponent("escaped.png").path))
    let path = directory.appendingPathComponent("docx.png")
    try manager.setAttributes(
      [.modificationDate: Date().addingTimeInterval(-FileIconPolicy.lifetime - 1)],
      ofItemAtPath: path.path)
    try check(cache.read("docx", now: Date()) == nil)
    cache.write(png, asset: "docx")
    try check(cache.read("docx", now: Date())?.data == png)
    try Data(count: FileIconPolicy.maximumBytes + 1).write(to: path)
    try check(cache.read("docx", now: Date()) == nil)
    try Data("not PNG".utf8).write(to: path)
    try check(cache.read("docx", now: Date()) == nil)

    let outside = root.appendingPathComponent("untouched.png")
    try png.write(to: outside)
    try manager.removeItem(at: path)
    try manager.createSymbolicLink(at: path, withDestinationURL: outside)
    try check(cache.read("docx", now: Date()) == nil)
    cache.write(Data(png.dropLast()), asset: "docx")
    cache.write(png, asset: "docx")
    try check(try Data(contentsOf: outside) == png)
    try check(try path.resourceValues(forKeys: [.isSymbolicLinkKey]).isSymbolicLink == true)
    try manager.removeItem(at: path)
    try manager.linkItem(at: outside, to: path)
    try check(cache.read("docx", now: Date()) == nil)
    cache.write(png, asset: "docx")
    try check(try Data(contentsOf: outside) == png)
    try manager.removeItem(at: path)
    let linkedDirectory = root.appendingPathComponent("linked-cache")
    try manager.createSymbolicLink(at: linkedDirectory, withDestinationURL: directory)
    let linked = PublicFileIconCache(directory: linkedDirectory)
    linked.write(png, asset: "xlsx")
    try check(linked.read("xlsx", now: Date()) == nil)
    try check(!manager.fileExists(atPath: directory.appendingPathComponent("xlsx.png").path))

    var time = Date()
    var requests: [String] = []
    var completions: [String: @MainActor (Data?) -> Void] = [:]
    let loader = PublicFileIcons(
      cache: cache, now: { time },
      download: { asset, completion in
        requests.append(asset)
        completions[asset] = completion
      })
    for asset in ["docx", "docx", "xlsx", "pptx", "pdf", "../docx"] {
      loader.request(asset: asset)
    }
    try check(requests == ["docx", "xlsx", "pptx"])
    completions.removeValue(forKey: "docx")?(png)
    try check(requests == ["docx", "xlsx", "pptx", "pdf"])
    try check(loader.image(for: "docx") != nil)
    loader.request(asset: "docx")
    try check(requests.count == 4)
    completions.removeValue(forKey: "xlsx")?(nil)
    loader.request(asset: "xlsx")
    try check(requests.count == 4)
    time = time.addingTimeInterval(FileIconPolicy.failureDelay + 1)
    loader.request(asset: "xlsx")
    try check(requests.count == 5)
    completions.removeValue(forKey: "xlsx")?(Data("invalid".utf8))
    try check(loader.image(for: "xlsx") == nil)
    completions.removeValue(forKey: "pptx")?(nil)
    completions.removeValue(forKey: "pdf")?(nil)

    let reopened = PublicFileIcons(cache: cache, download: { asset, _ in requests.append(asset) })
    try check(reopened.image(for: "docx") != nil)
    reopened.request(asset: "docx")
    try check(requests.count == 5)
    let widget = PublicFileIcons(cache: cache, allowNetwork: false) { asset, _ in
      requests.append(asset)
    }
    try check(widget.image(for: "docx") != nil)
    widget.request(asset: "xlsx")
    try check(requests.count == 5)

    let group = "EXAMPLE123.org.pnp.companions.assets"
    let publicContainer = root.appendingPathComponent("public-group")
    let local = root.appendingPathComponent("local")
    func applicationCache(_ configuredGroup: String?) -> PublicFileIconCache {
      .application(
        group: configuredGroup,
        container: { requested in requested == group ? publicContainer : nil }, local: local)
    }
    let peopleCache = applicationCache(group)
    let filesCache = applicationCache(group)
    var sharedRequests = 0
    let people = PublicFileIcons(
      cache: peopleCache,
      download: { _, completion in
        sharedRequests += 1
        completion(png)
      })
    people.request(asset: "xlsx")
    let files = PublicFileIcons(cache: filesCache, download: { _, _ in sharedRequests += 1 })
    files.request(asset: "xlsx")
    try check(files.image(for: "xlsx") != nil && sharedRequests == 1)
    let sharedWidget = PublicFileIcons(cache: applicationCache(group), allowNetwork: false)
    try check(sharedWidget.image(for: "xlsx") != nil)
    let sharedPath = filesCache.directory!.appendingPathComponent("xlsx.png")
    try Data("invalid shared image".utf8).write(to: sharedPath)
    let invalidReader = PublicFileIcons(cache: applicationCache(group), allowNetwork: false)
    try check(invalidReader.image(for: "xlsx") == nil)
    for denied in [
      nil, "", "EXAMPLE123.org.pnp.companions.people.shared",
      "EXAMPLE123.org.pnp.companions.files.shared", "$(COMPANION_ASSETS_APP_GROUP)",
    ] {
      var containerCalls = 0
      let legacy = PublicFileIconCache.application(
        group: denied,
        container: { _ in
          containerCalls += 1
          return publicContainer
        }, local: local)
      try check(
        legacy.directory == local.appendingPathComponent("file-icons-v1", isDirectory: true))
      try check(containerCalls == 0)
    }
    return checks
  }
}
