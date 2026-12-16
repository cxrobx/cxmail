import SwiftUI

enum AppAppearance: String, CaseIterable, Identifiable {
    case system, light, dark
    var id: String { rawValue }
    var title: String { rawValue.capitalized }
    var colorScheme: ColorScheme? {
        switch self {
        case .system: nil
        case .light: .light
        case .dark: .dark
        }
    }
    static var storageKey: String {
        #if DEBUG
        if ProcessInfo.processInfo.arguments.contains("--uitesting") { return "fixtureAppearance" }
        #endif
        return "appAppearance"
    }
}

struct SettingsView: View {
    @AppStorage(AppAppearance.storageKey) private var appearance: AppAppearance = .system
    @Bindable var store: MailStore
    @Environment(\.dismiss) private var dismiss
    @State private var clear = false
    var body: some View {
        NavigationStack {
            MailForm {
                if !store.snapshot.accounts.isEmpty {
                    Section {
                        ForEach(store.snapshot.accounts) { account in
                            NavigationLink {
                                AccountTabNameView(store: store, account: account,
                                                   name: store.accountTabNames[account.id] ?? account.shortLabel)
                            } label: {
                                VStack(alignment: .leading) {
                                    Text(store.accountTabNames[account.id] ?? account.shortLabel)
                                    Text(account.email).font(.footnote).foregroundStyle(.secondary)
                                }
                            }
                            .accessibilityIdentifier("accountTabSettings-\(account.id)")
                        }
                    } header: {
                        Text("Account tabs")
                    } footer: {
                        Text("Tab names are saved on this device.")
                    }
                }
                Section {
                    NavigationLink {
                        NeedsSettings(store: store)
                    } label: { Label("Needs You", systemImage: "checklist") }
                    .accessibilityIdentifier("needsSettings")
                }
                Section("Appearance") {
                    Picker("Appearance", selection: $appearance) {
                        ForEach(AppAppearance.allCases) { mode in Text(mode.title).tag(mode) }
                    }
                    .pickerStyle(.segmented)
                    .accessibilityIdentifier("appearancePicker")
                }
                Section {
                    Label(store.online ? "Connected" : "Not connected", systemImage: store.online ? "checkmark.icloud" : "icloud.slash")
                    if let url = store.api.baseURL { Text(url.absoluteString).font(.footnote).textSelection(.enabled) }
                    Button("Check connection") { Task { await store.load() } }
                } header: { Text("Mac mini") } footer: { Text("Keep Tailscale connected on the phone. CXMail must be running on the mini to sync new mail. Sending and Chat also run there.") }
                Section {
                    Text("Recent mail and opened messages are cached for reading offline. Replies are saved locally as you write.")
                    Button("Clear saved mail", role: .destructive) { clear = true }
                } header: { Text("On this iPhone") } footer: { Text("Clearing mail leaves your unfinished reply intact. Cached mail and replies are excluded from device backups.") }
                NotificationSettingsSection(fixture: store.api.fixture)
                Section("About") {
                    LabeledContent("App", value: "CXMail Remote 1.0")
                    Text("Native navigation, fold-aware reading, and the same mail engine as the Mac.")
                    Text("Attachments open on the Mac.").font(.footnote).foregroundStyle(.secondary)
                }
            }
            .navigationTitle("Settings").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
            .confirmationDialog("Clear saved mail from this iPhone?", isPresented: $clear, titleVisibility: .visible) {
                Button("Clear saved mail", role: .destructive) { store.clearCache() }
            }
        }
        .preferredColorScheme(appearance.colorScheme)
    }
}

private struct AccountTabNameView: View {
    let store: MailStore
    let account: MailAccount
    @State var name: String
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        MailForm {
            Section {
                TextField("Tab name", text: $name)
                    .accessibilityIdentifier("accountTabName")
            } header: {
                Text(account.email)
            }
            if store.accountTabNames[account.id] != nil {
                Button("Use Default Name") { save("") }
            }
        }
        .navigationTitle("Tab Name")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .confirmationAction) {
                Button("Save") { save(name) }
                    .disabled(name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
        }
    }

    private func save(_ name: String) {
        store.setAccountTabName(name, for: account)
        dismiss()
    }
}
