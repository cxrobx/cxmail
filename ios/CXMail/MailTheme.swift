import SwiftUI
import UIKit

// Themes: Appearance (System / Light / Dark) picks the mode; a light theme and a
// dark theme pick the palette each mode wears. So System follows the phone with
// your chosen palette on both sides, instead of one theme pinning a mode.
//
// Colours reach views through a custom UIKit trait bridged into the SwiftUI
// environment. The tokens below are dynamic UIColors, so they resolve against
// the trait like they already do against light/dark, and every existing
// `Color.mailCanvas` use repaints when the theme changes with no view edits.
// The accent stays CXMail blue in every theme (design-system: one accent).

enum LightTheme: String, CaseIterable, Identifiable, Sendable {
    case paper, cream, white, mist
    var id: String { rawValue }
    var title: String { rawValue.capitalized }
    var subtitle: String {
        switch self {
        case .paper: "Warm off-white. The default."
        case .cream: "Warmer, like old paper."
        case .white: "Crisp and neutral."
        case .mist: "Cool grey-green."
        }
    }
    static var storageKey: String { MailThemeStorage.key("appLightTheme") }
}

enum DarkTheme: String, CaseIterable, Identifiable, Sendable {
    case dark, graphite, midnight
    var id: String { rawValue }
    var title: String { self == .dark ? "Black" : rawValue.capitalized }
    var subtitle: String {
        switch self {
        case .dark: "Near-black. The default."
        case .graphite: "Soft neutral grey."
        case .midnight: "Deep navy."
        }
    }
    static var storageKey: String { MailThemeStorage.key("appDarkTheme") }
}

private enum MailThemeStorage {
    static func key(_ base: String) -> String {
        #if DEBUG
        if ProcessInfo.processInfo.arguments.contains("--uitesting") { return "fixture-" + base }
        #endif
        return base
    }
}

/// The four colours a theme sets. `canvas` is behind lists and the reader,
/// `surface` is cards and grouped rows one step up, `paper` is the composer's
/// writing surface, `bubble` is your own chat messages.
struct MailPalette: Equatable {
    var canvas: UIColor
    var surface: UIColor
    var paper: UIColor
    var bubble: UIColor

    private static func rgb(_ r: Int, _ g: Int, _ b: Int) -> UIColor {
        UIColor(red: CGFloat(r) / 255, green: CGFloat(g) / 255, blue: CGFloat(b) / 255, alpha: 1)
    }

    static func light(_ theme: LightTheme) -> MailPalette {
        switch theme {
        case .paper: // The light look CXMail shipped with (#F4F1EC / #FAF8F4).
            MailPalette(canvas: rgb(244, 241, 236), surface: rgb(250, 248, 244),
                        paper: rgb(244, 241, 236), bubble: rgb(234, 230, 222))
        case .cream:
            MailPalette(canvas: rgb(246, 239, 225), surface: rgb(251, 247, 238),
                        paper: rgb(246, 239, 225), bubble: rgb(236, 227, 209))
        case .white:
            MailPalette(canvas: rgb(255, 255, 255), surface: rgb(244, 244, 246),
                        paper: rgb(255, 255, 255), bubble: rgb(236, 236, 239))
        case .mist:
            MailPalette(canvas: rgb(240, 244, 242), surface: rgb(248, 250, 249),
                        paper: rgb(240, 244, 242), bubble: rgb(225, 233, 229))
        }
    }

    static func dark(_ theme: DarkTheme, traits: UITraitCollection) -> MailPalette {
        switch theme {
        case .dark: // The dark look CXMail shipped with: system colours on near-black.
            MailPalette(canvas: rgb(14, 16, 20),
                        surface: .secondarySystemGroupedBackground.resolvedColor(with: traits),
                        paper: .systemBackground.resolvedColor(with: traits),
                        bubble: UIColor(white: 0.13, alpha: 1))
        case .graphite:
            MailPalette(canvas: rgb(28, 28, 30), surface: rgb(44, 44, 46),
                        paper: rgb(28, 28, 30), bubble: rgb(58, 58, 60))
        case .midnight:
            MailPalette(canvas: rgb(14, 20, 34), surface: rgb(24, 33, 54),
                        paper: rgb(14, 20, 34), bubble: rgb(33, 44, 70))
        }
    }

