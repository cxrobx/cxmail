import SwiftUI

extension View {
    func mailGlass(capsule: Bool = false) -> some View { modifier(MailGlass(capsule: capsule)) }
}

private struct MailGlass: ViewModifier {
    var capsule: Bool
    func body(content: Content) -> some View {
        if #available(iOS 26, *) {
            if capsule { content.glassEffect(.regular, in: Capsule()) }
            else { content.glassEffect(.regular, in: RoundedRectangle(cornerRadius: 16, style: .continuous)) }
        } else {
            if capsule { content.background(.regularMaterial, in: Capsule()) }
            else { content.background(.regularMaterial, in: RoundedRectangle(cornerRadius: 16, style: .continuous)) }
        }
    }
}

/// A Form on the MailCanvas with off-white rows, so light-mode settings sheets
/// don't fall back to iOS's grey canvas and pure-white rows.
struct MailForm<Content: View>: View {
    @ViewBuilder var content: Content
    var body: some View {
        Form { Group { content }.listRowBackground(Color.mailSurface) }
            .scrollContentBackground(.hidden)
            .background(Color.mailCanvas)
    }
}
