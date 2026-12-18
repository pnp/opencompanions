import AppKit
import SwiftUI

struct PeopleView: View {
  @ObservedObject var model: PeopleModel
  let dismiss: () -> Void
  let quit: () -> Void
  let clear: () -> Void
  @State private var showsWidgetHelp = false
  @State private var manualEmail = ""

  var body: some View {
    VStack(alignment: .leading, spacing: PeopleStyle.inset) {
      HStack(spacing: PeopleStyle.compact) {
        if model.selectedKey != nil && !showsAuthPrompt {
          Button {
            model.back()
          } label: {
            Label("Back", systemImage: "chevron.left")
          }
          .buttonStyle(.borderless)
          .accessibilityLabel(model.backLabel)
        } else {
          Image(systemName: "person.2.fill").font(PeopleStyle.symbol)
            .foregroundStyle(PeopleStyle.accent).accessibilityHidden(true)
          Text("People").font(PeopleStyle.title)
        }
        Spacer()
        if model.refreshing {
          ProgressView().controlSize(.small).accessibilityLabel("Refreshing people")
        }
        Button {
          model.refresh()
        } label: {
          Image(systemName: "arrow.clockwise")
            .frame(width: PeopleStyle.controlHeight, height: PeopleStyle.controlHeight)
        }
        .buttonStyle(.borderless)
        .disabled(model.refreshing).help("Refresh people")
        .accessibilityLabel("Refresh people")
        Menu {
          if let status = model.photoStatus { Text(status) }
          Button("Add a desktop widget") { showsWidgetHelp = true }
          if model.isEdgeMode {
            Button("Switch account") { model.switchEdgeAccount() }
          }
          Divider()
          Button("Clear local cache", action: clear)
          Button("Quit People", action: quit)
        } label: {
          Image(systemName: "gearshape")
            .frame(minWidth: PeopleStyle.controlHeight, minHeight: PeopleStyle.controlHeight)
        }
        .menuStyle(.borderlessButton).menuIndicator(.hidden).fixedSize()
        .accessibilityLabel("People settings").help("People settings")
        .popover(isPresented: $showsWidgetHelp) {
          VStack(alignment: .leading, spacing: PeopleStyle.gap) {
            Text("Add a People widget").font(PeopleStyle.smallName)
            Text("Right-click the desktop, choose Edit Widgets, then search for People.")
              .font(PeopleStyle.body).fixedSize(horizontal: false, vertical: true)
            Button("Done") { showsWidgetHelp = false }
          }
          .padding(PeopleStyle.inset)
          .frame(width: 280)
        }
      }
      if model.edgeInstallRequired {
        edgeInstallPrompt
      } else if let accounts = model.accountPickerAccounts {
        accountPicker(accounts)
      } else if model.manualAccountPrompt {
        accountPicker([])
      } else if let person = model.selected {
        card(person)
      } else if model.selectedKey != nil {
        VStack(alignment: .leading, spacing: PeopleStyle.section) {
          PeopleEmptyState(
            symbol: "person.crop.circle.badge.questionmark",
            title: model.refreshing ? "Loading this person…" : "Person unavailable",
            detail: "This selection is not available for the current account.")
          Spacer()
        }
      } else if model.snapshot == nil && model.refreshing {
        authProgressState
      } else {
        HStack(spacing: PeopleStyle.compact) {
          Image(systemName: "magnifyingglass")
            .foregroundStyle(PeopleStyle.secondaryInk).accessibilityHidden(true)
          TextField("Search these people", text: $model.query)
            .textFieldStyle(.roundedBorder)
            .controlSize(.large)
            .accessibilityLabel("Search cached people")
        }
        if model.people.isEmpty {
          VStack(alignment: .leading, spacing: PeopleStyle.section) {
            Spacer()
            PeopleEmptyState(
              symbol: model.query.isEmpty ? "person.2" : "magnifyingglass",
              title: emptyTitle,
              detail: model.snapshot == nil
                ? (model.isEdgeMode
                  ? "Refresh to sign in with Microsoft Edge."
                  : "Refresh to connect using Company Portal.")
                : model.query.isEmpty
                  ? "Refresh to check for relevant people." : "Try another name, role or email."
            )
            Spacer()
          }
        } else {
          ScrollView {
            LazyVStack(spacing: PeopleStyle.tight) {
              ForEach(model.people, id: \.id) { person in
                PeopleRowButton(person: person, photo: model.photo(for: person)) {
                  model.select(person)
                }
                .onAppear { model.loadPhoto(person) }
              }
            }
            .padding(PeopleStyle.tight)
          }
          .padding(-PeopleStyle.tight)
        }
      }
      Divider()
      HStack(alignment: .firstTextBaseline, spacing: PeopleStyle.compact) {
        if let snapshot = model.snapshot, !model.refreshing, !model.verifying,
          ["Cached people", "Up to date", "No relevant people yet", "Work account verified"]
            .contains(model.message)
        {
          PeopleFreshness(date: snapshot.refreshedDate, stale: model.homeIsStale)
        } else {
          HStack(spacing: PeopleStyle.compact) {
            if model.refreshing {
              ProgressView().controlSize(.mini).accessibilityHidden(true)
            }
            Text(model.message)
              .font(PeopleStyle.caption).foregroundStyle(PeopleStyle.secondaryInk)
              .fixedSize(horizontal: false, vertical: true)
              .layoutPriority(1)
          }
        }
        Spacer(minLength: 0)
        if model.selectedKey == nil, let snapshot = model.snapshot {
          Text(snapshot.people.count == 1 ? "1 person" : "\(snapshot.people.count) people")
            .font(PeopleStyle.caption).foregroundStyle(PeopleStyle.secondaryInk)
            .fixedSize()
        }
      }
    }
    .foregroundStyle(PeopleStyle.ink)
    .padding(PeopleStyle.panelInset)
    .frame(
      minWidth: 350, idealWidth: 390, maxWidth: .infinity, minHeight: 470, maxHeight: .infinity
    )
    .background(PeopleStyle.canvas)
    .onExitCommand {
      if !model.query.isEmpty { model.query = "" } else { dismiss() }
    }
  }

