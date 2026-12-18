import AppKit
import Combine
import Darwin
import Foundation
import SwiftUI

enum FileIconPolicy {
  // Keep this set aligned with src/files.rs::icon_asset, not file extensions.
  static let assets: Set<String> = [
    "accdb", "archive", "audio", "calendar", "code", "contact", "csv",
    "docx", "dotx", "email", "exe", "font", "genericfile", "html", "ipynb",
    "link", "loop", "md", "model", "mpp", "mpt", "one", "onetoc", "pdf",
    "photo", "potx", "powerbi", "ppsx", "pptx", "presentation", "pub",
    "spreadsheet", "rtf", "splist", "sysfile", "txt", "vector", "video",
    "vsdx", "vssx", "vstx", "whiteboard", "xlsx", "xltx", "xml", "xsn",
  ]
  static let maximumBytes = 65_536
  static let lifetime: TimeInterval = 30 * 24 * 60 * 60
  static let failureDelay: TimeInterval = 5 * 60
  static let base =
    "https://res.cdn.office.net/files/fabric-cdn-prod_20260917.001/assets/item-types/48/"

  static func url(for asset: String) -> URL? {
    guard asset.utf8.count <= 32, assets.contains(asset) else { return nil }
    return URL(string: base + asset + ".png")
  }

  static func validPNG(_ data: Data) -> Bool {
    guard data.count >= 45, data.count <= maximumBytes,
      data.starts(with: [137, 80, 78, 71, 13, 10, 26, 10]),
      Array(data[8..<16]) == [0, 0, 0, 13, 73, 72, 68, 82],
      Array(data[16..<24]) == [0, 0, 0, 48, 0, 0, 0, 48]
    else { return false }
    var offset = 8
    var hasPixels = false
    while offset <= data.count - 12 {
      let length = data[offset..<offset + 4].reduce(0) { ($0 << 8) | Int($1) }
      guard length <= data.count - offset - 12 else { return false }
      let kind = Array(data[offset + 4..<offset + 8])
      if kind == [73, 72, 68, 82], offset != 8 { return false }
      // Animated PNGs are not needed for file-type artwork.
      if kind == [97, 99, 84, 76] { return false }
      if kind == [73, 68, 65, 84] { hasPixels = true }
      offset += length + 12
      if kind == [73, 69, 78, 68] { return length == 0 && hasPixels && offset == data.count }
    }
    return false
  }

  @MainActor static func image(_ data: Data) -> NSImage? {
    guard validPNG(data), let bitmap = NSBitmapImageRep(data: data),
      bitmap.pixelsWide == 48, bitmap.pixelsHigh == 48
    else { return nil }
    let image = NSImage(size: NSSize(width: 48, height: 48))
    image.addRepresentation(bitmap)
    return image
  }
}

struct PublicFileIconCache {
  let directory: URL?

  static func application() -> Self {
    let manager = FileManager.default
    let local = manager.urls(for: .cachesDirectory, in: .userDomainMask).first?
      .appendingPathComponent("OpenCompanionAssets", isDirectory: true)
    return application(
      group: Bundle.main.object(forInfoDictionaryKey: "CompanionAssetsAppGroup") as? String,
      container: { manager.containerURL(forSecurityApplicationGroupIdentifier: $0) },
      local: local)
  }

  static func application(
    group: String?, container: (String) -> URL?, local: URL?
  ) -> Self {
    // Older builds retain their own cache. Never use a private account-data group as fallback.
    let shared = group.flatMap { value -> URL? in
      let suffix = ".org.pnp.companions.assets"
      guard value.hasSuffix(suffix) else { return nil }
      let team = value.dropLast(suffix.count)
      guard team.utf8.count == 10,
        team.utf8.allSatisfy({ (65...90).contains($0) || (48...57).contains($0) })
      else { return nil }
      return container(value)
    }
    return Self(
      directory: (shared ?? local)?.appendingPathComponent("file-icons-v1", isDirectory: true))
  }

