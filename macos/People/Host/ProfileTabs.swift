import SwiftUI

struct ProfileTabs: View {
  let selection: PersonaSection
  let select: (PersonaSection) -> Void
  @FocusState private var focused: PersonaSection?

  var body: some View {
    HStack(spacing: 0) {
      ForEach(PersonaSection.tabs, id: \.self) { section in
        Button {
          select(section)
        } label: {
          Text(section.title)
            .font(selection == section ? PeopleStyle.name : PeopleStyle.body)
            .foregroundStyle(selection == section ? PeopleStyle.ink : PeopleStyle.secondaryInk)
            .frame(maxWidth: .infinity, minHeight: PeopleStyle.rowHeight)
            .contentShape(Rectangle())
            .overlay(alignment: .bottom) {
              if selection == section {
                Rectangle().fill(PeopleStyle.accent).frame(height: 2)
              }
            }
        }
        .buttonStyle(.plain)
        .focused($focused, equals: section)
        .accessibilityAddTraits(selection == section ? .isSelected : [])
        .onKeyPress(.leftArrow) {
          move(from: section, step: -1)
          return .handled
        }
        .onKeyPress(.rightArrow) {
          move(from: section, step: 1)
          return .handled
        }
      }
    }
    .background(alignment: .bottom) {
      Rectangle().fill(PeopleStyle.divider).frame(height: 1)
    }
    .accessibilityElement(children: .contain)
    .accessibilityLabel("Profile sections")
  }

  private func move(from section: PersonaSection, step: Int) {
    guard let index = PersonaSection.tabs.firstIndex(of: section) else { return }
    let next = PersonaSection.tabs[
      (index + step + PersonaSection.tabs.count) % PersonaSection.tabs.count]
    focused = next
    select(next)
  }
}
