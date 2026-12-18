import SwiftUI

struct CalendarDayView: View {
  let events: [CalendarEvent]
  let day: Date
  let zone: TimeZone
  let now: Date
  let select: (CalendarEvent) -> Void

  private var layout: CalendarDayLayout {
    createCalendarDayLayout(events: events, day: day, zone: zone)
  }

  var body: some View {
    VStack(spacing: 0) {
      let allDay = events.filter { $0.allDay && $0.occurs(on: day, zone: zone) }
      if !allDay.isEmpty {
        HStack(alignment: .top, spacing: CompanionStyle.compact) {
          Text("All day").font(CompanionStyle.caption)
            .foregroundStyle(CompanionStyle.secondaryInk)
            .frame(width: CalendarStyle.timeGutter, alignment: .trailing)
            .padding(.top, CompanionStyle.compact)
          ScrollView {
            VStack(spacing: CompanionStyle.tight) {
              ForEach(allDay) { event in
                Button {
                  select(event)
                } label: {
                  HStack {
                    Text(event.title).font(CompanionStyle.name).lineLimit(2)
                      .strikethrough(event.cancelled)
                    Spacer(minLength: 0)
                    if event.cancelled { Image(systemName: "xmark.circle") }
                  }
                  .padding(CompanionStyle.compact)
                  .frame(
                    maxWidth: .infinity, minHeight: CompanionStyle.controlHeight,
                    alignment: .leading
                  )
                  .background(
                    CalendarStyle.eventSurface(event), in: RoundedRectangle(cornerRadius: 5))
                }
                .buttonStyle(.plain)
                .accessibilityLabel(CalendarStyle.summary(event, zone: zone))
              }
            }
          }
          .frame(maxHeight: min(CGFloat(allDay.count) * 44, 104))
        }
        .padding(.vertical, CompanionStyle.compact)
        Divider()
      }
      GeometryReader { geometry in
        let value = layout
        let columns = value.events.map(\.columns).max() ?? 1
        let width = max(
          geometry.size.width,
          CalendarStyle.timeGutter + CompanionStyle.compact
            + CGFloat(columns) * CalendarStyle.minimumColumn)
        ScrollViewReader { reader in
          ScrollView([.vertical, .horizontal]) {
            timeline(value, width: width)
          }
          .onAppear { scroll(reader, layout: value) }
          .onChange(of: CalendarDate.dayID(day, zone: zone)) { _, _ in
            scroll(reader, layout: layout)
          }
        }
      }
    }
    .padding(.horizontal, CompanionStyle.compact)
    .accessibilityLabel("Day calendar")
  }

  private func timeline(_ layout: CalendarDayLayout, width: CGFloat) -> some View {
    let height = CGFloat(layout.minutes / 60) * CalendarStyle.timelineHour
    let gutter = CalendarStyle.timeGutter + CompanionStyle.compact
    let labels = CalendarStyle.hourLabels(layout.hours, zone: zone)
    return ZStack(alignment: .topLeading) {
      VStack(spacing: 0) {
        ForEach(Array(layout.hours.enumerated()), id: \.offset) { index, hour in
          HStack(alignment: .top, spacing: CompanionStyle.compact) {
            Text(labels[index])
              .font(CompanionStyle.caption).monospacedDigit()
              .foregroundStyle(CompanionStyle.secondaryInk)
              .frame(width: CalendarStyle.timeGutter, alignment: .trailing)
              .opacity(abs(now.timeIntervalSince(hour)) < 15 * 60 ? 0 : 1)
              .accessibilityHidden(abs(now.timeIntervalSince(hour)) < 15 * 60)
            Rectangle().fill(CompanionStyle.divider).frame(height: 1)
              .padding(.top, 7)
          }
          .frame(height: CalendarStyle.timelineHour, alignment: .top)
          .id(index)
        }
      }
      if now >= layout.start && now < layout.end {
        HStack(spacing: CompanionStyle.tight) {
          Text(CalendarStyle.time(now, zone: zone))
            .font(CompanionStyle.label).monospacedDigit()
            .frame(width: CalendarStyle.timeGutter, alignment: .trailing)
            .background(CalendarStyle.pane)
          Rectangle().frame(height: 2)
        }
        .foregroundStyle(CalendarStyle.currentTime)
        .offset(
          y: CGFloat(now.timeIntervalSince(layout.start) / 3600) * CalendarStyle.timelineHour + 7
        )
        .allowsHitTesting(false)
        .accessibilityLabel("Current time, \(CalendarStyle.time(now, zone: zone))")
      }
      ForEach(layout.events) { placement in
        let columnWidth = (width - gutter) / CGFloat(placement.columns)
        let eventHeight =
          CGFloat(placement.displayEndMinute - placement.startMinute)
          / 60 * CalendarStyle.timelineHour
        Button {
          select(placement.event)
        } label: {
          CalendarTimelineEvent(
            event: placement.event, height: eventHeight)
        }
        .buttonStyle(.plain)
        .frame(
          width: columnWidth - CompanionStyle.tight, height: eventHeight, alignment: .topLeading
        )
        .offset(
          x: gutter + CGFloat(placement.column) * columnWidth,
          y: CGFloat(placement.startMinute / 60) * CalendarStyle.timelineHour + 7
        )
        .accessibilityLabel(CalendarStyle.summary(placement.event, zone: zone))
        .help(CalendarStyle.summary(placement.event, zone: zone))
      }
    }
    .frame(
      width: width, height: height + CalendarStyle.minimumEventHeight + CompanionStyle.inset,
      alignment: .topLeading
    )
    .padding(.top, CompanionStyle.compact)
  }

  private func scroll(_ reader: ScrollViewProxy, layout: CalendarDayLayout) {
    reader.scrollTo(
      CalendarStyle.initialHour(day: day, now: now, zone: zone, hours: layout.hours), anchor: .top)
  }
}

private struct CalendarTimelineEvent: View {
  let event: CalendarEvent
  let height: CGFloat
  @Environment(\.colorSchemeContrast) private var contrast

  var body: some View {
    HStack(alignment: .top, spacing: CompanionStyle.compact) {
      Rectangle().fill(CalendarStyle.eventStripe(event)).frame(width: 3)
      VStack(alignment: .leading, spacing: 2) {
        HStack(spacing: 2) {
          Text(event.title).font(CalendarStyle.eventTitle).lineLimit(height >= 70 ? 2 : 1)
            .strikethrough(event.cancelled)
          if event.recurring {
            Image(systemName: "repeat").font(CompanionStyle.caption).accessibilityHidden(true)
          }
        }
        if height >= CalendarStyle.minimumEventHeight - 0.1 {
          Text(CalendarStyle.secondary(event)).font(CalendarStyle.eventDetail).lineLimit(1)
            .foregroundStyle(CompanionStyle.secondaryInk)
        }
      }
      .padding(.vertical, CompanionStyle.tight)
      Spacer(minLength: 0)
    }
    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    .background(CalendarStyle.eventSurface(event))
    .clipShape(RoundedRectangle(cornerRadius: 5))
    .overlay {
      RoundedRectangle(cornerRadius: 5)
        .stroke(contrast == .increased ? CompanionStyle.ink : CompanionStyle.divider, lineWidth: 1)
    }
    .contentShape(Rectangle())
  }
}
