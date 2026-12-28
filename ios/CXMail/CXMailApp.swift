import SwiftUI

@main
struct CXMailApp: App {
    @UIApplicationDelegateAdaptor(PushAppDelegate.self) private var pushDelegate
    @State private var store: MailStore
    init() {
        var fixture = false
        #if DEBUG
        fixture = ProcessInfo.processInfo.arguments.contains("--uitesting")
        #endif
        let url = URL(string: Bundle.main.object(forInfoDictionaryKey: "CXMailServerURL") as? String ?? "")
        let cache = fixture ? MailCache(directory: FileManager.default.temporaryDirectory.appendingPathComponent("cxmail-ui-fixture")) : MailCache()
        #if DEBUG
        if fixture && ProcessInfo.processInfo.arguments.contains("--reset") {
            cache.remove("mail.json"); cache.remove("mail-v2.json"); cache.remove("draft.json"); cache.remove("draft-edits.json"); cache.remove(MailCache.shelf)
            UserDefaults.standard.removeObject(forKey: DuoLayout.inboxFractionStorageKey)
            UserDefaults.standard.removeObject(forKey: MailStore.accountTabStorageKey(fixture: true))
            UserDefaults.standard.removeObject(forKey: MailStore.accountFolderStorageKey(fixture: true))
            UserDefaults.standard.removeObject(forKey: LightTheme.storageKey)
            UserDefaults.standard.removeObject(forKey: DarkTheme.storageKey)
            UserDefaults.standard.removeObject(forKey: FoldedCampaignSections.storageKey)
            CampaignMemory.forget()
        }
        #endif
        let model = MailStore(api: APIClient(baseURL: url, fixture: fixture), cache: cache)
        #if DEBUG
        if fixture && ProcessInfo.processInfo.arguments.contains("--paste-photo") { Fixtures.seedPasteboardPhoto() }
        if fixture && ProcessInfo.processInfo.arguments.contains("--show-reader") { model.selected = .init(account: "work", folder: "INBOX", uid: 10) }
        #endif
        _store = State(initialValue: model)
    }
    var body: some Scene {
        WindowGroup {
            RootView(store: store)
        }
    }
}
