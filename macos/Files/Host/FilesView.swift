import SwiftUI

struct FilesView: View {
  @ObservedObject var model: FilesModel
  let dismiss: () -> Void
  let quit: () -> Void
  @State private var settings = false
  @State private var confirmClear = false
  @FocusState private var searchFocused: Bool
  @State private var listHeight: CGFloat = 0
  @State private var endPosition = CGFloat.infinity

  var body: some View {
    VStack(alignment: .leading, spacing: CompanionStyle.inset) {
      HStack {
        HStack(spacing: CompanionStyle.compact) {
          if let icon = NSImage(named: NSImage.Name("Files")) {
            Image(nsImage: icon).resizable().frame(width: 28, height: 28)
          } else {
            Image(systemName: "doc.text.magnifyingglass")
          }
          Text("File Search")
        }.font(CompanionStyle.title)
        Spacer()
        Button {
          settings.toggle()
        } label: {
          Image(systemName: "gearshape")
        }
        .help("Files settings").accessibilityLabel("Files settings")
        .popover(isPresented: $settings) { settingsView }
      }
      HStack(spacing: CompanionStyle.compact) {
        Image(systemName: "magnifyingglass").foregroundStyle(CompanionStyle.secondaryInk)
        TextField(
          model.smartSearch
            ? "Search files or ask a question" : "Type a file name or words in content",
          text: Binding(
            get: { model.query },
            set: {
              model.updateQuery($0)
            })
        )
        .textFieldStyle(.plain)
        .focused($searchFocused)
        .onSubmit { model.search() }
        .accessibilityLabel("Search files")
        if model.usesWorkIQ {
          Button {
            model.search()
          } label: {
            Image(systemName: "arrow.up.circle.fill")
          }
          .buttonStyle(.plain)
          .disabled(model.busy)
          .help("Submit question with Work IQ Ask")
          .accessibilityLabel("Submit question with Work IQ Ask")
        }
        if !model.query.isEmpty {
          Button {
            model.myFiles()
          } label: {
            Image(systemName: "xmark.circle.fill")
          }
          .buttonStyle(.plain).accessibilityLabel("Clear search")
        }
      }
      .padding(CompanionStyle.gap)
      .background(
        CompanionStyle.hoverSurface, in: RoundedRectangle(cornerRadius: CompanionStyle.radius)
      )
      .overlay(
        RoundedRectangle(cornerRadius: CompanionStyle.radius)
          .stroke(searchFocused ? CompanionStyle.accent : .clear, lineWidth: 2))
      HStack {
        if model.usesWorkIQ {
          Text("Work IQ Ask. Press Return to submit. May incur charges using Copilot Credits.")
            .font(CompanionStyle.caption).foregroundStyle(CompanionStyle.secondaryInk)
            .fixedSize(horizontal: false, vertical: true)
        } else {
          FilesFiltersView(model: model)
        }
      }
      if let message = model.message {
        Text(message).font(CompanionStyle.detail)
          .foregroundStyle(CompanionStyle.secondaryInk)
          .fixedSize(horizontal: false, vertical: true)
          .accessibilityAddTraits(.updatesFrequently)
      }
      HStack {
        Text(listTitle).font(CompanionStyle.smallName)
        Spacer()
        if !model.usesWorkIQ {
          Button {
            model.search(refresh: true)
          } label: {
            Image(systemName: "arrow.clockwise")
          }
          .help("Refresh files").accessibilityLabel("Refresh files").disabled(model.busy)
        }
      }
      ZStack {
        if model.visible.isEmpty {
          VStack(spacing: CompanionStyle.gap) {
            Image(systemName: model.snapshot == nil ? "doc.text.magnifyingglass" : "doc")
              .font(CompanionStyle.title).foregroundStyle(CompanionStyle.secondaryInk)
            Text(
              !model.hasTypes
                ? "Choose a file type"
                : awaitingQuestion
                  ? "Find a document by context"
                  : model.snapshot == nil ? "Your work files, close at hand" : "No matching files"
            )
            .font(CompanionStyle.name)
            Text(
              !model.hasTypes
                ? "Select a document type or enable Show all in Type."
                : awaitingQuestion
                  ? "Describe what you remember, then press Return."
                  : model.snapshot == nil
                    ? "Connect through Company Portal to find documents."
                    : "Try another name or describe the document with Work IQ Ask."
            )
            .font(CompanionStyle.detail).foregroundStyle(CompanionStyle.secondaryInk)
            .multilineTextAlignment(.center)
            if !model.busy && model.hasTypes && !model.usesWorkIQ {
              Button("Search files") { model.search() }
            }
          }
          .frame(maxWidth: .infinity, maxHeight: .infinity)
          .opacity(model.isSearching ? 0 : 1)
          .accessibilityHidden(model.isSearching)
          .allowsHitTesting(!model.isSearching)
        } else {
          ScrollViewReader { reader in
            ScrollView {
              LazyVStack(spacing: 0) {
                Color.clear.frame(height: 1).id("files-top")
                ForEach(model.visible) { file in
                  FilesRow(
                    file: file, smart: model.snapshot?.isSmart == true,
                    opening: model.openingFileID == file.id,
                    activate: { model.open(file) },
                    copyLink: { model.copyLink(file) })
                  Divider().padding(.leading, 68)
                }
                GeometryReader { proxy in
                  Color.clear.preference(
                    key: FilesEndPosition.self,
                    value: proxy.frame(in: .named("files-scroll")).minY)
                }.frame(height: 1)
              }
            }
            .coordinateSpace(name: "files-scroll")
            .accessibilityAction(named: Text("Load more files")) {
              model.allowPaging()
              model.reachedEnd()
            }
            .background(
              FilesPagingGesture {
                model.allowPaging()
                if endPosition > 0 && endPosition <= listHeight + 80 { model.reachedEnd() }
              }
            )
            .background(
              GeometryReader { proxy in
                Color.clear.onAppear { listHeight = proxy.size.height }
                  .onChange(of: proxy.size.height) { _, value in listHeight = value }
              }
            )
            .onPreferenceChange(FilesEndPosition.self) { y in
              endPosition = y
              if y > 0 && y <= listHeight + 80 { model.reachedEnd() }
            }
            .onChange(of: resultIdentity) { _, _ in reader.scrollTo("files-top", anchor: .top) }
            .onChange(of: model.listReset) { _, _ in reader.scrollTo("files-top", anchor: .top) }
          }
        }
        if model.blockingSearch {
          VStack(spacing: CompanionStyle.compact) {
            ProgressView().controlSize(.regular)
            Text("Searching…").font(CompanionStyle.detail)
          }
          .padding(CompanionStyle.inset)
          .background(.regularMaterial, in: RoundedRectangle(cornerRadius: CompanionStyle.radius))
          .accessibilityElement(children: .combine)
        }
      }.frame(maxWidth: .infinity, maxHeight: .infinity)
      HStack {
        if model.updatingCachedResults {
          ProgressView().controlSize(.mini).accessibilityLabel("Updating cached files")
        }
        if !model.isSearching { Text("\(model.visible.count) files") }
        if model.paginationFailed {
          Button("Retry loading") { model.retryMore() }.disabled(model.busy)
        } else if model.snapshot?.limited == true {
          Text("Refine search for more")
        } else if model.snapshot?.more == true && !model.showingCachedMatches {
          Text("Scroll for more")
        }
        Spacer()
        if let snapshot = model.snapshot {
          Text("Updated \(snapshot.refreshedDate, style: .relative) ago")
            .accessibilityLabel("Time since last update")
        }
      }
      .font(CompanionStyle.caption).foregroundStyle(CompanionStyle.secondaryInk)
      .environment(\.locale, Locale(identifier: "en_US"))
    }
    .padding(CompanionStyle.panelInset)
    .frame(minWidth: 440, idealWidth: 480, minHeight: 470, idealHeight: 580)
    .background(CompanionStyle.canvas)
    .onChange(of: model.focusRequest) { _, _ in searchFocused = true }
    .onAppear { searchFocused = true }
    .onExitCommand { dismiss() }
  }

