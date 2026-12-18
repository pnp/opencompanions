import Foundation
import WidgetKit

enum CalendarDiagnostics {
  static func run(arguments: [String]) -> Int32? {
    guard
      arguments.contains("--check-storage") || arguments.contains("--refresh-only")
        || arguments.contains("--verify-only")
    else {
      return nil
    }
    let status =
      arguments.contains("--verify-only")
      ? "calendar_account_check"
      : arguments.contains("--check-storage") ? "calendar_storage" : "calendar_refresh"
    do {
      if arguments.contains("--verify-only") {
        let response = try WorkerRequest(deadline: 40).runFrame(
          arguments: ["--verify-owner"], requestBody: nil)
        _ = try PeopleSnapshot.decode(response)
        print("{\"calendar_account_check\":\"passed\"}")
        return 0
      }
      var store = try CalendarStore.configured()
      if arguments.contains("--check-storage") {
        store.namespace = "storage-probe-calendar"
        try store.clear()
        try store.write(.preview, for: store.beginRefresh())
        print("{\"calendar_storage\":\"passed\"}")
      } else {
        let current = try store.read()
        let zone = TimeZone.current
        let range = CalendarDate.window(Date(), zone: zone)
        let request = CalendarRequest(
          start: CalendarDate.utc(range.start), end: CalendarDate.utc(range.end),
          timeZone: zone.identifier, tenant: current?.tenant, owner: current?.owner)
        let ticket = try store.beginRefresh(account: request.accountKey)
        let response = try WorkerRequest(deadline: 90).runFrame(
          arguments: ["--calendar-window"], requestBody: request.encoded(),
          maximumReplyBytes: CalendarSnapshot.maximumBytes)
        let snapshot = try CalendarSnapshot.decodeReply(response, request: request)
        try store.write(snapshot, for: ticket)
        WidgetCenter.shared.reloadTimelines(ofKind: "OpenCompanionCalendar")
        print("{\"calendar_refresh\":\"passed\",\"count\":\(snapshot.events.count)}")
      }
      return 0
    } catch WorkerError.diagnostic(let failure) {
      let aadsts = failure.aadsts.map { ",\"aadsts\":\($0)" } ?? ""
      print(
        "{\"\(status)\":\"failed\",\"stage\":\"\(failure.stage.rawValue)\",\"code\":\(failure.code)\(aadsts)}"
      )
      return 2
    } catch let issue as CalendarEventIssue {
      print(
        "{\"\(status)\":\"failed\",\"stage\":\"calendar_event_validation\",\"code\":\(issue.rawValue)}"
      )
      return 2
    } catch is DecodingError {
      print("{\"\(status)\":\"failed\",\"stage\":\"calendar_decode\",\"code\":0}")
      return 2
    } catch SnapshotError.invalidData {
      print("{\"\(status)\":\"failed\",\"stage\":\"calendar_snapshot_validation\",\"code\":0}")
      return 2
    } catch WorkerError.invalidFrame {
      print("{\"\(status)\":\"failed\",\"stage\":\"calendar_frame\",\"code\":0}")
      return 2
    } catch WorkerError.timedOut {
      print("{\"\(status)\":\"failed\",\"stage\":\"calendar_deadline\",\"code\":0}")
      return 2
    } catch WorkerError.helperExit(let code) {
      print("{\"\(status)\":\"failed\",\"stage\":\"calendar_worker_exit\",\"code\":\(code)}")
      return 2
    } catch SnapshotError.staleRefresh {
      print("{\"\(status)\":\"failed\",\"stage\":\"calendar_stale_refresh\",\"code\":0}")
      return 2
    } catch SnapshotError.accountChanged {
      print("{\"\(status)\":\"failed\",\"stage\":\"calendar_owner_mismatch\",\"code\":0}")
      return 2
    } catch SnapshotError.keychain(let code) {
      print("{\"\(status)\":\"failed\",\"stage\":\"calendar_keychain\",\"code\":\(code)}")
      return 2
    } catch SnapshotError.coordination(let code) {
      print("{\"\(status)\":\"failed\",\"stage\":\"calendar_cache_lock\",\"code\":\(code)}")
      return 2
    } catch {
      print(
        "{\"\(status)\":\"failed\",\"stage\":\"calendar_host\",\"code\":\((error as NSError).code)}"
      )
      return 2
    }
  }
}