  private var showsAuthPrompt: Bool {
    model.edgeInstallRequired || model.accountPickerAccounts != nil || model.manualAccountPrompt
  }

  private var authProgressState: some View {
    VStack(spacing: PeopleStyle.gap) {
      Spacer()
      ProgressView()
        .controlSize(.regular)
        .accessibilityLabel(model.message)
      Text(model.message)
        .font(PeopleStyle.smallName)
        .multilineTextAlignment(.center)
      Text(
        model.isEdgeMode
          ? "Signing in silently in the background. This may take a few seconds."
          : "Connecting using Company Portal."
      )
      .font(PeopleStyle.body)
      .foregroundStyle(PeopleStyle.secondaryInk)
      .multilineTextAlignment(.center)
      .fixedSize(horizontal: false, vertical: true)
      Spacer()
    }
    .frame(maxWidth: .infinity)
    .padding(.horizontal, PeopleStyle.inset)
  }

  private var edgeInstallPrompt: some View {
    VStack(alignment: .leading, spacing: PeopleStyle.section) {
      Spacer()
      PeopleEmptyState(
        symbol: "arrow.down.circle",
        title: "Microsoft Edge is required",
        detail:
          "Edge sign-in mode uses Microsoft Edge in headless mode to sign in to Microsoft 365."
      )
      HStack(spacing: PeopleStyle.gap) {
        Button("Download Microsoft Edge") {
          NSWorkspace.shared.open(EdgeCDP.downloadURL)
        }
        .buttonStyle(.borderedProminent)
        .accessibilityHint("Opens aka.ms/edge-download in your browser")
        Button("Try again") { model.refresh() }
      }
      Spacer()
    }
  }

  private func accountPicker(_ accounts: [DiscoveredAccount]) -> some View {
    VStack(alignment: .leading, spacing: PeopleStyle.gap) {
      Text("Choose a Microsoft 365 account").font(PeopleStyle.smallName)
      Text(
        accounts.isEmpty
          ? "Enter your work email address to sign in with Microsoft Edge."
          : "Select the work account to use with Microsoft Edge sign-in."
      )
      .font(PeopleStyle.body)
      .foregroundStyle(PeopleStyle.secondaryInk)
      .fixedSize(horizontal: false, vertical: true)
      if !accounts.isEmpty {
        ScrollView {
          LazyVStack(alignment: .leading, spacing: PeopleStyle.tight) {
            ForEach(accounts) { account in
              Button {
                model.selectEdgeAccount(account.username)
              } label: {
                VStack(alignment: .leading, spacing: 2) {
                  if !account.displayName.isEmpty {
                    Text(account.displayName).font(PeopleStyle.smallName)
                  }
                  Text(account.username).font(PeopleStyle.caption)
                    .foregroundStyle(PeopleStyle.secondaryInk)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.vertical, PeopleStyle.tight)
                .padding(.horizontal, PeopleStyle.compact)
              }
              .buttonStyle(.bordered)
            }
          }
        }
        .frame(maxHeight: 220)
      }
      HStack(spacing: PeopleStyle.compact) {
        TextField("name@company.com", text: $manualEmail)
          .textFieldStyle(.roundedBorder)
          .onSubmit {
            if model.selectEdgeAccount(manualEmail) { manualEmail = "" }
          }
          .accessibilityLabel("Work email address")
        Button("Continue") {
          if model.selectEdgeAccount(manualEmail) { manualEmail = "" }
        }
        .disabled(
          !EdgeCDP.isValidLoginHint(manualEmail.trimmingCharacters(in: .whitespacesAndNewlines)))
      }
      Spacer()
    }
  }

  private var emptyTitle: String {
    if model.snapshot == nil {
      return model.refreshing ? "Connecting to your people" : "Your people, close at hand"
    }
    return model.query.isEmpty ? "No people yet" : "No matching people"
  }

