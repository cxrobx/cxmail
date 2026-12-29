import SwiftUI

enum ChatContextScope: String { case mail, currentEmail }

struct DeferredMailAction {
    let name: String
    let message: MailMessage
    let folder: String?

    var feedback: String {
        switch name {
        case "archive": "Marked for archive"
        case "trash": "Marked for Trash"
        default: "Marked to move"
        }
    }
}

@MainActor @Observable
final class MailStore {
    let api: APIClient
    let cache: MailCache
    var snapshot: MailSnapshot
    private(set) var accountTabNames: [String: String]
    private let accountTabNamesKey: String

    static func accountTabStorageKey(fixture: Bool) -> String {
        fixture ? "fixtureAccountTabNames" : "accountTabNames"
    }

    func setAccountTabName(_ name: String, for account: MailAccount) {
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        accountTabNames[account.id] = trimmed.isEmpty || trimmed == account.shortLabel ? nil : trimmed
        UserDefaults.standard.set(accountTabNames, forKey: accountTabNamesKey)
    }
    var tab: MailTab = .inbox
    var category = "primary"
    var needsLane: NeedsYouLane = .needsResponse
    var needsBusy = false
    var needsUndo: NeedsUndo?
    var showNeedsSettings = false
    /// The selected tab: "" for all mail, an account id, or an `AddressGroup.scope`.
    var scope = ""
    /// The selected account, or "" when the tab covers more than one.
    var account: String {
        get { addressGroup == nil ? scope : "" }
        set { scope = newValue }
    }
    var addressGroup: Int? { AddressGroup.id(in: scope) }
    var addressGroups: [AddressGroup] { snapshot.addressGroups ?? [] }
    /// The label a row wears, unless its own tab already says so.
    func addressLabel(for message: MailMessage) -> AddressGroup? {
        guard let id = message.addressGroup, id != addressGroup else { return nil }
        return addressGroups.first { $0.id == id }
    }
    var searchText = ""
    var searchSender = ""
    var searchDate: SearchDate = .any
    var searchAttachments = false
    var query: String {
        var terms = [searchText.trimmingCharacters(in: .whitespacesAndNewlines)]
        let sender = searchSender.replacingOccurrences(of: "\"", with: "").trimmingCharacters(in: .whitespacesAndNewlines)
        if !sender.isEmpty { terms.append("from:\"\(sender)\"") }
        if let date = searchDate.operatorText { terms.append(date) }
        if searchAttachments { terms.append("has:attachment") }
        return terms.filter { !$0.isEmpty }.joined(separator: " ")
    }
    var searchStatus: String?
    private var searchCursor: String?
    private var searchScope: String?
    var searchStatusText: String? {
        switch searchStatus {
        case "ready": "Keyword + meaning matches · newest days first"
        case "partial": "Keyword + meaning matches · older mail is still indexing"
        case "indexing": "Keyword results · meaning search is still indexing"
        case "disabled": "Keyword results · enable meaning search in desktop Settings"
        case "exact": "Exact search · phrases and exclusions respected"
        case "keyword": "Keyword matches · checking meaning matches"
        case "busy": "Keyword results · search is busy, try again shortly"
        case "unavailable": "Keyword results · meaning search is temporarily unavailable"
        default: nil
        }
    }
    var selected: MessageRef?
    /// Account folders the user has opened in the tab strip. A folder is closed
    /// unless it is listed here, matching the desktop sidebar.
    private(set) var expandedAccountFolders: Set<String> = []
    private var expandedAccountFoldersKey = ""

    static func accountFolderStorageKey(fixture: Bool) -> String {
        fixture ? "fixtureExpandedAccountFolders" : "expandedAccountFolders"
    }

