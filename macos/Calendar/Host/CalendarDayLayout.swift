import Foundation

struct CalendarDayPlacement: Identifiable {
  var id: String { event.id }
  let event: CalendarEvent
  let startMinute: Double
  let endMinute: Double
  let displayEndMinute: Double
  var column: Int
  var columns: Int
}

struct CalendarDayLayout {
  let start: Date
  let end: Date
  let hours: [Date]
  let events: [CalendarDayPlacement]
  var minutes: Double { end.timeIntervalSince(start) / 60 }
}

/// Elapsed minutes keep repeated fall-back hours distinct and omit nonexistent spring hours.
/// Column collisions include the minimum readable height, not just the event duration.
func createCalendarDayLayout(
  events: [CalendarEvent], day: Date, zone: TimeZone,
  minimumMinutes: Double = 44 * 60 / 72
) -> CalendarDayLayout {
  let start = CalendarDate.calendar(zone).startOfDay(for: day)
  let end = CalendarDate.addingDays(1, to: start, zone: zone)
  var hours: [Date] = []
  var hour = start
  while hour < end {
    hours.append(hour)
    hour = hour.addingTimeInterval(3600)
  }
  var placements = events.compactMap { event -> CalendarDayPlacement? in
    guard !event.allDay, let interval = event.interval(zone: zone),
      interval.start < end, interval.end > start
    else { return nil }
    let begin = max(0, interval.start.timeIntervalSince(start) / 60)
    let finish = min(end.timeIntervalSince(start), interval.end.timeIntervalSince(start)) / 60
    return CalendarDayPlacement(
      event: event, startMinute: begin, endMinute: finish,
      displayEndMinute: max(finish, begin + minimumMinutes), column: 0, columns: 1)
  }.sorted {
    if $0.startMinute != $1.startMinute { return $0.startMinute < $1.startMinute }
    if $0.endMinute != $1.endMinute { return $0.endMinute > $1.endMinute }
    return $0.id < $1.id
  }
  var groupStart = 0
  var columnEnds: [Double] = []
  var groupEnd = -Double.infinity
  for index in placements.indices {
    if placements[index].startMinute >= groupEnd {
      for previous in groupStart..<index { placements[previous].columns = columnEnds.count }
      groupStart = index
      columnEnds = []
    }
    let column = columnEnds.firstIndex { $0 <= placements[index].startMinute } ?? columnEnds.count
    if column == columnEnds.count {
      columnEnds.append(placements[index].displayEndMinute)
    } else {
      columnEnds[column] = placements[index].displayEndMinute
    }
    placements[index].column = column
    groupEnd = columnEnds.max() ?? placements[index].displayEndMinute
  }
  for index in groupStart..<placements.count { placements[index].columns = columnEnds.count }
  return CalendarDayLayout(start: start, end: end, hours: hours, events: placements)
}
