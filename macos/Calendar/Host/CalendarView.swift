import SwiftUI

struct CalendarView: View {
  @ObservedObject var model: CalendarModel
  let dismiss: () -> Void
  let quit: () -> Void
  @State private var datePicker = false
  @State private var confirmClear = false
  @State private var showDiagnostic = false

  var body: some View {
    VStack(alignment: .leading, spacing: CompanionStyle.gap) {
      header
      navigation
      week
      if let message = model.message, !model.visibleEvents.isEmpty {
        Text(message).font(CompanionStyle.caption)
          .foregroundStyle(CompanionStyle.secondaryInk)
          .lineLimit(1).help(message)
          .accessibilityAddTraits(.updatesFrequently)
      }
      content
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(CalendarStyle.pane)
        .clipShape(RoundedRectangle(cornerRadius: CompanionStyle.radius))
      footer
    }
    .padding(CompanionStyle.panelInset)
    .frame(minWidth: 420, idealWidth: 470, minHeight: 500, idealHeight: 650)
    .background(CalendarStyle.windowSurface)
    .environment(\.timeZone, model.timeZone)
    .onExitCommand {
      if model.selectedEvent != nil {
        model.closeDetails()
      } else {
        dismiss()
      }
    }
    .confirmationDialog("Clear cached calendar?", isPresented: $confirmClear) {
      Button("Clear calendar cache", role: .destructive) { model.clear() }
      Button("Cancel", role: .cancel) {}
    } message: {
      Text(
        "This removes saved events from this Mac and its widgets. It does not delete events in Outlook."
      )
    }
  }

  private var header: some View {
    HStack(spacing: CompanionStyle.compact) {
      if let icon = NSImage(named: NSImage.Name("Calendar")) {
        Image(nsImage: icon).resizable().frame(width: 28, height: 28).accessibilityHidden(true)
      } else {
        Image(systemName: "calendar").font(CompanionStyle.symbol).accessibilityHidden(true)
      }
      Text("Calendar").font(CompanionStyle.title).fixedSize()
      Spacer(minLength: 0)
      if let next = model.nextJoinableEvent {
        Button {
          model.joinNext()
        } label: {
          Text("Join next: \(next.title)").font(CompanionStyle.detail).lineLimit(1)
            .frame(minHeight: CompanionStyle.controlHeight)
        }
        .buttonStyle(.plain).foregroundStyle(CompanionStyle.accent)
        .disabled(model.actionBusy)
        .accessibilityLabel("Join next: \(next.title)")
        .help("Join next: \(next.title)")
      }
      Menu {
        Button("Refresh", systemImage: "arrow.clockwise") { model.refresh() }
          .disabled(model.busy)
          .keyboardShortcut("r", modifiers: .command)
        Button("Clear cached calendar…", systemImage: "trash", role: .destructive) {
          confirmClear = true
        }
        Divider()
        Button("Quit Calendar") { quit() }.keyboardShortcut("q", modifiers: .command)
      } label: {
        Image(systemName: "gearshape")
          .frame(minWidth: CompanionStyle.controlHeight, minHeight: CompanionStyle.controlHeight)
      }
      .menuStyle(.borderlessButton).menuIndicator(.hidden).fixedSize()
      .accessibilityLabel("Calendar settings").help("Calendar settings")
    }
  }

