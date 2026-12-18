import SwiftUI

struct PersonaDetailsView: View {
  @ObservedObject var model: PeopleModel

  var body: some View {
    VStack(alignment: .leading, spacing: PeopleStyle.inset) {
      if model.detailsLoading {
        HStack(spacing: PeopleStyle.compact) {
          ProgressView().controlSize(.small)
          Text("Loading \(model.detailSection.title.lowercased())…").font(PeopleStyle.detail)
        }
        .accessibilityElement(children: .combine)
      } else if let message = model.detailMessage {
        failure(message)
      } else if let details = model.details {
        if details.status != .ready {
          failure(details.status.message)
        } else if let organization = details.organization {
          organizationView(organization)
        } else if let files = details.files {
          filesView(files)
        }
      } else {
        failure("Choose this section again to load details.")
      }
    }
    .frame(maxWidth: .infinity, alignment: .leading)
  }

  private func failure(_ message: String) -> some View {
    VStack(alignment: .leading, spacing: PeopleStyle.gap) {
      Text(message).font(PeopleStyle.detail).foregroundStyle(PeopleStyle.secondaryInk)
        .fixedSize(horizontal: false, vertical: true)
      Button("Try again") { model.selectSection(model.detailSection, retry: true) }
    }
  }

  private func organizationView(_ organization: OrganizationDetails) -> some View {
    VStack(alignment: .leading, spacing: PeopleStyle.gap) {
      Text("Reports to").font(PeopleStyle.name)
      if organization.managerStatus != .ready {
        Text(organization.managerStatus.message).font(PeopleStyle.detail)
          .foregroundStyle(PeopleStyle.secondaryInk)
      } else if let manager = organization.manager {
        PeopleRowButton(person: manager, photo: model.photo(for: manager)) {
          model.selectRelated(manager)
        }
        .onAppear { model.loadPhoto(manager) }
      } else {
        Text("No manager listed").font(PeopleStyle.detail).foregroundStyle(PeopleStyle.secondaryInk)
      }
      Divider()
      Text("Direct reports").font(PeopleStyle.name)
      if organization.reportsStatus != .ready {
        Text(organization.reportsStatus.message).font(PeopleStyle.detail)
          .foregroundStyle(PeopleStyle.secondaryInk)
      } else if organization.reports.isEmpty {
        Text("No direct reports listed").font(PeopleStyle.detail).foregroundStyle(
          PeopleStyle.secondaryInk)
      } else {
        ForEach(organization.reports, id: \.id) { person in
          PeopleRowButton(person: person, photo: model.photo(for: person)) {
            model.selectRelated(person)
          }
          .onAppear { model.loadPhoto(person) }
        }
      }
      if organization.more {
        Text("Showing up to 20 direct reports.").font(PeopleStyle.caption)
          .foregroundStyle(PeopleStyle.secondaryInk)
      }
      Button {
        model.selectSection(.organization, retry: true)
      } label: {
        Label("Refresh organization", systemImage: "arrow.clockwise")
      }
      .buttonStyle(.borderless).font(PeopleStyle.detail).foregroundStyle(PeopleStyle.accent)
    }
  }

  private func filesView(_ files: FileDetails) -> some View {
    VStack(alignment: .leading, spacing: PeopleStyle.gap) {
      Text("Files this person created or edited that you can access.")
        .font(PeopleStyle.caption).foregroundStyle(PeopleStyle.secondaryInk)
      if files.items.isEmpty {
        Text("No related files found").font(PeopleStyle.name)
      } else {
        ForEach(files.items) { file in
          Button {
            model.openFile(file)
          } label: {
            HStack(alignment: .top, spacing: PeopleStyle.gap) {
              FileArtwork(
                asset: file.iconAsset ?? "", name: file.name, size: PeopleStyle.widgetAvatar)
              VStack(alignment: .leading, spacing: PeopleStyle.tight) {
                Text(file.name).font(PeopleStyle.name).lineLimit(2).multilineTextAlignment(.leading)
                if !file.location.isEmpty {
                  Text(file.location).font(PeopleStyle.caption)
                    .foregroundStyle(PeopleStyle.secondaryInk).lineLimit(1)
                }
                if file.url == nil {
                  Text("No supported link").font(PeopleStyle.caption)
                    .foregroundStyle(PeopleStyle.secondaryInk)
                }
              }
              .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(.vertical, PeopleStyle.compact)
            .contentShape(Rectangle())
          }
          .buttonStyle(.borderless)
          .foregroundStyle(PeopleStyle.ink)
          .disabled(file.url == nil)
          .help("Open file in your browser")
          .accessibilityLabel("Open \(file.name)")
        }
      }
      if files.more {
        Text("More results may be available.").font(PeopleStyle.caption)
          .foregroundStyle(PeopleStyle.secondaryInk)
      }
      Button {
        model.selectSection(.files, retry: true)
      } label: {
        Label("Refresh files", systemImage: "arrow.clockwise")
      }
      .buttonStyle(.borderless).font(PeopleStyle.detail).foregroundStyle(PeopleStyle.accent)
    }
  }
}
