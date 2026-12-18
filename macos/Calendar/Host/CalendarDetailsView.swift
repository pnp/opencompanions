import SwiftUI

struct CalendarDetailsView: View {
  @ObservedObject var model: CalendarModel
  let event: CalendarEvent
  @FocusState private var backFocused: Bool

  var body: some View {
    VStack(alignment: .leading, spacing: CompanionStyle.gap) {
      HStack(alignment: .top, spacing: CompanionStyle.compact) {
        Button {
          model.closeDetails()
        } label: {
          Image(systemName: "arrow.left")
            .frame(width: CompanionStyle.controlHeight, height: CompanionStyle.controlHeight)
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Back to calendar").help("Back to calendar")
        .focused($backFocused)
        .keyboardShortcut(.leftArrow, modifiers: .command)
        VStack(alignment: .leading, spacing: CompanionStyle.compact) {
          Text(event.title).font(CompanionStyle.name)
            .strikethrough(event.cancelled)
            .lineLimit(2)
            .help(event.title)
            .accessibilityAddTraits(.isHeader)
          Label(
            CalendarStyle.interval(event, zone: model.timeZone, includeDate: true),
            systemImage: "clock"
          )
          .font(CompanionStyle.detail)
          Text(CalendarStyle.secondary(event)).font(CompanionStyle.detail).lineLimit(2)
            .foregroundStyle(CompanionStyle.secondaryInk)
          if event.recurring {
            Label("Recurring event", systemImage: "repeat").font(CompanionStyle.detail)
          }
        }
        .textSelection(.enabled)
        .privacySensitive()
      }
      actions
      Divider()
      ScrollView {
        VStack(alignment: .leading, spacing: CompanionStyle.gap) {
          person(
            name: event.organizer, address: event.organizerAddress,
            response: nil, id: "organizer", organizer: true)
          if !event.attendees.isEmpty || event.moreAttendees > 0 {
            VStack(alignment: .leading, spacing: CompanionStyle.gap) {
              Text("Attendees").font(CompanionStyle.detail).accessibilityAddTraits(.isHeader)
              ForEach(Array(event.attendees.enumerated()), id: \.offset) { _, attendee in
                person(
                  name: attendee.name, address: attendee.address,
                  response: response(attendee.response), id: attendee.id)
              }
              if event.moreAttendees > 0 {
                Text("\(event.moreAttendees) more attendees")
                  .font(CompanionStyle.detail).foregroundStyle(CompanionStyle.secondaryInk)
              }
            }
          }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.bottom, CompanionStyle.inset)
      }
    }
    .padding(CompanionStyle.gap)
    .onAppear { backFocused = true }
    .accessibilityLabel("Event details")
  }

  @ViewBuilder private var actions: some View {
    HStack(spacing: CompanionStyle.compact) {
      if event.canJoin(at: model.now) {
        Button {
          model.perform(.join, event: event)
        } label: {
          Label("Join", systemImage: "video").font(CompanionStyle.name)
            .padding(.horizontal, CompanionStyle.gap)
            .frame(minHeight: CompanionStyle.controlHeight)
            .foregroundStyle(CalendarStyle.selectedInk)
            .background(
              CompanionStyle.accent, in: RoundedRectangle(cornerRadius: CompanionStyle.radius))
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Join meeting")
      }
      if CalendarLink.url(event.webURL, kind: .outlook) != nil {
        Button("Open", systemImage: "arrow.up.right.square") {
          model.perform(.outlook, event: event)
        }
        .accessibilityLabel("Open in Outlook")
      }
      Spacer(minLength: 0)
      if model.actionBusy {
        ProgressView().controlSize(.mini).accessibilityLabel("Checking account")
      }
      if event.canJoin(at: model.now) {
        Button {
          model.perform(.copyLink, event: event)
        } label: {
          Image(systemName: "link")
            .frame(width: CompanionStyle.controlHeight, height: CompanionStyle.controlHeight)
        }
        .buttonStyle(.plain).accessibilityLabel("Copy meeting link").help("Copy meeting link")
      }
    }
    .controlSize(.large)
    .disabled(model.actionBusy)
  }

  private func person(
    name: String, address: String, response: String?, id: String, organizer: Bool = false
  ) -> some View {
    let display = name.isEmpty ? (address.isEmpty ? "Not provided" : address) : name
    let person = PersonRecord(
      id: id, name: display, title: "", department: "", office: "", email: address,
      chatURL: nil, mailURL: nil)
    return HStack(spacing: CompanionStyle.gap) {
      AvatarView(
        person: person, size: CalendarStyle.personAvatar, photo: model.photo(address: address))
      if organizer {
        ViewThatFits(in: .horizontal) {
          HStack(spacing: CompanionStyle.tight) {
            organizerName(display, address: address).fixedSize()
            Text("is the organizer").font(CompanionStyle.detail)
              .foregroundStyle(CompanionStyle.secondaryInk).fixedSize()
          }
          VStack(alignment: .leading, spacing: 2) {
            organizerName(display, address: address).lineLimit(2)
            Text("is the organizer").font(CompanionStyle.detail)
              .foregroundStyle(CompanionStyle.secondaryInk)
          }
        }
      } else {
        Text(display).font(CompanionStyle.body).lineLimit(2)
      }
      Spacer(minLength: 0)
      if let response {
        Text(response).font(CompanionStyle.caption).foregroundStyle(CompanionStyle.secondaryInk)
          .multilineTextAlignment(.trailing).fixedSize()
      }
    }
    .privacySensitive()
    .help(
      [display, address, response ?? "Organizer"].filter { !$0.isEmpty }.joined(separator: ", ")
    )
    .accessibilityElement(children: organizer ? .contain : .combine)
    .accessibilityLabel(organizer ? "Organizer" : "\(display), \(address), \(response ?? "")")
  }

  @ViewBuilder private func organizerName(_ display: String, address: String) -> some View {
    if Self.validAddress(address) {
      Button(display) { model.perform(.emailOrganizer, event: event) }
        .buttonStyle(.plain).font(CompanionStyle.name)
        .disabled(model.actionBusy)
        .accessibilityLabel("Email organizer, \(display), \(address)")
    } else {
      Text(display).font(CompanionStyle.name)
    }
  }

  private func response(_ value: String) -> String {
    switch value {
    case "accepted": return "Accepted"
    case "tentativelyAccepted": return "Tentative"
    case "declined": return "Declined"
    case "organizer": return "Organizer"
    default: return "No response"
    }
  }

  private static func validAddress(_ address: String) -> Bool {
    let pieces = address.split(separator: "@", omittingEmptySubsequences: false)
    let allowed = CharacterSet(
      charactersIn: "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789._+-@")
    return address.utf8.count <= 320 && pieces.count == 2 && pieces.allSatisfy { !$0.isEmpty }
      && address.unicodeScalars.allSatisfy(allowed.contains)
  }
}