  private var navigation: some View {
    HStack(spacing: CompanionStyle.compact) {
      Button {
        datePicker.toggle()
      } label: {
        HStack(spacing: CompanionStyle.tight) {
          Text(CalendarStyle.date(model.selectedDay, zone: model.timeZone, template: "EEEE d MMMM"))
            .font(CompanionStyle.name).lineLimit(1)
          Image(systemName: "chevron.down").font(CompanionStyle.caption)
        }
        .frame(minHeight: CompanionStyle.controlHeight)
      }
      .buttonStyle(.plain)
      .accessibilityLabel(
        "Choose date, \(CalendarStyle.date(model.selectedDay, zone: model.timeZone, template: "EEEE d MMMM yyyy"))"
      )
      .popover(isPresented: $datePicker) {
        VStack(alignment: .leading, spacing: CompanionStyle.gap) {
          DatePicker(
            "Selected date",
            selection: Binding(get: { model.selectedDay }, set: { model.changeDay($0) }),
            displayedComponents: .date
          )
          .datePickerStyle(.graphical)
          .environment(\.calendar, CalendarDate.calendar(model.timeZone))
          Button("Done") { datePicker = false }.keyboardShortcut(.defaultAction)
        }
        .padding(CompanionStyle.inset)
      }
      Spacer(minLength: 0)
      Button {
        model.goToday()
      } label: {
        Text("Today").font(CompanionStyle.detail)
          .padding(.horizontal, CompanionStyle.compact)
          .frame(minHeight: CompanionStyle.controlHeight)
          .background(CalendarStyle.pane, in: Capsule())
          .overlay(Capsule().strokeBorder(CompanionStyle.divider, lineWidth: 1))
          .clipShape(Capsule())
      }
      .buttonStyle(.plain).help("Go to today")
      .keyboardShortcut("t", modifiers: .command)
      Menu {
        Picker("Calendar view", selection: $model.viewMode) {
          ForEach(CalendarViewMode.allCases, id: \.self) { mode in
            Label(mode.rawValue, systemImage: mode == .day ? "calendar" : "list.bullet").tag(mode)
          }
        }
      } label: {
        Label(
          model.viewMode.rawValue, systemImage: model.viewMode == .day ? "calendar" : "list.bullet")
      }
      .font(CompanionStyle.detail)
      .menuStyle(.borderlessButton).menuIndicator(.visible)
      .frame(width: 100, height: CompanionStyle.controlHeight)
      .background(CalendarStyle.pane, in: RoundedRectangle(cornerRadius: CompanionStyle.radius))
      .accessibilityLabel("Calendar view").accessibilityValue(model.viewMode.rawValue)
    }
  }