    func toggleAccountFolder(_ name: String) {
        if expandedAccountFolders.contains(name) { expandedAccountFolders.remove(name) } else { expandedAccountFolders.insert(name) }
        UserDefaults.standard.set(expandedAccountFolders.sorted(), forKey: expandedAccountFoldersKey)
    }
    var rows: [MailMessage] = []
    var loading = false
    var loadingMore = false
    var hasMore = false
    var online = false
    var error: String?
    private(set) var mailboxError: String?
    private(set) var mailboxOffline = false
    var lastMailboxRefresh: Date? { snapshot.listDates?[listKey] }
    var notice: String?
    var mutationFeedback: String?
    /// The code Copy ID just put on the clipboard, while its confirmation shows.
    var copiedID: String?
    private(set) var deferredActions: [DeferredMailAction] = []
    private var committingActions = Set<String>()
    private var undoTask: Task<Void, Never>?
    var visibleRows: [MailMessage] {
        let hidden = Set(deferredActions.map { $0.message.id }).union(committingActions)
        return hidden.isEmpty ? rows : rows.filter { !hidden.contains($0.id) }
    }
    var sessionPromptRef: MessageRef?
    var sessionPrompt = ""
    private var openingSessions = Set<MessageRef>()
    var pending = Set<String>()
    var composer: LocalDraft?
    /// The Proposed Reply being written for the composer with this draft id.
    var proposedReply: ProposedReplyState?
    private(set) var localDrafts: [LocalDraft] = []
    private var shelfUnavailable = false
    var recoveredDraft: LocalDraft? { localDrafts.first { $0.revision == nil } }
    var visibleLocalDrafts: [LocalDraft] {
        if let addressGroup {
            // A draft on the phone knows its account, not its address, so go by the email it answers.
            return localDrafts.filter { $0.reply.flatMap { snapshot.messages[$0.id]?.addressGroup } == addressGroup }
        }
        return account.isEmpty ? localDrafts : localDrafts.filter { $0.account == account }
    }
    func edit(for preview: DraftPreview) -> LocalDraft? {
        localDrafts.first { $0.revision?.ref == preview.ref && $0.revision?.digest == preview.digest }
    }
    var draftLinkRequest = 0
    var pendingDraftLink: String?
    var draftLinkError: String?
    var resolvingDraftLink = false
    private var draftLinkGeneration = 0
    var messageLinkRequest = 0
    var pendingMessageLink: MessageLink?
    var messageLinkError: String?
    var resolvingMessageLink = false
    private var messageLinkGeneration = 0
    /// The email a link resolved to, until RootView shows it.
    var linkedMessage: MessageRef?
    /// The review a draft link opened. If that revision turns out to be gone, the
    /// Drafts-tab banner isn't visible from other tabs, so the link says why it closed.
    private(set) var linkedReview: MessageRef?
    /// Logical draft_id from a handoff link so ReviewView can follow revisions immediately.
    private(set) var linkedDraftId: String?
    var review: MessageRef?
    var unavailableDraft: MessageRef?
    var chatPresented = false
    var chatDocked = false
    var chatCanDock = false
    var chatMailFraction: CGFloat = 0.5
    var chatContextScope: ChatContextScope = .mail
    var chatSeed: MessageRef? {
        get { chatContextScope == .currentEmail ? selected : nil }
        set {
            chatContextScope = newValue == nil ? .mail : .currentEmail
            if let newValue { selected = newValue }
        }
    }
    var chatContextTitle: String? {
        guard let ref = chatSeed else { return nil }
        return snapshot.messages[ref.id]?.subject ?? rows.first(where: { $0.ref == ref })?.subject
    }
    private var generation = 0
    var listKey: String {
        "\(tab.rawValue)|\(tab == .inbox ? category : "")|\(scope)|\(tab == .search ? query : "")"
    }

    init(api: APIClient, cache: MailCache = .init()) {
        self.api = api; self.cache = cache
        let tabNamesKey = Self.accountTabStorageKey(fixture: api.fixture)
        accountTabNamesKey = tabNamesKey
        accountTabNames = UserDefaults.standard.dictionary(forKey: tabNamesKey) as? [String: String] ?? [:]
        snapshot = cache.load("mail-v2.json") ?? .init()
        snapshot.migrateListKeys()
        // The first remote protocol could cache MCP metadata as body text.
        cache.remove("mail.json")
        do { localDrafts = try cache.loadShelf() }
        catch {
            shelfUnavailable = true
            self.error = "Couldn’t open drafts on this iPhone. Your saved copies haven’t been changed."
        }
        rows = snapshot.lists[listKey] ?? []
        expandedAccountFoldersKey = Self.accountFolderStorageKey(fixture: api.fixture)
        expandedAccountFolders = Set(UserDefaults.standard.stringArray(forKey: expandedAccountFoldersKey) ?? [])
    }
    /// Copy ID: `cx-7k3qf2a · Dana: “Subject here”`, for pasting into any agent
    /// session. The mini builds the whole line. The code is derived there and the
    /// sender and subject are cleaned there, so nothing is added on the phone.
    func copyID(of ref: MessageRef) async {
        do {
            let id: EmailID = try await api.get("/api/email-id", query: ref.query)
            UIPasteboard.general.string = id.text
            mutationFeedback = nil; copiedID = id.code
        } catch {
            guard !Self.isCancellation(error) else { return }
            copiedID = nil; mutationFeedback = "Couldn’t copy the ID. \(friendly(error))"
        }
    }
    func requestSession(for ref: MessageRef) {
        sessionPrompt = ""
        sessionPromptRef = ref
    }

    func openSession(for ref: MessageRef, prompt: String = "") async {
        guard openingSessions.insert(ref).inserted else { return }
        defer { openingSessions.remove(ref) }
        do {
            var body = ref.payload
            let message = prompt.trimmingCharacters(in: .whitespacesAndNewlines)
            if !message.isEmpty { body["prompt"] = message }
            let data = try await api.data("/api/claude-thread", body: body)
            // The mini follows CXMail Settings → Open sessions in. T3 returns its
            // universal link for the new thread (the T3 app claims that path);
            // Herdr returns `rex://`, which opens Rex, where the new tab waits.
            // For now T3 threads open in CX Code (the T3 fork); the official app is the fallback.
            if let link = Self.sessionURL(from: data) {
                if await openValidatedSessionURL(link) { return }
            }
            notice = Self.isHerdrSession(data)
                ? "Opened a session in Herdr on the mini."
                : "Opened a thread in T3 on the mini."
        } catch {
            notice = "Couldn’t confirm that the session opened. \(friendly(error))"
        }
    }

    @discardableResult
    func openValidatedSessionURL(_ link: URL) async -> Bool {
        if let cx = Self.cxCodeURL(for: link), await UIApplication.shared.open(cx) { return true }
        return await UIApplication.shared.open(link)
    }

