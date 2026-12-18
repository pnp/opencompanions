import AppKit
import SwiftUI

struct FilesRow: View {
  let file: FileRecord
  let smart: Bool
  let opening: Bool
  let activate: () -> Void
  let copyLink: () -> Void
  @State private var hover = false

  var body: some View {
    HStack(spacing: CompanionStyle.compact) {
      Button(action: activate) {
        HStack(spacing: CompanionStyle.gap) {
          FileArtwork(asset: file.artworkAsset, size: 36)
            .frame(width: 48, height: 48)
            .background(CompanionStyle.fileIconSurface, in: RoundedRectangle(cornerRadius: 10))
            .accessibilityHidden(true)
          VStack(alignment: .leading, spacing: CompanionStyle.tight) {
            Text(file.name).font(CompanionStyle.name).lineLimit(2)
              .foregroundStyle(CompanionStyle.ink)
              .multilineTextAlignment(.leading)
            metadata
            if smart && !file.reason.isEmpty {
              Text(file.reason).font(CompanionStyle.caption).lineLimit(2)
                .foregroundStyle(CompanionStyle.secondaryInk)
            }
          }.frame(maxWidth: .infinity, alignment: .leading)
          if opening { ProgressView().controlSize(.small) }
        }
        .padding(.vertical, CompanionStyle.compact)
        .contentShape(Rectangle())
      }
      .buttonStyle(.plain)
      .disabled(opening)
      .help(file.name)
      .accessibilityLabel("Open \(file.name)")
      Button(action: copyLink) { Image(systemName: "link") }
        .buttonStyle(.borderless).help("Copy link").accessibilityLabel("Copy link to \(file.name)")
    }
    .padding(.horizontal, CompanionStyle.compact)
    .background(
      hover ? CompanionStyle.hoverSurface : .clear,
      in: RoundedRectangle(cornerRadius: CompanionStyle.radius)
    )
    .onHover { hover = $0 }
  }

  private var metadata: some View {
    HStack(spacing: CompanionStyle.compact) {
      if !file.location.isEmpty { Text(file.location).lineLimit(1) }
      if let name = file.modifiedBy, !name.isEmpty {
        Text("\(name) modified").lineLimit(1)
      }
      if let raw = file.modified, let date = ISO8601DateFormatter().date(from: raw) {
        Text(date, style: .relative).lineLimit(1)
      }
    }
    .font(CompanionStyle.caption)
    .foregroundStyle(CompanionStyle.secondaryInk)
    .environment(\.locale, Locale(identifier: "en_US"))
  }
}