  private func openDirectory(create: Bool) -> Int32? {
    guard let directory else { return nil }
    if create {
      // Only the dedicated public-icon folder is created or opened. Never enumerate its parent.
      try? FileManager.default.createDirectory(
        at: directory.deletingLastPathComponent(), withIntermediateDirectories: true)
      guard mkdir(directory.path, 0o700) == 0 || errno == EEXIST else { return nil }
    }
    let descriptor = open(directory.path, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
    return descriptor >= 0 ? descriptor : nil
  }

  func read(_ asset: String, now: Date) -> (data: Data, expires: Date)? {
    guard FileIconPolicy.url(for: asset) != nil, let directory = openDirectory(create: false)
    else { return nil }
    defer { close(directory) }
    let file = openat(directory, asset + ".png", O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC)
    guard file >= 0 else { return nil }
    defer { close(file) }
    var info = stat()
    guard fstat(file, &info) == 0, info.st_mode & S_IFMT == S_IFREG,
      info.st_nlink == 1, info.st_size > 0, info.st_size <= FileIconPolicy.maximumBytes
    else { return nil }
    let age = now.timeIntervalSince1970 - Double(info.st_mtimespec.tv_sec)
    guard age >= -60, age < FileIconPolicy.lifetime else { return nil }
    var data = Data(count: Int(info.st_size))
    let count = data.withUnsafeMutableBytes { buffer in
      Darwin.read(file, buffer.baseAddress, buffer.count)
    }
    guard count == data.count, FileIconPolicy.validPNG(data) else { return nil }
    return (
      data, Date(timeIntervalSince1970: Double(info.st_mtimespec.tv_sec) + FileIconPolicy.lifetime)
    )
  }

  #if !FILES_WIDGET
    func write(_ data: Data, asset: String) {
      guard FileIconPolicy.url(for: asset) != nil, FileIconPolicy.validPNG(data),
        let directory = openDirectory(create: true)
      else { return }
      defer { close(directory) }
      let file = openat(
        directory, asset + ".png", O_WRONLY | O_CREAT | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC, 0o600)
      guard file >= 0 else { return }
      defer { close(file) }
      var info = stat()
      guard fstat(file, &info) == 0, info.st_mode & S_IFMT == S_IFREG,
        info.st_nlink == 1, ftruncate(file, 0) == 0
      else { return }
      // Readers reject partial writes; at most one fixed-name file exists for each allowed asset.
      let count = data.withUnsafeBytes { Darwin.write(file, $0.baseAddress, $0.count) }
      if count != data.count { _ = ftruncate(file, 0) }
    }
  #endif
}

#if !FILES_WIDGET
  struct FileIconResponse {
    let expectedURL: URL
    private(set) var data = Data()
    private(set) var accepted = false

    mutating func receive(_ response: URLResponse) -> Bool {
      accepted = false
      guard let response = response as? HTTPURLResponse,
        response.url == expectedURL, response.statusCode == 200,
        response.mimeType == "image/png",
        response.expectedContentLength <= FileIconPolicy.maximumBytes
      else { return false }
      accepted = true
      return true
    }

    mutating func append(_ chunk: Data) -> Bool {
      guard accepted, chunk.count <= FileIconPolicy.maximumBytes - data.count else {
        accepted = false
        data.removeAll()
        return false
      }
      data.append(chunk)
      return true
    }
  }

  // URLSession invokes this delegate on its private serial queue.
  private final class FileIconDownload: NSObject, URLSessionDataDelegate, @unchecked Sendable {
    private var response: FileIconResponse
    private let completion: @Sendable (Data?) -> Void

    private init(url: URL, completion: @escaping @Sendable (Data?) -> Void) {
      response = FileIconResponse(expectedURL: url)
      self.completion = completion
    }