  private var week: some View {
    HStack(spacing: CompanionStyle.tight) {
      Button {
        model.shiftWeek(-1)
      } label: {
        Image(systemName: "chevron.left")
          .frame(width: CompanionStyle.controlHeight, height: CompanionStyle.rowHeight)
      }
      .buttonStyle(.plain).accessibilityLabel("Previous week")
      .keyboardShortcut(.leftArrow, modifiers: [.command, .option])
      ForEach(0..<7, id: \.self) { offset in
        let day = CalendarDate.addingDays(
          offset, to: CalendarDate.monday(model.selectedDay, zone: model.timeZone),
          zone: model.timeZone)
        let calendar = CalendarDate.calendar(model.timeZone)
        let selected = calendar.isDate(day, inSameDayAs: model.selectedDay)
        let today = calendar.isDate(day, inSameDayAs: model.now)
        Button {
          model.changeDay(day)
        } label: {
          VStack(spacing: CompanionStyle.tight) {
            Text(CalendarStyle.date(day, zone: model.timeZone, template: "EEEEE"))
              .font(CompanionStyle.caption)
            CalendarDayCircle(
              number: calendar.component(.day, from: day), selected: selected, today: today)
          }
          .frame(maxWidth: .infinity, minHeight: CompanionStyle.rowHeight)
          .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(
          CalendarStyle.date(day, zone: model.timeZone, template: "EEEE d MMMM yyyy")
            + (today ? ", today" : "")
        )
        .accessibilityAddTraits(selected ? .isSelected : [])
      }
      Button {
        model.shiftWeek(1)
      } label: {
        Image(systemName: "chevron.right")
          .frame(width: CompanionStyle.controlHeight, height: CompanionStyle.rowHeight)
      }
      .buttonStyle(.plain).accessibilityLabel("Next week")
      .keyboardShortcut(.rightArrow, modifiers: [.command, .option])
    }
  }

  @ViewBuilder private var content: some View {
    if let event = model.selectedEvent {
      CalendarDetailsView(model: model, event: event)
    } else if model.visibleEvents.isEmpty && (model.busy || model.blockingSearch) {
      VStack(spacing: CompanionStyle.gap) {
        ProgressView()
        Text("Loading calendar…")
          .font(CompanionStyle.detail).foregroundStyle(CompanionStyle.secondaryInk)
      }
      .accessibilityElement(children: .combine)
    } else if model.visibleEvents.isEmpty {
      empty
    } else if model.viewMode == .agenda {
      CalendarAgendaView(
        events: model.agendaEvents, day: model.selectedDay, zone: model.timeZone,
        now: model.now, select: model.select)
    } else {
      CalendarDayView(
        events: model.dayEvents, day: model.selectedDay, zone: model.timeZone,
        now: model.now, select: model.select)
    }
  }

  private var empty: some View {
    VStack(spacing: CompanionStyle.gap) {
      Image(systemName: model.message == nil ? "calendar" : "calendar.badge.exclamationmark")
        .font(CompanionStyle.title).foregroundStyle(CompanionStyle.secondaryInk)
        .accessibilityHidden(true)
      Text(
        model.registrationRequired
          ? "Calendar access needs setup"
          : model.message != nil
            ? "Calendar unavailable"
            : (model.snapshot == nil ? "Your calendar, close at hand" : "No events")
      )
      .font(CompanionStyle.name)
      Text(
        model.registrationRequired
          ? "This app registration is not preauthorized for Calendar. Use an approved registration."
          : model.snapshot == nil
            ? (model.message == nil
              ? "Refresh to connect your work calendar." : "No saved events are available.")
            : model.viewMode == .day
              ? "There are no saved events for this day."
              : "There are no saved events for these seven days."
      )
      .font(CompanionStyle.detail).foregroundStyle(CompanionStyle.secondaryInk)
      .multilineTextAlignment(.center)
      HStack {
        Button(model.message == nil ? "Refresh calendar" : "Try again") { model.refresh() }
          .disabled(model.busy)
        if let message = model.message {
          Button {
            showDiagnostic.toggle()
          } label: {
            Image(systemName: "info.circle")
          }
          .buttonStyle(.plain).accessibilityLabel("Calendar error details: \(message)")
          .help(message)
          .popover(isPresented: $showDiagnostic) {
            Text(message).font(CompanionStyle.detail).textSelection(.enabled)
              .padding(CompanionStyle.inset).frame(maxWidth: 320)
          }
        }
      }
    }
    .padding(CompanionStyle.inset)
  }

  private var footer: some View {
    HStack(spacing: CompanionStyle.compact) {
      if model.updatingCachedResults || (model.busy && !model.visibleEvents.isEmpty) {
        ProgressView().controlSize(.mini).accessibilityLabel("Updating calendar")
      }
      if let snapshot = model.snapshot {
        Text(
          "Updated \(CalendarStyle.date(snapshot.refreshedDate, zone: model.timeZone, template: "d MMM yyyy")), \(CalendarStyle.time(snapshot.refreshedDate, zone: model.timeZone))"
        )
        .lineLimit(1)
      }
      Spacer(minLength: 0)
      if model.snapshot?.partial == true {
        Text("Some events may be missing").lineLimit(2)
      }

    }
    .font(CompanionStyle.caption).foregroundStyle(CompanionStyle.secondaryInk)
  }
}

struct CalendarDayCircle: View {
  let number: Int
  let selected: Bool
  let today: Bool

  var body: some View {
    Text(String(number)).font(CompanionStyle.name).monospacedDigit()
      .foregroundStyle(
        selected ? CalendarStyle.selectedInk : today ? CompanionStyle.accent : CompanionStyle.ink
      )
      .frame(width: CalendarStyle.dayDiameter, height: CalendarStyle.dayDiameter)
      .background {
        if selected { Circle().fill(CompanionStyle.accent) }
      }
  }
}