  private func card(_ person: PersonRecord) -> some View {
    VStack(alignment: .leading, spacing: PeopleStyle.inset) {
      HStack(alignment: .top, spacing: PeopleStyle.gap) {
        AvatarView(person: person, size: PeopleStyle.portrait, photo: model.photo(for: person))
          .task(id: person.id) { model.loadPhoto(person) }
        VStack(alignment: .leading, spacing: PeopleStyle.tight) {
          Text(person.name).font(PeopleStyle.profileName).lineLimit(3)
            .fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
            .help(person.name)
          if !person.title.isEmpty {
            Text(person.title).font(PeopleStyle.detail).lineLimit(2)
              .foregroundStyle(PeopleStyle.secondaryInk).textSelection(.enabled)
              .help(person.title)
          }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
      }
      HStack(spacing: PeopleStyle.compact) {
        Button {
          model.open(person.chatURL)
        } label: {
          Label("Chat", systemImage: "bubble.left")
            .frame(maxWidth: .infinity, minHeight: PeopleStyle.controlHeight)
        }
        .buttonStyle(.borderedProminent)
        .disabled(!model.authorized || person.chatURL == nil)
        Button {
          model.open(person.mailURL)
        } label: {
          Label("Email", systemImage: "envelope")
            .frame(maxWidth: .infinity, minHeight: PeopleStyle.controlHeight)
        }
        .buttonStyle(.bordered)
        .disabled(!model.authorized || person.mailURL == nil)
      }
      if !model.authorized && !model.refreshing {
        Button(model.verifying ? "Verifying work account…" : "Verify work account") {
          model.verifySelected()
        }
        .disabled(model.verifying)
        .font(PeopleStyle.caption)
      }
      ProfileTabs(selection: model.detailSection) { model.selectSection($0) }
      ScrollView {
        VStack(alignment: .leading, spacing: PeopleStyle.inset) {
          if model.detailSection == .overview {
            if !person.email.isEmpty {
              contactDetail("Email", value: person.email, symbol: "envelope")
            }
            if !person.department.isEmpty {
              contactDetail("Department", value: person.department, symbol: "building.2")
            }
            if !person.office.isEmpty {
              contactDetail("Office", value: person.office, symbol: "mappin.and.ellipse")
            }
          } else {
            PersonaDetailsView(model: model)
          }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(PeopleStyle.tight)
      }
      .padding(-PeopleStyle.tight)
    }
  }

  private func contactDetail(_ label: String, value: String, symbol: String) -> some View {
    HStack(alignment: .top, spacing: PeopleStyle.gap) {
      Image(systemName: symbol).font(PeopleStyle.detail)
        .foregroundStyle(PeopleStyle.secondaryInk)
        .frame(width: PeopleStyle.inset).accessibilityHidden(true)
      VStack(alignment: .leading, spacing: PeopleStyle.tight) {
        Text(label).font(PeopleStyle.caption).foregroundStyle(PeopleStyle.secondaryInk)
        Text(value).font(PeopleStyle.body).textSelection(.enabled)
          .fixedSize(horizontal: false, vertical: true)
      }
    }
  }
}

struct PeopleRowButton: View {
  let person: PersonRecord
  var photo: Data? = nil
  let action: () -> Void
  @State private var hovered = false
  @FocusState private var focused: Bool

  var body: some View {
    Button(action: action) {
      HStack(spacing: PeopleStyle.gap) {
        AvatarView(person: person, photo: photo)
        VStack(alignment: .leading, spacing: PeopleStyle.tight) {
          Text(person.name).font(PeopleStyle.name).lineLimit(2)
          let detail = person.title.isEmpty ? person.email : person.title
          if !detail.isEmpty {
            Text(detail).font(PeopleStyle.caption)
              .foregroundStyle(PeopleStyle.secondaryInk).lineLimit(1)
          }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        Image(systemName: "chevron.right").font(PeopleStyle.caption)
          .foregroundStyle(PeopleStyle.secondaryInk).accessibilityHidden(true)
      }
      .foregroundStyle(PeopleStyle.ink)
      .padding(PeopleStyle.compact)
      .frame(maxWidth: .infinity, minHeight: PeopleStyle.rowHeight, alignment: .leading)
      .background {
        if hovered || focused {
          RoundedRectangle(cornerRadius: PeopleStyle.radius).fill(PeopleStyle.hoverSurface)
        }
      }
      .contentShape(Rectangle())
    }
    .buttonStyle(.plain)
    .focused($focused)
    .focusEffectDisabled()
    .overlay {
      if focused {
        RoundedRectangle(cornerRadius: PeopleStyle.radius)
          .strokeBorder(PeopleStyle.accent, lineWidth: 2)
      }
    }
    .onHover { hovered = $0 }
    .accessibilityLabel(person.name + (person.title.isEmpty ? "" : ", " + person.title))
    .accessibilityHint("Open profile")
  }
}