  private var listTitle: String {
    if model.isSearching { return model.query.isEmpty ? "Files" : "Search results" }
    if awaitingQuestion { return "Ask about your files" }
    if model.showingCachedMatches { return "Cached matches" }
    if model.snapshot?.isSmart == true { return "Work IQ results — check the match" }
    if model.snapshot?.isStale == true { return "Cached files" }
    if !model.query.isEmpty { return "Search results" }
    if !model.people.isEmpty { return "Files related to selected people" }
    switch model.activity {
    case .related: return "Files related to you"
    case .created: return "Files you created"
    case .edited: return "Files you modified"
    case .shared: return "Files shared with you"
    case .all: return "Accessible files"
    }
  }

  private var awaitingQuestion: Bool {
    model.usesWorkIQ && (model.snapshot?.query != model.query || model.snapshot?.isSmart != true)
  }

  private var resultIdentity: String {
    "\(model.query)\0\(model.types.map(\.rawValue).joined(separator: ","))\0\(model.showAll)\0\(model.activity.rawValue)\0\(model.people.joined(separator: ","))"
  }

  private struct FilesEndPosition: PreferenceKey {
    static let defaultValue = CGFloat.infinity
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = nextValue() }
  }

  var settingsView: some View {
    VStack(alignment: .leading, spacing: CompanionStyle.inset) {
      Text("Files settings").font(CompanionStyle.name)
      Toggle("Enable Work IQ Ask", isOn: $model.smartSearch)
        .onChange(of: model.smartSearch) { _, _ in model.changedMode() }
      Text(
        "Work IQ Ask may not be available in your tenant. Submitted questions may incur charges using Copilot Credits. Enabling this setting does not verify access."
      )
      .font(CompanionStyle.caption).foregroundStyle(CompanionStyle.secondaryInk)
      Text(
        "Question words offer Work IQ Ask. Return or the submit icon sends the question. Keywords still use file search."
      )
      .font(CompanionStyle.caption).foregroundStyle(CompanionStyle.secondaryInk)
      Picker("Open documents in", selection: $model.opening) {
        ForEach(FileOpenPreference.allCases, id: \.self) { Text($0.title).tag($0) }
      }
      Text("Automatically uses Office when available. Otherwise it uses your default browser.")
        .font(CompanionStyle.caption).foregroundStyle(CompanionStyle.secondaryInk)
      Divider()
      Button("Clear cached files") { confirmClear = true }
        .confirmationDialog("Clear cached files?", isPresented: $confirmClear) {
          Button("Clear cached files", role: .destructive) { model.clear() }
        } message: {
          Text("This clears the widget snapshot. It does not sign out Company Portal.")
        }
      Button("Quit Files", action: quit)
    }
    .padding(CompanionStyle.panelInset).frame(width: 300)
  }
}