    func runAgentMode(for ref: MessageRef) async {
        guard !api.fixture else { return }
        do {
            _ = try await api.data("/api/agent-mode/run", body: ref.payload)
            notice = "Agent Mode started in the background. You’ll get a notification when ready."
        } catch {
            notice = "Couldn’t start Agent Mode. \(friendly(error))"
        }
    }

    /// Only T3's own thread links and the bare Rex link are opened, never an
    /// arbitrary server-supplied URL.
    nonisolated static func validatedSessionURL(_ text: String?) -> URL? {
        guard let text, !text.isEmpty, let url = URL(string: text) else { return nil }
        if text == "rex://" { return url }
        guard url.scheme == "https", url.host == "app.t3.codes", url.path.hasPrefix("/threads/") else { return nil }
        return url
    }

    /// Agent Mode push and run links come from Remote's own database, which
    /// the phone does not trust either: only an exact T3 thread link,
    /// `https://app.t3.codes/threads/<environment>/<thread>` with safe IDs (the
    /// pattern Remote's `t3_thread_url` builds with), and no `rex://`, query,
    /// fragment, port, user or extra path. The URL is rebuilt from the two IDs.
    nonisolated static func agentSessionURL(_ text: String?) -> URL? {
        let prefix = "https://app.t3.codes/threads/"
        guard let text, text.hasPrefix(prefix) else { return nil }
        let parts = text.dropFirst(prefix.count).split(separator: "/", omittingEmptySubsequences: false)
        guard parts.count == 2, parts.allSatisfy({ isSafeT3ID(String($0)) }) else { return nil }
        return URL(string: prefix + parts[0] + "/" + parts[1])
    }

    nonisolated static func isSafeT3ID(_ id: String) -> Bool {
        // `\z`, not `$`: ICU's `$` also matches before a trailing newline.
        id.range(of: "^[A-Za-z0-9][A-Za-z0-9:._-]{0,199}\\z", options: .regularExpression) != nil
    }

    nonisolated static func sessionURL(from data: Data) -> URL? {
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let text = object["url"] as? String
        else { return nil }
        return validatedSessionURL(text)
    }

    /// The same thread in CX Code. The official T3 app also claims `t3code://` and
    /// `app.t3.codes`, so only CX Code's own `cxcode://` scheme reaches it.
    nonisolated static func cxCodeURL(for link: URL) -> URL? {
        let prefix = "https://app.t3.codes/threads/"
        let text = link.absoluteString
        guard text.hasPrefix(prefix) else { return nil }
        return URL(string: "cxcode://threads/" + text.dropFirst(prefix.count))
    }

    nonisolated static func isHerdrSession(_ data: Data) -> Bool {
        (try? JSONSerialization.jsonObject(with: data) as? [String: Any])?["harness"] as? String == "herdr"
    }