    static func start(asset: String, completion: @escaping @Sendable (Data?) -> Void) {
      guard let url = FileIconPolicy.url(for: asset) else {
        completion(nil)
        return
      }
      let configuration = URLSessionConfiguration.ephemeral
      configuration.httpCookieStorage = nil
      configuration.httpShouldSetCookies = false
      configuration.urlCredentialStorage = nil
      configuration.urlCache = nil
      configuration.requestCachePolicy = .reloadIgnoringLocalCacheData
      configuration.timeoutIntervalForRequest = 10
      configuration.timeoutIntervalForResource = 10
      configuration.httpMaximumConnectionsPerHost = 1
      let queue = OperationQueue()
      queue.maxConcurrentOperationCount = 1
      let delegate = FileIconDownload(url: url, completion: completion)
      let session = URLSession(
        configuration: configuration, delegate: delegate, delegateQueue: queue)
      var request = URLRequest(
        url: url, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 10)
      request.httpShouldHandleCookies = false
      request.setValue("image/png", forHTTPHeaderField: "Accept")
      session.dataTask(with: request).resume()
    }

    func urlSession(
      _ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse,
      completionHandler: @escaping (URLSession.ResponseDisposition) -> Void
    ) {
      completionHandler(self.response.receive(response) ? .allow : .cancel)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
      if !response.append(data) { dataTask.cancel() }
    }

    func urlSession(
      _ session: URLSession, task: URLSessionTask,
      willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest,
      completionHandler: @escaping (URLRequest?) -> Void
    ) {
      completionHandler(nil)
    }

    func urlSession(
      _ session: URLSession, didReceive challenge: URLAuthenticationChallenge,
      completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
    ) {
      completionHandler(
        challenge.protectionSpace.authenticationMethod == NSURLAuthenticationMethodServerTrust
          ? .performDefaultHandling : .cancelAuthenticationChallenge, nil)
    }

    func urlSession(
      _ session: URLSession, task: URLSessionTask, didReceive challenge: URLAuthenticationChallenge,
      completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
    ) {
      completionHandler(.cancelAuthenticationChallenge, nil)
    }

    func urlSession(
      _ session: URLSession, task: URLSessionTask, didCompleteWithError error: (any Error)?
    ) {
      let data =
        error == nil && response.accepted && FileIconPolicy.validPNG(response.data)
        ? response.data : nil
      session.finishTasksAndInvalidate()
      completion(data)
    }
  }
#endif

@MainActor final class PublicFileIcons: ObservableObject {
  typealias Download = @MainActor (String, @escaping @MainActor @Sendable (Data?) -> Void) -> Void
  #if FILES_TESTS || PEOPLE_TESTS
    // Explicitly primed public assets can be rendered without enabling network access in tests.
    static let shared = PublicFileIcons(
      cache: PublicFileIconCache(
        directory: ProcessInfo.processInfo.environment["FILES_ICON_CACHE_DIRECTORY"].map {
          URL(fileURLWithPath: $0, isDirectory: true)
        }), allowNetwork: false)
  #else
    static let shared = PublicFileIcons()
  #endif
  @Published private var revision = 0
  // The host can reload its widget timelines here. Never install a network hook in the extension.
  var onBatchCompletion: (() -> Void)?
  private let cache: PublicFileIconCache
  private let now: () -> Date
  private var images: [String: (NSImage, Date)] = [:]
  private var diskRetry: [String: Date] = [:]
  #if !FILES_WIDGET
    private let allowNetwork: Bool
    private let download: Download
    private var failedUntil: [String: Date] = [:]
    private var pending: [String] = []
    private var active: Set<String> = []
    private var batchChanged = false
    private var reloadScheduled = false
    private var lastReload = Date.distantPast
  #endif

