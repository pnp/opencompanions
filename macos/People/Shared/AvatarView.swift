import SwiftUI

struct AvatarView: View {
  let person: PersonRecord
  var size: CGFloat = PeopleStyle.avatar
  var photo: Data? = nil
  @Environment(\.redactionReasons) private var redaction

  var body: some View {
    Group {
      if !redaction.isEmpty {
        Circle().fill(PeopleStyle.divider)
      } else if let photo, let image = PhotoImage.image(photo) {
        Image(nsImage: image).resizable().interpolation(.high).scaledToFill()
      } else {
        Text(person.initials)
          .font(PeopleStyle.initials(size: size))
          .foregroundStyle(PeopleStyle.ink)
      }
    }
    .frame(width: size, height: size)
    .background(PeopleStyle.avatarSurface, in: Circle())
    .clipShape(Circle())
    .privacySensitive()
    .accessibilityHidden(true)
  }
}