    func receiveDraftLink(_ url: URL) {
        guard let id = DraftLink.parse(url) else { return }
        // A repeated tap, or iOS delivering the link again, while that draft's review
        // is already open: there is nothing new to open.
        if showingLinkedDraft(id) { return }
        dismissMessageLink()
        draftLinkGeneration += 1
        pendingDraftLink = id; draftLinkError = nil; draftLinkRequest += 1
    }
    /// Open a draft by its logical id (an Agent Mode outcome), through the same
    /// resolver as a draft link: the server maps it to the current revision.
    func openDraft(id: String) {
        guard let id = DraftLink.validID(id), !showingLinkedDraft(id) else { return }
        dismissMessageLink()
        draftLinkGeneration += 1
        pendingDraftLink = id; draftLinkError = nil; draftLinkRequest += 1
    }
    private func showingLinkedDraft(_ id: String) -> Bool { review != nil && linkedDraftId == id }
    /// A new draft link replaces whatever window is open. A composer is kept in
    /// Drafts on this iPhone first, exactly as its "Keep on this iPhone" does, so no
    /// writing is lost; chat keeps its conversation in ChatStore. Returns nil when
    /// the composer couldn't be kept, which leaves it open.
    private func closeWindowsForDraftLink() -> Bool? {
        var closed = false
        if let draft = composer {
            if draft.hasContent {
                guard remember(draft) else { return nil }
                composer = nil
            } else if !clearDraft(draft) { return nil }
            closed = true
        }
        if review != nil { review = nil; clearLinkedReview(); closed = true }
        if chatPresented { chatPresented = false; closed = true }
        return closed
    }
    func dismissDraftLink() {
        draftLinkGeneration += 1
        pendingDraftLink = nil; draftLinkError = nil; resolvingDraftLink = false
    }
    func resolvePendingDraftLink() async {
        guard let id = pendingDraftLink else { return }
        if showingLinkedDraft(id) { pendingDraftLink = nil; draftLinkError = nil; return }
        draftLinkGeneration += 1; let token = draftLinkGeneration
        resolvingDraftLink = true; draftLinkError = nil
        defer { if token == draftLinkGeneration { resolvingDraftLink = false } }
        let selection = selected; let currentTab = tab; let currentAccount = account
        do {
            // Look the draft up first, so a failed lookup leaves the open window alone.
            // `fetch`: if the mini lacks it, it syncs that mail in before answering.
            let ref: MessageRef = try await api.get("/api/draft-link", query: [.init(name: "id", value: id), .init(name: "fetch", value: "1")])
            guard token == draftLinkGeneration, pendingDraftLink == id, !Task.isCancelled else { return }
            guard selected == selection, tab == currentTab, account == currentAccount else {
                draftLinkError = "Your selection changed. Try again when you’re ready to open the linked draft."
                return
            }
            if showingLinkedDraft(id) { pendingDraftLink = nil; return }
            guard let closed = closeWindowsForDraftLink() else {
                draftLinkError = "Couldn’t keep the open message on this iPhone, so the linked draft wasn’t opened. Save or close it, then try again."
                return
            }
            // A sheet still animating away can't be replaced by the review sheet.
            if closed {
                try? await Task.sleep(for: Self.sheetDismissal)
                guard token == draftLinkGeneration, pendingDraftLink == id, !Task.isCancelled,
                      review == nil, composer == nil, !chatPresented else { return }
            }
            pendingDraftLink = nil
            // Use the root-owned review sheet; list refreshes cannot replace this reference.
            review = ref; linkedReview = ref; linkedDraftId = id
        } catch {
            guard token == draftLinkGeneration, !Task.isCancelled else { return }
            draftLinkError = friendly(error)
        }
    }
    /// Open the email a `cxmail://message/…` or `cxmail://thread/…` link names.
    func receiveMessageLink(_ link: MessageLink) {
        dismissDraftLink()
        messageLinkGeneration += 1
        pendingMessageLink = link; messageLinkError = nil; linkedMessage = nil; messageLinkRequest += 1
    }
    func dismissMessageLink() {
        messageLinkGeneration += 1
        pendingMessageLink = nil; messageLinkError = nil; resolvingMessageLink = false; linkedMessage = nil
    }
    func resolvePendingMessageLink() async {
        guard let link = pendingMessageLink else { return }
        messageLinkGeneration += 1; let token = messageLinkGeneration
        resolvingMessageLink = true; messageLinkError = nil
        defer { if token == messageLinkGeneration { resolvingMessageLink = false } }
        let selection = selected; let currentTab = tab; let currentAccount = account
        do {
            // Look the email up first, so a failed lookup leaves the open window alone.
            let ref: MessageRef = try await api.get("/api/message-link", query: link.query + [.init(name: "fetch", value: "1")])
            guard token == messageLinkGeneration, pendingMessageLink == link, !Task.isCancelled else { return }
            guard selected == selection, tab == currentTab, account == currentAccount else {
                messageLinkError = "Your selection changed. Try again when you’re ready to open the linked email."
                return
            }
            guard closeWindowsForDraftLink() != nil else {
                messageLinkError = "Couldn’t keep the open message on this iPhone, so the linked email wasn’t opened. Save or close it, then try again."
                return
            }
            pendingMessageLink = nil
            linkedMessage = ref
        } catch {
            guard token == messageLinkGeneration, !Task.isCancelled else { return }
            messageLinkError = friendly(error)
        }
    }
    static let sheetDismissal: Duration = .milliseconds(450)
    func clearLinkedReview() {
        guard review == nil else { return }
        // A leftover banner for the draft that just closed (sent or dismissed) is stale.
        if let pending = pendingDraftLink, pending == linkedDraftId, !resolvingDraftLink {
            pendingDraftLink = nil; draftLinkError = nil
        }
        linkedReview = nil; linkedDraftId = nil
    }
    func load(more: Bool = false) async {
        if more && (loading || loadingMore || !hasMore) { return }
        generation += 1; let token = generation; let key = listKey
        if more { loadingMore = true } else {
            loading = true; loadingMore = false
            if tab != .search || searchScope != scope {
                rows = snapshot.lists[key] ?? []
                searchStatus = nil
            }
            hasMore = false
            error = nil; searchCursor = nil
            searchScope = tab == .search ? scope : nil
        }
        mailboxError = nil; mailboxOffline = false
        defer { if token == generation { loading = false; loadingMore = false } }
        let emptySearch = tab == .search && query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        if emptySearch { rows = []; searchStatus = nil }
        do {
            async let latestGroups: [AddressGroup]? = try? api.get("/api/address-groups")
            let accounts: [MailAccount] = try await api.get("/api/accounts")
            // Only labels and extra tabs: a mini without them, or a failed request, keeps the last ones.
            let groups = await latestGroups
            guard token == generation, key == listKey, !Task.isCancelled else { return }
            snapshot.accounts = accounts
            if let groups {
                snapshot.addressGroups = groups
                if let addressGroup, !groups.contains(where: { $0.id == addressGroup }) { scope = ""; return }
            }
            if emptySearch { online = true; persist(); return }
            var items = [URLQueryItem(name: "account", value: account)]
            if let addressGroup { items.append(.init(name: "group", value: String(addressGroup))) }
            if tab == .search {
                items += [.init(name: "q", value: query), .init(name: "client", value: api.searchSession), .init(name: "generation", value: String(token))]
            }
            else { items.append(.init(name: "view", value: tab == .inbox ? category : tab.rawValue)) }
            if tab == .search {
                do {
                    try await loadSearch(items: items, more: more, token: token, key: key)
                } catch MailError.searchBusy {
                    guard token == generation, key == listKey, !Task.isCancelled else { return }
                    searchStatus = "busy"
                }
                guard token == generation, key == listKey, !Task.isCancelled else { return }
                online = true; error = nil
                if searchStatus != "busy" { snapshot.saveList(rows, key: key); persist() }
                return
            }
            if more, let last = rows.last { items.append(.init(name: "before", value: last.date)) }
            let path: String
            switch tab {
            case .drafts: path = "/api/drafts"
            case .needsYou: path = "/api/needs-you"
            default: path = "/api/messages"
            }
            let fetched: [MailMessage]
            if tab == .drafts {
                items.append(.init(name: "include_superseded", value: "1"))
                let page: DraftPage = try await api.get(path, query: items)
                guard token == generation, key == listKey, !Task.isCancelled else { return }
                discardServerCopies(Set(page.superseded))
                fetched = page.drafts
            } else {
                fetched = try await api.get(path, query: items)
            }
            guard token == generation, key == listKey, !Task.isCancelled else { return }
            var seen = Set<String>()
            rows = (more ? rows + fetched : fetched).filter { seen.insert($0.id).inserted }
            hasMore = fetched.count == 50 && (tab == .inbox || tab == .sent)
            if tab == .needsYou && scope.isEmpty && !api.fixture { MailQuickActions.publish(fetched) }
            online = true; error = nil
            snapshot.saveList(rows, key: key); persist()
        } catch {
            guard token == generation, key == listKey, !Task.isCancelled else { return }
            if !more { rows = snapshot.lists[key] ?? []; searchStatus = nil }
            mailboxOffline = error is URLError
            if mailboxOffline { online = false }
            mailboxError = mailboxOffline ? "Check Tailscale and that CXMail is running on the mini." : friendly(error)
        }
    }
    private func searchPage(_ items: [URLQueryItem]) async throws -> SearchPage {
        do { return try await api.get("/api/search", query: items) }
        catch MailError.searchBusy {
            try await Task.sleep(for: .seconds(1))
            return try await api.get("/api/search", query: items)
        }
    }
    private func loadSearch(items: [URLQueryItem], more: Bool, token: Int, key: String) async throws {
        let page: SearchPage
        var append = more
        if more, let cursor = searchCursor {
            do { page = try await searchPage(items + [.init(name: "cursor", value: cursor)]) }
            catch MailError.searchExpired {
                // A ranked snapshot expiring is not a connection failure.
                // Refresh page one instead of retrying the same dead cursor.
                page = try await searchPage(items); append = false
            }
        } else {
            let keyword: SearchPage = try await searchPage(items + [.init(name: "mode", value: "keyword")])
            guard token == generation, key == listKey, !Task.isCancelled else { return }
            rows = keyword.results; searchStatus = keyword.semanticStatus
            searchCursor = keyword.nextCursor; hasMore = keyword.nextCursor != nil
            if keyword.semanticStatus == "exact" || keyword.semanticStatus == "disabled" { return }
            do { page = try await searchPage(items) }
            catch {
                guard token == generation, key == listKey, !Task.isCancelled else { return }
                searchStatus = "unavailable"; return
            }
        }
        guard token == generation, key == listKey, !Task.isCancelled else { return }
        var seen = Set<String>()
        rows = (append ? rows + page.results : page.results).filter { seen.insert($0.id).inserted }
        searchCursor = page.nextCursor; hasMore = page.nextCursor != nil; searchStatus = page.semanticStatus
    }
    func message(_ ref: MessageRef) async throws -> MailMessage {
        let message: MailMessage = try await api.get("/api/message", query: ref.query)
        if message.bodyError == nil { snapshot.messages[ref.id] = message }
        if snapshot.messages.count > 100 {
            let keep = Set(snapshot.messages.values.sorted { $0.date > $1.date }.prefix(80).map(\.id))
            snapshot.messages = snapshot.messages.filter { keep.contains($0.key) }
            snapshot.html = snapshot.html.filter { keep.contains($0.key) }
        }
        online = true; persist(); return message
    }
    func body(_ ref: MessageRef, images: Bool = false, automatic: Bool = false) async throws -> String {
        try await imageDocument(ref, images: images, automatic: automatic).html
    }
    func imageDocument(_ ref: MessageRef, images: Bool = false, automatic: Bool = false) async throws -> ImageDocument {
        let document = try await api.imageDocument(query: ref.query + (images ? [.init(name: "images", value: automatic ? "auto" : "1")] : []))
        // Never persist bodies after a remote-image opt-in.
        if !images { snapshot.html[ref.id] = document.html; persist() }
        return document
    }
    /// Reconcile the exact message in saved views while retaining unrelated mail.
    func updateCachedLists(for action: String, message: MailMessage) {
        for key in Array(snapshot.lists.keys) {
            guard let index = snapshot.lists[key]?.firstIndex(where: { $0.ref == message.ref }) else { continue }
            switch action {
            case "archive", "trash", "move":
                snapshot.lists[key]?.remove(at: index)
            case "read" where key.hasPrefix("inbox|unread|"):
                snapshot.lists[key]?.remove(at: index)
            case "unstar" where key.hasPrefix("inbox|starred|"):
                snapshot.lists[key]?.remove(at: index)
            case "read", "unread":
                snapshot.lists[key]?[index].read = action == "read"
            case "star", "unstar":
                snapshot.lists[key]?[index].starred = action == "star"
            default:
                break
            }
        }
    }
    func action(_ name: String, _ message: MailMessage, folder: String? = nil) async -> Bool {
        guard !pending.contains(message.id), !committingActions.contains(message.id),
              !deferredActions.contains(where: { $0.message.id == message.id }) else { return false }
        if ["archive", "trash", "move"].contains(name) {
            mutationFeedback = nil
            deferredActions.append(.init(name: name, message: message, folder: folder))
            if selected == message.ref { selected = nil }
            undoTask?.cancel()
            undoTask = Task { [weak self] in
                do { try await Task.sleep(for: .seconds(5)) }
                catch { return }
                await self?.commitDeferredActions()
            }
            return true
        }
        return await performAction(name, message, folder: folder)
    }

