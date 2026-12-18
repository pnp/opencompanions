import SwiftUI

struct CalendarAgendaView: View {
  let events: [CalendarEvent]
  let day: Date
  let zone: TimeZone
  let now: Date
  let select: (CalendarEvent) -> Void

  private var days: [Date] {
    (0..<7).map { CalendarDate.addingDays($0, to: day, zone: zone) }
      .filter { date in events.contains { $0.occurs(on: date, zone: zone) } }
  }

  var body: some View {
    ScrollViewReader { reader in
      ScrollView {
        LazyVStack(alignment: .leading, spacing: CompanionStyle.compact) {
          Color.clear.frame(height: 1).id("agenda-top")
          ForEach(days, id: \.self) { date in
            let rows = events.filter {
              return $0.occurs(on: date, zone: zone)
            }.sorted {
              if $0.allDay != $1.allDay { return $0.allDay }
              return $0.startDate == $1.startDate ? $0.id < $1.id : $0.startDate < $1.startDate
            }
            VStack(alignment: .leading, spacing: CompanionStyle.tight) {
              HStack {
                Text(CalendarStyle.date(date, zone: zone, template: "EEEE d MMMM"))
                  .font(CompanionStyle.smallName)
                if CalendarDate.calendar(zone).isDate(date, inSameDayAs: now) {
                  Text("Today").font(CompanionStyle.label).foregroundStyle(
                    CompanionStyle.secondaryInk)
                }
              }
              .padding(.top, CompanionStyle.compact)
              .accessibilityAddTraits(.isHeader)
              ForEach(rows) { event in
                CalendarAgendaRow(event: event, zone: zone) { select(event) }
              }
            }
          }
        }
        .padding(.horizontal, CompanionStyle.gap)
        .padding(.bottom, CompanionStyle.compact)
      }
      .onChange(of: day) { _, _ in reader.scrollTo("agenda-top", anchor: .top) }
    }
    .accessibilityLabel("Seven-day agenda")
  }
}

private struct CalendarAgendaRow: View {
  let event: CalendarEvent
  let zone: TimeZone
  let select: () -> Void

  var body: some View {
    Button(action: select) {
      HStack(spacing: CompanionStyle.compact) {
        Text(event.allDay ? "All day" : CalendarStyle.time(event.startDate, zone: zone))
          .font(CompanionStyle.caption).monospacedDigit()
          .foregroundStyle(CompanionStyle.secondaryInk)
          .frame(width: 42, alignment: .leading)
        RoundedRectangle(cornerRadius: 2).fill(CalendarStyle.eventStripe(event))
          .frame(width: 3, height: 30)
        VStack(alignment: .leading, spacing: 2) {
          Text(event.title).font(CalendarStyle.eventTitle).lineLimit(1).strikethrough(
            event.cancelled)
          Text(CalendarStyle.secondary(event))
            .font(CalendarStyle.eventDetail).lineLimit(1)
            .foregroundStyle(CompanionStyle.secondaryInk)
        }
        Spacer(minLength: 0)
        if event.recurring {
          Image(systemName: "repeat").font(CompanionStyle.caption)
            .foregroundStyle(CompanionStyle.secondaryInk).accessibilityHidden(true)
        }
      }
      .padding(.vertical, CompanionStyle.tight)
      .padding(.horizontal, CompanionStyle.tight)
      .frame(maxWidth: .infinity, minHeight: CompanionStyle.rowHeight, alignment: .leading)
      .contentShape(Rectangle())
    }
    .buttonStyle(.plain)
    .accessibilityLabel(CalendarStyle.summary(event, zone: zone))
    .help(CalendarStyle.summary(event, zone: zone))
  }
}
