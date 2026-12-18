import SwiftUI

struct FilesFiltersView: View {
  @ObservedObject var model: FilesModel
  @State private var choosingPeople = false
  @State private var choosingTypes = false

  var body: some View {
    VStack(alignment: .leading, spacing: CompanionStyle.compact) {
      HStack(spacing: CompanionStyle.compact) {
        Menu {
          ForEach(FileActivity.allCases, id: \.self) { activity in
            Button {
              model.selectActivity(activity)
            } label: {
              if model.activity == activity {
                Label(activityLabel(activity), systemImage: "checkmark")
              } else {
                Text(activityLabel(activity))
              }
            }
          }
        } label: {
          Label(
            chipTitle,
            systemImage: model.people.isEmpty ? "person.crop.circle" : "line.3.horizontal.decrease")
        }
        .help("Filter by file activity")
        .accessibilityLabel("Activity: \(activityLabel(model.activity))")
        Button {
          choosingTypes.toggle()
        } label: {
          HStack(spacing: CompanionStyle.tight) {
            Image(systemName: "doc.on.doc").font(CompanionStyle.detail)
              .frame(width: 18, height: 18).accessibilityHidden(true)
            Text(model.typeLabel)
            Image(systemName: "chevron.down").font(CompanionStyle.caption).accessibilityHidden(true)
          }
        }
        .accessibilityLabel(
          "File types: \(model.showAll ? "All" : model.types.map(\.title).joined(separator: ", "))"
        )
        .popover(isPresented: $choosingTypes) {
          FilesTypePicker(model: model) { choosingTypes = false }
        }
        Button {
          choosingPeople.toggle()
          if choosingPeople { model.loadPeople() }
        } label: {
          Label("People", systemImage: "person.badge.plus")
        }
        .help("Filter by people").accessibilityLabel("Filter by people")
        .disabled(model.snapshot == nil)
        .popover(isPresented: $choosingPeople) {
          FilesPeoplePicker(model: model) { choosingPeople = false }
        }
        Spacer(minLength: 0)
      }
      .controlSize(.large)
      if !model.people.isEmpty {
        HStack(spacing: CompanionStyle.compact) {
          ForEach(Array(model.people.prefix(2)), id: \.self) { address in
            personChip(address)
          }
          if model.people.count > 2 {
            Button("+\(model.people.count - 2)") {
              choosingPeople = true
              model.loadPeople()
            }
            .accessibilityLabel("Show all \(model.people.count) selected people")
          }
        }
      }
    }
  }

  private var chipTitle: String {
    if model.activity == .related { return model.people.isEmpty ? "Me" : "Related" }
    return model.activity.title
  }

  private func activityLabel(_ activity: FileActivity) -> String {
    let subject = model.people.isEmpty ? "me" : "selected people"
    switch activity {
    case .related: return "Related to \(subject)"
    case .created: return "Created by \(subject)"
    case .edited: return "Modified by \(subject)"
    case .shared: return model.people.isEmpty ? "Shared with me" : "Shared by selected people"
    case .all: return "All accessible files"
    }
  }

  private func personChip(_ address: String) -> some View {
    HStack(spacing: CompanionStyle.tight) {
      Text(model.personName(address))
        .font(CompanionStyle.detail).lineLimit(1)
      Button {
        model.removePerson(address)
      } label: {
        Image(systemName: "xmark")
      }
      .buttonStyle(.plain)
      .accessibilityLabel("Remove \(address) filter")
    }
    .padding(.horizontal, CompanionStyle.compact).padding(.vertical, CompanionStyle.tight)
    .background(CompanionStyle.hoverSurface, in: Capsule())
  }

}

struct FilesPeoplePicker: View {
  @ObservedObject var model: FilesModel
  let done: () -> Void