    func undoMailActions() {
        undoTask?.cancel()
        undoTask = nil
        deferredActions.removeAll()
    }

    private func commitDeferredActions() async {
        undoTask = nil
        let actions = deferredActions
        committingActions.formUnion(actions.map { $0.message.id })
        deferredActions.removeAll()
        for action in actions {
            _ = await performAction(action.name, action.message, folder: action.folder)
            committingActions.remove(action.message.id)
        }
    }

    private func performAction(_ name: String, _ message: MailMessage, folder: String?) async -> Bool {
        pending.insert(message.id); defer { pending.remove(message.id) }
        do {
            var body = message.ref.payload; body["action"] = name
            if let folder { body["to_folder"] = folder }
            let response: OK = try await api.post("/api/action", body: body)
            guard response.ok else { throw MailError.unexpected }
            let moved = ["archive", "trash", "move"].contains(name)
            if moved {
                snapshot.messages.removeValue(forKey: message.id); snapshot.html.removeValue(forKey: message.id)
            } else if var cached = snapshot.messages[message.id] {
                if name == "read" || name == "unread" { cached.read = name == "read" }
                if name == "star" || name == "unstar" { cached.starred = name == "star" }
                snapshot.messages[message.id] = cached
            }
            updateCachedLists(for: name, message: message)
            if moved || (tab == .inbox && ((category == "unread" && name == "read") || (category == "starred" && name == "unstar"))) {
                rows.removeAll { $0.ref == message.ref }
            } else if let index = rows.firstIndex(where: { $0.ref == message.ref }) {
                if name == "read" || name == "unread" { rows[index].read = name == "read" }
                if name == "star" || name == "unstar" { rows[index].starred = name == "star" }
            }
            persist()
            if moved, selected == message.ref { selected = nil }
            return true
        } catch {
            if Self.isCancellation(error) { return false }
            let action = ["trash": "move to Trash", "read": "mark read", "unread": "mark unread"][name] ?? name
            mutationFeedback = "Couldn’t confirm \(action) for “\(message.subject)”. \(friendly(error))"
            return false
        }
    }
    /// Notify Me / Stop Notifying for the message's whole conversation, like iOS Mail.
    func setNotify(_ message: MailMessage, _ on: Bool) async {
        guard !pending.contains(message.id) else { return }
        pending.insert(message.id); defer { pending.remove(message.id) }
        func apply(_ value: Bool?) {
            if let index = rows.firstIndex(where: { $0.id == message.id }) { rows[index].notify = value }
            snapshot.messages[message.id]?.notify = value
        }
        let previous = message.notify
        apply(on)
        do {
            var body = message.ref.payload; body["enabled"] = on
            let _: OK = try await api.post("/api/notifications/thread", body: body)
            // Other copies of the thread pick up the flag on the next list refresh.
            for key in Array(snapshot.lists.keys) {
                if let index = snapshot.lists[key]?.firstIndex(where: { $0.ref == message.ref }) {
                    snapshot.lists[key]?[index].notify = on
                }
            }
            persist()
            notice = on ? "You’ll be notified of replies" : "Reply notifications off"
            if on, !api.fixture, !PushNotifications.shared.enabled { await PushNotifications.shared.enable() }
        } catch {
            if Self.isCancellation(error) { return }
            apply(previous)
            self.error = friendly(error)
        }
    }
    static func isCancellation(_ error: Error) -> Bool {
        if error is CancellationError { return true }
        if let url = error as? URLError, url.code == .cancelled { return true }
        return false
    }
    /// Reply or Proposed Reply from a notification's press-and-hold menu. Both
    /// open the normal reply composer; Proposed Reply then asks the mini for an
    /// in-voice draft and hands it to that composer, which the person edits and
    /// reviews before anything is sent.
    func replyFromNotification(_ ref: MessageRef, proposed: Bool) async {
        let message: MailMessage
        do { message = try await self.message(ref) } catch { self.error = friendly(error); return }
        newDraft(reply: message)
        // A recovered draft or another open composer wins; never write into it.
        guard proposed, let draft = composer, draft.reply == ref, draft.body.isEmpty else { return }
        proposedReply = .writing(draft.id)
        do {
            let result: ProposedReplyResponse = try await api.post("/api/proposed-reply", body: ref.payload)
            guard proposedReply == .writing(draft.id) else { return }
            proposedReply = .ready(draft.id, result.body)
        } catch {
            guard proposedReply == .writing(draft.id) else { return }
            proposedReply = .failed(draft.id, friendly(error))
        }
    }