    static func resolve(_ traits: UITraitCollection) -> MailPalette {
        traits.userInterfaceStyle == .dark
            ? dark(traits.mailDarkTheme, traits: traits)
            : light(traits.mailLightTheme)
    }
}

// MARK: - Trait plumbing

struct MailLightThemeTrait: UITraitDefinition {
    static let defaultValue = LightTheme.paper
    static let affectsColorAppearance = true
}

struct MailDarkThemeTrait: UITraitDefinition {
    static let defaultValue = DarkTheme.dark
    static let affectsColorAppearance = true
}

extension UITraitCollection {
    var mailLightTheme: LightTheme { self[MailLightThemeTrait.self] }
    var mailDarkTheme: DarkTheme { self[MailDarkThemeTrait.self] }
}

extension UIMutableTraits {
    var mailLightTheme: LightTheme {
        get { self[MailLightThemeTrait.self] }
        set { self[MailLightThemeTrait.self] = newValue }
    }
    var mailDarkTheme: DarkTheme {
        get { self[MailDarkThemeTrait.self] }
        set { self[MailDarkThemeTrait.self] = newValue }
    }
}

private struct MailLightThemeKey: EnvironmentKey, UITraitBridgedEnvironmentKey {
    static let defaultValue = LightTheme.paper
    static func read(from traitCollection: UITraitCollection) -> LightTheme { traitCollection.mailLightTheme }
    static func write(to mutableTraits: inout UIMutableTraits, value: LightTheme) { mutableTraits.mailLightTheme = value }
}

private struct MailDarkThemeKey: EnvironmentKey, UITraitBridgedEnvironmentKey {
    static let defaultValue = DarkTheme.dark
    static func read(from traitCollection: UITraitCollection) -> DarkTheme { traitCollection.mailDarkTheme }
    static func write(to mutableTraits: inout UIMutableTraits, value: DarkTheme) { mutableTraits.mailDarkTheme = value }
}

extension EnvironmentValues {
    var mailLightTheme: LightTheme {
        get { self[MailLightThemeKey.self] }
        set { self[MailLightThemeKey.self] = newValue }
    }
    var mailDarkTheme: DarkTheme {
        get { self[MailDarkThemeKey.self] }
        set { self[MailDarkThemeKey.self] = newValue }
    }
}

// MARK: - Tokens

extension Color {
    private static func token(_ pick: @escaping @Sendable (MailPalette) -> UIColor) -> Color {
        Color(uiColor: UIColor { pick(MailPalette.resolve($0)) })
    }
    /// Behind lists, the reader, chat and settings.
    static let mailCanvas = token(\.canvas)
    /// Full-screen paper behind writing surfaces (composer).
    static let mailPaper = token(\.paper)
    /// Your chat messages: one step off the canvas.
    static let chatBubble = token(\.bubble)
    /// Cards and grouped rows, one step above the canvas.
    static let mailSurface = token(\.surface)
    /// "Done" and "needs you" in words. The system's green and orange are too pale to
    /// read on the light themes, so those go darker there.
    static let mailGood = Color(uiColor: UIColor { $0.userInterfaceStyle == .dark ? .systemGreen : UIColor(red: 0.13, green: 0.45, blue: 0.22, alpha: 1) })
    static let mailCaution = Color(uiColor: UIColor { $0.userInterfaceStyle == .dark ? .systemOrange : UIColor(red: 0.54, green: 0.32, blue: 0, alpha: 1) })
}

// MARK: - Applying it

extension View {
    /// The user's appearance and themes. Apply at every presentation root
    /// (the app, each sheet that sets its own colour scheme).
    func mailAppearance() -> some View { modifier(MailAppearanceModifier()) }
}

private struct MailAppearanceModifier: ViewModifier {
    @AppStorage(AppAppearance.storageKey) private var appearance: AppAppearance = .system
    @AppStorage(LightTheme.storageKey) private var light: LightTheme = .paper
    @AppStorage(DarkTheme.storageKey) private var dark: DarkTheme = .dark
    func body(content: Content) -> some View {
        content
            .environment(\.mailLightTheme, light)
            .environment(\.mailDarkTheme, dark)
            .preferredColorScheme(appearance.colorScheme)
    }
}