  init(
    cache: PublicFileIconCache = .application(), now: @escaping () -> Date = Date.init,
    allowNetwork: Bool = true, download: Download? = nil
  ) {
    self.cache = cache
    self.now = now
    #if !FILES_WIDGET
      self.allowNetwork =
        allowNetwork && Bundle.main.bundleURL.pathExtension != "appex"
        && Bundle.main.object(forInfoDictionaryKey: "NSExtension") == nil
      self.download =
        download ?? { asset, completion in
          FileIconDownload.start(asset: asset) { data in
            Task { @MainActor in completion(data) }
          }
        }
    #endif
  }

  func image(for asset: String) -> NSImage? {
    guard FileIconPolicy.url(for: asset) != nil else { return nil }
    let date = now()
    if let (image, expires) = images[asset], date < expires { return image }
    images[asset] = nil
    guard diskRetry[asset].map({ date >= $0 }) ?? true else { return nil }
    diskRetry[asset] = date.addingTimeInterval(60)
    guard let entry = cache.read(asset, now: date), let image = FileIconPolicy.image(entry.data)
    else { return nil }
    images[asset] = (image, entry.expires)
    return image
  }

  func request(asset: String) {
    #if !FILES_WIDGET
      guard allowNetwork, FileIconPolicy.url(for: asset) != nil, image(for: asset) == nil,
        !active.contains(asset), !pending.contains(asset),
        failedUntil[asset].map({ now() >= $0 }) ?? true
      else { return }
      pending.append(asset)
      drain()
    #endif
  }

  #if !FILES_WIDGET
    private func drain() {
      while active.count < 3, !pending.isEmpty {
        let asset = pending.removeFirst()
        active.insert(asset)
        download(asset) { [weak self] data in self?.complete(asset: asset, data: data) }
      }
      if active.isEmpty && pending.isEmpty && batchChanged {
        batchChanged = false
        scheduleWidgetReload()
      }
    }

    private func complete(asset: String, data: Data?) {
      guard active.remove(asset) != nil else { return }
      if let data, let image = FileIconPolicy.image(data) {
        revision += 1
        images[asset] = (image, now().addingTimeInterval(FileIconPolicy.lifetime))
        cache.write(data, asset: asset)
        failedUntil[asset] = nil
        batchChanged = true
      } else {
        failedUntil[asset] = now().addingTimeInterval(FileIconPolicy.failureDelay)
      }
      drain()
    }

    private func scheduleWidgetReload() {
      guard onBatchCompletion != nil, !reloadScheduled else { return }
      reloadScheduled = true
      let delay = max(1, 30 - now().timeIntervalSince(lastReload))
      DispatchQueue.main.asyncAfter(deadline: .now() + delay) { [weak self] in
        guard let self else { return }
        self.reloadScheduled = false
        self.lastReload = self.now()
        self.onBatchCompletion?()
      }
    }
  #endif
}

@MainActor struct FileArtwork: View {
  let asset: String
  var name: String?
  var size: CGFloat = 32
  var allowNetwork = true
  @ObservedObject private var icons: PublicFileIcons

  init(
    asset: String, name: String? = nil, size: CGFloat = 32, allowNetwork: Bool = true,
    icons: PublicFileIcons? = nil
  ) {
    self.asset = asset
    self.name = name
    self.size = size
    self.allowNetwork = allowNetwork
    self.icons = icons ?? .shared
  }

  var body: some View {
    Group {
      if let image = icons.image(for: asset) {
        Image(nsImage: image).resizable().interpolation(.high).scaledToFit()
      } else {
        #if !FILES_WIDGET
          if let name {
            FileTypeIcon(name: name, size: size)
          } else {
            fallback
          }
        #else
          fallback
        #endif
      }

    }
    .frame(width: size, height: size)
    .accessibilityHidden(true)
    #if !FILES_WIDGET
      .task(id: asset) {
        if allowNetwork { icons.request(asset: asset) }
      }
    #endif
  }

  private var fallback: some View {
    Image(systemName: "doc").resizable().scaledToFit()
      .foregroundStyle(.secondary).padding(size * 0.12)
  }
}
