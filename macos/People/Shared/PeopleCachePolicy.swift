import Foundation

enum PeopleCachePolicy {
  // Home freshness does not change offline retention or the 48-hour shared-resource window.
  static let homeRefreshInterval: TimeInterval = 15 * 60

  static func isFresh(_ snapshot: PeopleSnapshot, now: Date = Date()) -> Bool {
    now.timeIntervalSince(snapshot.refreshedDate) < homeRefreshInterval
  }
}
