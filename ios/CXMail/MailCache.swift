import Foundation

struct MailSnapshot: Codable {
    var accounts: [MailAccount] = []
    var addressGroups: [AddressGroup]?
    var lists: [String: [MailMessage]] = [:]
    var messages: [String: MailMessage] = [:]
    var html: [String: String] = [:]
    var listDates: [String: Date]?

    /// Older clients included the inbox category and search text in every key.
    /// Normalize that cache once on load so saved mail remains available after upgrade.
    mutating func migrateListKeys() {
        for key in Array(lists.keys).sorted() {
            let parts = key.split(separator: "|", maxSplits: 3, omittingEmptySubsequences: false)
            guard parts.count == 4 else { continue }
            let (tab, category, account, query) = (String(parts[0]), String(parts[1]), String(parts[2]), String(parts[3]))
            let view = tab == "unread" ? "inbox|unread" : tab == "inbox" ? "inbox|\(category)" : "\(tab)|"
            let normalized = "\(view)|\(account)|\(tab == "search" ? query : "")"
            guard key != normalized, let rows = lists.removeValue(forKey: key) else { continue }
            let date = listDates?.removeValue(forKey: key)
            if lists[normalized] == nil {
                lists[normalized] = rows
                if let date { listDates?[normalized] = date }
            }
        }
    }

    mutating func saveList(_ rows: [MailMessage], key: String) {
        lists[key] = rows
        var dates = listDates ?? [:]
        dates[key] = Date()
        // Keep several searches without letting them evict recent mailboxes.
        let searches = lists.keys.filter { $0.hasPrefix("search|") }
        let mailboxes = lists.keys.filter { !$0.hasPrefix("search|") }
        func oldest(_ keys: [String], limit: Int) -> [String] {
            Array(keys.sorted { (dates[$0] ?? .distantPast, $0) > (dates[$1] ?? .distantPast, $1) }.dropFirst(limit))
        }
        for stale in oldest(searches, limit: 8) + oldest(mailboxes, limit: 64) {
            lists.removeValue(forKey: stale)
            dates.removeValue(forKey: stale)
        }
        listDates = dates
    }
}

/// Local mail and draft recovery use data protection, no cloud backup, no credentials.
final class MailCache {
    let directory: URL
    init(directory: URL? = nil) {
        self.directory = directory ?? FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0].appendingPathComponent("CXMail", isDirectory: true)
        try? FileManager.default.createDirectory(at: self.directory, withIntermediateDirectories: true)
        var url = self.directory
        var values = URLResourceValues(); values.isExcludedFromBackup = true
        try? url.setResourceValues(values)
    }
    func load<T: Decodable>(_ name: String, as type: T.Type = T.self) -> T? {
        guard let data = try? Data(contentsOf: directory.appendingPathComponent(name)) else { return nil }
        return try? JSONDecoder().decode(type, from: data)
    }
    /// Recovery cannot treat an unreadable file as an empty collection. Doing
    /// that would overwrite the only copy the next time the composer autosaves.
    private func existing<T: Decodable>(_ name: String, as type: T.Type) throws -> T? {
        let file = directory.appendingPathComponent(name)
        do { return try JSONDecoder().decode(type, from: Data(contentsOf: file)) }
        catch CocoaError.fileReadNoSuchFile { return nil }
    }

    static let shelf = "local-drafts.json"
    func loadShelf() throws -> [LocalDraft] {
        if let shelf = try existing(Self.shelf, as: [LocalDraft].self) { return shelf }
        var entries: [LocalDraft] = []
        if let reply = try existing("draft.json", as: LocalDraft.self) { entries.append(reply) }
        if let edits = try existing("draft-edits.json", as: [String: LocalDraft].self) {
            entries += edits.values.sorted { $0.subject < $1.subject }
        }
        if !entries.isEmpty {
            try save(entries, name: Self.shelf)
            remove("draft.json")
            remove("draft-edits.json")
        }
        return entries
    }

    func save<T: Encodable>(_ value: T, name: String) throws {
        let data = try JSONEncoder().encode(value)
        try data.write(to: directory.appendingPathComponent(name), options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
    }
    func remove(_ name: String) { try? FileManager.default.removeItem(at: directory.appendingPathComponent(name)) }
}
