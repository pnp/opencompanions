import SwiftUI

typealias PeopleStyle = CompanionStyle

struct PeopleFreshness: View {
  let date: Date
  let stale: Bool

  var body: some View {
    HStack(spacing: PeopleStyle.tight) {
      if stale {
        Image(systemName: "clock.badge.exclamationmark")
          .accessibilityHidden(true)
      }
      if stale {
        Text("Cached \(date, style: .relative) ago")
      } else {
        Text("Updated \(date, style: .relative) ago")
      }
    }
    .font(PeopleStyle.caption)
    .foregroundStyle(PeopleStyle.secondaryInk)
    .lineLimit(1)
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(stale ? "Cached people. Last updated" : "People last updated")
    .accessibilityValue(Text(date, style: .relative))
    // The preview's UI is English; regional date settings must not mix languages in this phrase.
    .environment(\.locale, Locale(identifier: "en_US"))
  }
}

struct PeopleEmptyState: View {
  let symbol: String
  let title: String
  let detail: String

  var body: some View {
    VStack(alignment: .leading, spacing: PeopleStyle.compact) {
      Image(systemName: symbol)
        .font(PeopleStyle.symbol)
        .foregroundStyle(PeopleStyle.secondaryInk)
        .accessibilityHidden(true)
      Text(title).font(PeopleStyle.smallName).foregroundStyle(PeopleStyle.ink)
      Text(detail).font(PeopleStyle.caption).foregroundStyle(PeopleStyle.secondaryInk)
        .fixedSize(horizontal: false, vertical: true)
    }
    .frame(maxWidth: .infinity, alignment: .leading)
  }
}
