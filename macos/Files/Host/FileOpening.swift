import AppKit

enum FileOpenPreference: String, CaseIterable {
  case automatic, browser
  var title: String { self == .automatic ? "Automatically" : "Browser" }
}

enum FileOpenTarget: Equatable {
  case browser(URL)
  case office(URL, URL)
}

struct FileOpening {
  var application: (String) -> URL? = {
    NSWorkspace.shared.urlForApplication(withBundleIdentifier: $0)
  }

  func target(_ file: FileRecord, preference: FileOpenPreference) throws -> FileOpenTarget {
    guard let browser = file.browserURL else {
      throw SnapshotError.invalidData
    }
    if preference == .automatic, let office = file.officeApp,
      let uri = file.nativeURL, let app = application(office.bundleID)
    {
      return .office(uri, app)
    }
    return .browser(browser)
  }

  @MainActor
  func open(
    _ file: FileRecord, preference: FileOpenPreference,
    completion: @escaping @MainActor (String?) -> Void
  ) {
    do {
      switch try target(file, preference: preference) {
      case .browser(let url):
        guard let app = NSWorkspace.shared.urlForApplication(toOpen: url) else {
          completion("No default browser is available. Set one in System Settings.")
          return
        }
        dispatch(url, application: app, completion: completion)
      case .office(let url, let app):
        dispatch(url, application: app, completion: completion)
      }
    } catch {
      completion("This document link is not supported.")
    }
  }

  @MainActor
  private func dispatch(
    _ url: URL, application: URL,
    completion: @escaping @MainActor (String?) -> Void
  ) {
    let configuration = NSWorkspace.OpenConfiguration()
    NSWorkspace.shared.open([url], withApplicationAt: application, configuration: configuration) {
      _, error in
      Task { @MainActor in
        completion(
          error == nil
            ? nil : "Could not open the document. Check the opening preference in Files settings.")
      }
    }
  }
}