    func matchingReply(to ref: MessageRef, all: Bool = false) -> LocalDraft? {
        localDrafts.first { draft in
            draft.revision == nil && draft.reply == ref && draft.account == ref.account
                && (draft.replyAll ?? !draft.cc.isEmpty) == all
        }
    }

    func newDraft(reply: MailMessage? = nil, all: Bool = false) {
        guard composer == nil else { return }
        if let reply {
            composer = matchingReply(to: reply.ref, all: all) ?? .reply(to: reply, all: all)
        } else {
            let fallback = snapshot.accounts.first(where: { !$0.hidden }) ?? snapshot.accounts.first
            // An address tab starts from the account its mail arrives in.
            let arrivesIn = addressGroup == nil ? nil : rows.first?.account
            composer = .init(account: account.isEmpty ? arrivesIn ?? fallback?.id ?? "" : account)
        }
    }

    /// A draft's UUID survives a rebased server revision. Two local edits may
    /// legitimately point at the same server revision after a rebase.
    @discardableResult
    func remember(_ draft: LocalDraft) -> Bool {
        writeShelf([draft] + localDrafts.filter { $0.id != draft.id })
    }

    private func writeShelf(_ entries: [LocalDraft]) -> Bool {
        do {
            if shelfUnavailable { throw CocoaError(.fileReadUnknown) }
            try cache.save(entries, name: MailCache.shelf)
            let kept = Set(entries.flatMap(\.localAttachmentIDs))
            let removed = Set(localDrafts.flatMap(\.localAttachmentIDs)).subtracting(kept)
            localDrafts = entries
            for id in removed { removePhoto(id) }
            return true
        } catch {
            self.error = "Couldn’t save changes on this iPhone. Keep the composer open and save to the mini."
            return false
        }
    }

