import SwiftUI
import UIKit

/// Settings → Appearance: the mode, then which palette each mode wears.
struct AppearanceSection: View {
    @AppStorage(AppAppearance.storageKey) private var appearance: AppAppearance = .system
    @AppStorage(LightTheme.storageKey) private var light: LightTheme = .paper
    @AppStorage(DarkTheme.storageKey) private var dark: DarkTheme = .dark

    var body: some View {
        Section {
            Picker("Appearance", selection: $appearance) {
                ForEach(AppAppearance.allCases) { mode in Text(mode.title).tag(mode) }
            }
            .pickerStyle(.segmented)
            .accessibilityIdentifier("appearancePicker")
            NavigationLink {
                ThemeChoiceList(title: "Light Theme", themes: LightTheme.allCases, selection: $light,
                                footer: "Used when Appearance is Light, or System during the day.") {
                    ($0.title, $0.subtitle, MailPalette.light($0), false)
                }
            } label: {
                LabeledContent("Light theme") { ThemeValue(title: light.title, palette: .light(light), dark: false) }
            }
            .accessibilityIdentifier("lightThemePicker")
            NavigationLink {
                ThemeChoiceList(title: "Dark Theme", themes: DarkTheme.allCases, selection: $dark,
                                footer: "Used when Appearance is Dark, or System at night.") {
                    ($0.title, $0.subtitle, MailPalette.dark($0, traits: ThemeSwatch.darkTraits), true)
                }
            } label: {
                LabeledContent("Dark theme") {
                    ThemeValue(title: dark.title, palette: .dark(dark, traits: ThemeSwatch.darkTraits), dark: true)
                }
            }
            .accessibilityIdentifier("darkThemePicker")
        } header: {
            Text("Appearance")
        } footer: {
            Text("System follows the iPhone and switches between your two themes.")
        }
    }
}

private struct ThemeValue: View {
    let title: String
    let palette: MailPalette
    let dark: Bool
    var body: some View {
        HStack(spacing: 8) {
            Text(title)
            ThemeSwatch(palette: palette, dark: dark, size: 22)
        }
    }
}

private struct ThemeChoiceList<Theme: Hashable & Identifiable & RawRepresentable>: View where Theme.RawValue == String {
    let title: String
    let themes: [Theme]
    @Binding var selection: Theme
    let footer: String
    let describe: (Theme) -> (String, String, MailPalette, Bool)

    init(title: String, themes: [Theme], selection: Binding<Theme>, footer: String,
         describe: @escaping (Theme) -> (String, String, MailPalette, Bool)) {
        self.title = title
        self.themes = themes
        self._selection = selection
        self.footer = footer
        self.describe = describe
    }

    var body: some View {
        MailForm {
            Section {
                ForEach(themes) { theme in
                    let (name, subtitle, palette, dark) = describe(theme)
                    Button {
                        selection = theme
                    } label: {
                        HStack(spacing: 12) {
                            ThemeSwatch(palette: palette, dark: dark, size: 36)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(name).foregroundStyle(.primary)
                                Text(subtitle).font(.footnote).foregroundStyle(.secondary)
                            }
                            Spacer(minLength: 8)
                            if selection == theme {
                                Image(systemName: "checkmark").font(.body.weight(.semibold)).foregroundStyle(Color.accentColor)
                            }
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityElement(children: .combine)
                    .accessibilityAddTraits(selection == theme ? .isSelected : [])
                    .accessibilityIdentifier("theme-\(theme.rawValue)")
                    .sensoryFeedback(.selection, trigger: selection == theme)
                }
            } footer: {
                Text(footer)
            }
        }
        .navigationTitle(title)
        .navigationBarTitleDisplayMode(.inline)
    }
}

/// A miniature of the theme: canvas, a surface card, your bubble, a text line.
struct ThemeSwatch: View {
    static let darkTraits = UITraitCollection(userInterfaceStyle: .dark)
    let palette: MailPalette
    let dark: Bool
    var size: CGFloat

    var body: some View {
        let ink = dark ? Color.white : Color.black
        RoundedRectangle(cornerRadius: 8, style: .continuous)
            .fill(Color(uiColor: palette.canvas))
            .frame(width: size, height: size)
            .overlay(alignment: .topLeading) {
                VStack(alignment: .leading, spacing: size * 0.08) {
                    Capsule().fill(ink.opacity(0.55)).frame(width: size * 0.5, height: max(2, size * 0.08))
                    RoundedRectangle(cornerRadius: size * 0.1, style: .continuous)
                        .fill(Color(uiColor: palette.surface))
                        .frame(width: size * 0.62, height: size * 0.22)
                    RoundedRectangle(cornerRadius: size * 0.1, style: .continuous)
                        .fill(Color(uiColor: palette.bubble))
                        .frame(width: size * 0.44, height: size * 0.18)
                        .frame(maxWidth: .infinity, alignment: .trailing)
                }
                .padding(size * 0.14)
            }
            .overlay {
                RoundedRectangle(cornerRadius: 8, style: .continuous)
                    .strokeBorder(Color.primary.opacity(0.15), lineWidth: 0.5)
            }
            .accessibilityHidden(true)
    }
}