  var body: some View {
    VStack(alignment: .leading, spacing: CompanionStyle.gap) {
      Text("People").font(CompanionStyle.name)
      TextField(
        "Find a person",
        text: Binding(
          get: { model.peopleQuery }, set: { model.peopleQueryEdited($0) })
      )
      .textFieldStyle(.roundedBorder).onSubmit { model.loadPeople() }
      if let message = model.peopleMessage {
        Text(message).font(CompanionStyle.detail)
        Button("Try again") { model.loadPeople() }
      }
      ZStack {
        ScrollView {
          LazyVStack(alignment: .leading, spacing: 0) {
            ForEach(model.peopleChoices) { person in
              Button {
                model.togglePerson(person)
              } label: {
                HStack(spacing: CompanionStyle.compact) {
                  if let data = model.personPhoto(person), let image = PhotoImage.image(data) {
                    Image(nsImage: image).resizable().scaledToFill()
                      .frame(width: 28, height: 28).clipShape(Circle())
                      .accessibilityHidden(true)
                  } else {
                    Text(person.initials).font(CompanionStyle.caption)
                      .frame(width: 28, height: 28)
                      .background(CompanionStyle.hoverSurface, in: Circle())
                      .accessibilityHidden(true)
                  }
                  VStack(alignment: .leading) {
                    Text(person.name).lineLimit(1)
                    Text(person.email).font(CompanionStyle.caption)
                      .foregroundStyle(CompanionStyle.secondaryInk).lineLimit(1)
                  }
                  Spacer()
                  Image(
                    systemName: model.people.contains(person.email)
                      ? "checkmark.circle.fill" : "circle")
                }
                .padding(.vertical, CompanionStyle.compact).contentShape(Rectangle())
              }.buttonStyle(.plain)
                .disabled(model.people.count >= 5 && !model.people.contains(person.email))
                .accessibilityLabel(
                  "\(model.people.contains(person.email) ? "Remove" : "Select") \(person.name)")
            }
          }
        }
        if model.peopleLoading && model.peopleChoices.isEmpty {
          VStack(spacing: CompanionStyle.compact) {
            ProgressView().controlSize(.small)
            Text("Searching…").font(CompanionStyle.detail)
          }
        } else if model.peopleChoices.isEmpty && model.peopleMessage == nil {
          Text(model.peopleQuery.isEmpty ? "No people available." : "No matching people.")
            .font(CompanionStyle.detail).foregroundStyle(CompanionStyle.secondaryInk)
        }
      }.frame(height: 220)
      Text("Choose up to five people.")
        .font(CompanionStyle.caption).foregroundStyle(CompanionStyle.secondaryInk)
      HStack {
        if !model.people.isEmpty {
          Button("Clear people") {
            model.people = []
            model.edited()
          }
        }
        Spacer()
        Button("Done", action: done)
      }
    }.padding(CompanionStyle.panelInset).frame(width: 340).controlSize(.regular)
  }
}

struct FilesTypePicker: View {
  @ObservedObject var model: FilesModel
  let done: () -> Void
  var body: some View {
    VStack(alignment: .leading, spacing: CompanionStyle.gap) {
      Text("File types").font(CompanionStyle.name)
      ForEach(FileKind.documents, id: \.self) { kind in
        Toggle(
          isOn: Binding(
            get: { model.types.contains(kind) },
            set: { model.setType(kind, enabled: $0) })
        ) {
          HStack(spacing: CompanionStyle.compact) {
            FileArtwork(asset: kind.artworkAsset, size: 18)
              .frame(width: 18, height: 18).clipped().accessibilityHidden(true)
            Text(kind.title)
          }
        }.toggleStyle(.checkbox).disabled(model.showAll)
      }
      Divider()
      Toggle(
        "Show all",
        isOn: Binding(
          get: { model.showAll },
          set: { model.setShowAll($0) })
      ).toggleStyle(.checkbox)
      Text("Include Markdown, JSON and other file types.")
        .font(CompanionStyle.caption).foregroundStyle(CompanionStyle.secondaryInk)
      HStack {
        Spacer()
        Button("Done", action: done)
      }
    }.padding(CompanionStyle.panelInset).frame(width: 260).controlSize(.regular)
  }
}