    @discardableResult
    func clearDraft(_ draft: LocalDraft? = nil) -> Bool {
        guard let target = draft ?? composer ?? recoveredDraft else { return true }
        if localDrafts.contains(where: { $0.id == target.id }),
           !writeShelf(localDrafts.filter { $0.id != target.id }) { return false }
        if composer?.id == target.id { composer = nil }
        return true
    }
    private var photoDirectory: URL { cache.directory.appendingPathComponent("compose-photos", isDirectory: true) }
    func storePhoto(_ photo: ComposePhoto) throws {
        try FileManager.default.createDirectory(at: photoDirectory, withIntermediateDirectories: true)
        try photo.data.write(to: photoDirectory.appendingPathComponent(photo.id.uuidString + (photo.isImage ? ".jpg" : ".bin")),
                             options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
    }
    /// An interrupted or failed write can leave the editor's in-memory copy
    /// as the only surviving attachment. Retry before closing that editor.
    func keepAttachments(_ photos: [ComposePhoto], for draft: LocalDraft) -> Bool {
        guard draft.localAttachmentIDs == Set(photos.map(\.id)) else {
            error = "An attachment is missing. Add it again before saving."
            return false
        }
        do {
            for photo in photos {
                let file = photoDirectory.appendingPathComponent(photo.id.uuidString + (photo.isImage ? ".jpg" : ".bin"))
                if !FileManager.default.isReadableFile(atPath: file.path) { try storePhoto(photo) }
            }
            return true
        } catch {
            self.error = "Couldn’t save an attachment on this iPhone. Keep the composer open and try again."
            return false
        }
    }
    func removePhoto(_ id: UUID) {
        for ext in [".jpg", ".bin"] {
            try? FileManager.default.removeItem(at: photoDirectory.appendingPathComponent(id.uuidString + ext))
        }
    }
    func loadFiles(_ refs: [DraftFile]) -> [ComposePhoto] {
        refs.compactMap { ref in
            (try? Data(contentsOf: photoDirectory.appendingPathComponent(ref.id.uuidString + ".bin"))).map { ComposePhoto(file: $0, name: ref.name, id: ref.id) }
        }
    }
    func loadPhotos(_ ids: [UUID]) -> [ComposePhoto] {
        ids.compactMap { id in
            (try? Data(contentsOf: photoDirectory.appendingPathComponent(id.uuidString + ".jpg"))).flatMap { ComposePhoto(jpeg: $0, id: id) }
        }
    }
    func saveDraft(_ draft: LocalDraft) async throws -> DraftResult {
        guard draft.valid else { throw MailError.server("Check the account and recipient email addresses.") }
        var body: [String: Any] = ["account": draft.account, "to": LocalDraft.addresses(draft.to), "cc": LocalDraft.addresses(draft.cc), "bcc": LocalDraft.addresses(draft.bcc ?? ""), "subject": draft.subject, "body": draft.body]
        if let reply = draft.reply { body["reply_folder"] = reply.folder; body["reply_uid"] = reply.uid }
        let photos = loadPhotos(draft.photos ?? [])
        let files = loadFiles(draft.files ?? [])
        guard photos.count == (draft.photos ?? []).count, files.count == (draft.files ?? []).count else {
            throw MailError.server("An attachment on this draft couldn’t be read. Remove it and add it again.")
        }
        // New drafts get them from compose_draft; saved drafts append them after their existing parts.
        if !photos.isEmpty { body["photos"] = photos.map { $0.data.base64EncodedString() } }
        if !files.isEmpty { body["files"] = files.map { ["name": $0.name, "data": $0.data.base64EncodedString()] } }
        let result: DraftResult
        if let revision = draft.revision {
            body["folder"] = revision.ref.folder
            body["uid"] = revision.ref.uid
            body["digest"] = revision.digest
            if let html = draft.bodyHtml { body["body_html"] = html }
            result = try await api.post("/api/draft-edit", body: body)
        } else {
            result = try await api.post("/api/draft", body: body)
        }
        clearDraft(draft)
        return result
    }
    func persist() {
        do { try cache.save(snapshot, name: "mail-v2.json") }
        catch { notice = "Mail is available now, but this phone couldn’t save an offline copy." }
    }
    /// Checks whether the logical draft (`draftId`) now points to a newer IMAP revision
    /// via the read-only SQLite `/api/draft-link` lookup. Transient failures return `.current`.
    func checkLatestRevision(for ref: MessageRef, draftId: String?) async -> DraftRevisionCheck {
        do {
            let latest: MessageRef
            if let draftId, !draftId.isEmpty {
                latest = try await api.get("/api/draft-link", query: ref.query + [.init(name: "id", value: draftId)])
            } else {
                latest = try await api.get("/api/draft-status", query: ref.query)
            }
            return latest == ref ? .current : .updated(latest)
        } catch MailError.draftUnavailable {
            return .gone
        } catch {
            return .current
        }
    }
    /// Sends a reviewed draft only if its `draft_id` still points to the reviewed UID.
    /// If a newer revision exists before or during send, returns `.superseded(latest)` so
    /// the caller refreshes and asks the user to review the new version instead of sending stale bytes.
    func sendReviewedDraft(_ preview: DraftPreview, draftId: String?) async throws -> GuardedSendOutcome {
        let resolvedId = preview.draftId ?? draftId
        if let resolvedId, !resolvedId.isEmpty {
            do {
                let latest: MessageRef = try await api.get("/api/draft-link", query: preview.ref.query + [.init(name: "id", value: resolvedId)])
                if latest != preview.ref { return .superseded(latest) }
            } catch MailError.draftUnavailable {
                return .missing
            } catch {
                if Self.isCancellation(error) { throw error }
                // Index lag (404) or transient lookup error falls through to /api/send, which
                // still enforces exact UID + digest + server-side draft_id verification.
            }
        }
        var body = preview.ref.payload
        body["digest"] = preview.digest
        if let resolvedId, !resolvedId.isEmpty { body["draft_id"] = resolvedId }
        do {
            let result: SendResult = try await api.post("/api/send", body: body)
            if result.ok {
                var retired = Set((result.superseded ?? []).filter { $0.account == preview.ref.account })
                if result.draftRemoved { retired.insert(preview.ref) }
                removeCachedDrafts(retired)
            }
            return .sent(result)
        } catch MailError.draftUnavailable {
            if case .updated(let latest) = await checkLatestRevision(for: preview.ref, draftId: resolvedId) {
                return .superseded(latest)
            }
            return .missing
        } catch MailError.reviewExpired {
            if case .updated(let latest) = await checkLatestRevision(for: preview.ref, draftId: resolvedId) {
                return .superseded(latest)
            }
            throw MailError.reviewExpired
        }
    }
    func refreshAfterMissingDraft(_ ref: MessageRef, presented: MessageRef? = nil) async {
        // The mini confirmed this exact server revision is gone. Invalidate
        // that revision in every saved list, keeping unrelated drafts and locally typed replies.
        removeCachedDrafts([ref])
        await load()
        let matches = { (candidate: MessageRef?) in candidate == ref || (presented != nil && candidate == presented) }
        // A different selection made during refresh belongs to the user.
        if matches(selected) { selected = nil }
        if matches(review) { review = nil }
        unavailableDraft = ref
        if matches(linkedReview) {
            linkedReview = nil
            linkedDraftId = nil
            notice = Self.linkedDraftGoneNotice
        }
    }
    private func removeCachedDrafts(_ refs: Set<MessageRef>) {
        guard !refs.isEmpty else { return }
        generation += 1; loading = false; loadingMore = false
        discardServerCopies(refs)
        persist()
    }
    // Never match by subject, or touch the separate shelf of local compositions.
    private func discardServerCopies(_ refs: Set<MessageRef>) {
        guard !refs.isEmpty else { return }
        rows.removeAll { refs.contains($0.ref) }
        for key in Array(snapshot.lists.keys) { snapshot.lists[key]?.removeAll { refs.contains($0.ref) } }
        for ref in refs {
            snapshot.messages.removeValue(forKey: ref.id)
            snapshot.html.removeValue(forKey: ref.id)
        }
    }
    static let linkedDraftGoneNotice = "That draft was already sent or deleted, so there’s nothing to open. Check Sent to confirm."
    func clearCache() {
        snapshot = .init(accounts: snapshot.accounts, addressGroups: snapshot.addressGroups); rows = []; selected = nil; cache.remove("mail-v2.json")
    }
    func friendly(_ error: Error) -> String {
        if Self.isCancellation(error) { return "The request was cancelled before the mini answered." }
        if error is URLError { return "Can’t reach the mini. Check Tailscale and that CXMail is running. Saved mail is still available." }
        return error.localizedDescription
    }
}

enum DraftRevisionCheck: Equatable {
    case current
    case gone
    case updated(MessageRef)
}

enum GuardedSendOutcome: Equatable {
    case sent(SendResult)
    case superseded(MessageRef)
    case missing
}

enum ProposedReplyState: Equatable {
    case writing(UUID)
    case ready(UUID, String)
    case failed(UUID, String)
    var draftID: UUID {
        switch self { case .writing(let id), .ready(let id, _), .failed(let id, _): id }
    }
}

struct ProposedReplyResponse: Decodable { let body: String }
