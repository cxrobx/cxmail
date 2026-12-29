import Foundation

struct MailAccount: Codable, Identifiable, Hashable {
    let id: String
    let email: String
    let name: String?
    let color: String?
    let hidden: Bool
    /// The desktop sidebar's account folder, if any. Folder members collapse
    /// into one folder tab. Older servers omit it, which decodes as nil.
    var group: String? = nil

    var shortLabel: String {
        if let name = name?.trimmingCharacters(in: .whitespacesAndNewlines), !name.isEmpty, name != email { return name }
        return email.split(separator: "@", maxSplits: 1).dropFirst().first.map(String.init) ?? email
    }
}

/// One of your other addresses whose mail lands in another account's inbox. The
/// mini reads these from the desktop's inbox groups (`remote/address_groups.py`).
struct AddressGroup: Codable, Identifiable, Hashable {
    let id: Int
    let name: String
    /// `#rrggbb`, as picked on the Mac.
    let color: String?
    /// The folder tab that holds it, and the account id it follows. The mini decides both.
    var folder: String? = nil
    var after: String? = nil

    /// How a tab selection names it, beside plain account ids.
    var scope: String { Self.prefix + String(id) }
    private static let prefix = "address:"
    static func id(in scope: String) -> Int? {
        scope.hasPrefix(prefix) ? Int(scope.dropFirst(prefix.count)) : nil
    }
}

struct MailAddress: Codable, Hashable {
    var name: String?
    var email: String
    var display: String { name.flatMap { $0.isEmpty ? nil : $0 } ?? email }
}

struct MessageRef: Codable, Hashable, Identifiable {
    var account: String
    var folder: String
    var uid: Int
    var id: String { "\(account.utf8.count):\(account)\(folder.utf8.count):\(folder):\(uid)" }
    var query: [URLQueryItem] {
        [.init(name: "account", value: account), .init(name: "folder", value: folder), .init(name: "uid", value: String(uid))]
    }
    var payload: [String: Any] { ["account": account, "folder": folder, "uid": uid] }
}

/// `/api/email-id`: the short ID, and the whole line Copy ID puts on the clipboard.
struct EmailID: Codable, Hashable {
    var code: String
    var text: String
}

struct SenderAuthentication: Codable, Hashable {
    var status: String
    var domain: String?
    var provider: String?
    var explanation: String
    var label: String {
        status == "passed" ? "Domain authenticated" : status == "failed" ? "Domain authentication failed" : "Sender authentication unavailable"
    }
    var symbol: String { status == "passed" ? "checkmark.seal" : status == "failed" ? "exclamationmark.shield" : "questionmark.circle" }
}

struct ImagePolicy: Codable, Hashable {
    var authentication: SenderAuthentication
    var senderEmail: String
    var senderTrusted: Bool
    var autoLoad: Bool
    var suspicious: Bool
    var hasRemoteImages: Bool
    var blockedReason: String?
    var permitsAutomaticImages: Bool {
        autoLoad && senderTrusted && authentication.status == "passed" && !suspicious
    }
}

struct MailMessage: Codable, Hashable, Identifiable {
    var account: String
    var folder: String
    var uid: Int
    var subject: String
    var fromName: String?
    var fromEmail: String?
    var date: String
    var snippet: String
    var read: Bool
    var starred: Bool
    /// Notify Me: the mini pushes every later reply in this conversation.
    var notify: Bool?
    var attachments: Bool
    var category: String?
    var recipients: [String]?
    /// The `AddressGroup` this was sent to (or from, in Sent and Drafts).
    var addressGroup: Int?
    var draft: Bool?
    var to: [MailAddress]?
    var cc: [MailAddress]?
    var cached: Bool?
    var hasHtml: Bool?
    var plainText: String?
    var attachmentNames: [String]?
    var receivedAttachments: [ReceivedAttachmentInfo]?
    var thread: [MailMessage]?
    var accountEmail: String?
    var imagesTrusted: Bool?
    var imagePolicy: ImagePolicy?
    var permitsAutomaticImages: Bool {
        guard let policy = imagePolicy else { return false }
        return policy.permitsAutomaticImages && policy.senderEmail.caseInsensitiveCompare(fromEmail ?? "") == .orderedSame
    }
    var bodyError: String?
    var needsLane: NeedsYouLane?
    var needsAction: String?
    var needsEvidence: String?
    var needsDeadline: String?
    var needsMembers: [NeedsMember]?
    var needsReason: String?
    var ref: MessageRef { .init(account: account, folder: folder, uid: uid) }
    var id: String { ref.id }
    var sender: String { fromName.flatMap { $0.isEmpty ? nil : $0 } ?? fromEmail ?? "Unknown sender" }
    var timestamp: Date? {
        ISO8601DateFormatter().date(from: date) ?? Self.fractional.date(from: date)
    }
    private static let fractional: ISO8601DateFormatter = {
        let f = ISO8601DateFormatter(); f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]; return f
    }()
}

struct MailFolder: Codable, Identifiable {
    var name: String
    var label: String
    var type: String?
    var id: String { name }
}

struct DraftPreview: Decodable {
    var accountId: String
    var folder: String
    var uid: Int
    var from: MailAddress
    var to: [MailAddress]
    var cc: [MailAddress]
    var bcc: [MailAddress]
    var subject: String
    var plainText: String?
    var editText: String?
    /// The same prose as simple markup (bold, lists, links), when it can carry it.
    var editHtml: String?
    var attachments: [String]
    var sendable: Bool
    var blockedReason: String?
    var digest: String
    /// The draft's identity across revisions (nil while the mini's index catches up).
    var draftId: String?
    var ref: MessageRef { .init(account: accountId, folder: folder, uid: uid) }
}

struct DraftResult: Decodable { var ok: Bool; var result: String?; var draft: MessageRef? }
struct ComposeContext: Decodable { var from: String; var html: String? }
struct SendResult: Decodable, Equatable {
    var ok: Bool
    var draftRemoved: Bool
    var note: String?
    var superseded: [MessageRef]?
}

struct DraftPage: Decodable {
    let drafts: [MailMessage]
    let superseded: [MessageRef]

    init(from decoder: Decoder) throws {
        // Older companions return only the visible page. Absence from that
        // page is never proof that a cached revision has been superseded.
        if var list = try? decoder.unkeyedContainer() {
            var rows: [MailMessage] = []
            while !list.isAtEnd { rows.append(try list.decode(MailMessage.self)) }
            drafts = rows
            superseded = []
        } else {
            let data = try decoder.container(keyedBy: Keys.self)
            drafts = try data.decode([MailMessage].self, forKey: .drafts)
            superseded = try data.decode([MessageRef].self, forKey: .superseded)
        }
    }
    private enum Keys: CodingKey { case drafts, superseded }
}
struct ScheduledSend: Decodable, Identifiable {
    var id: Int
    var account: String
    var folder: String
    var uid: Int
    var sendAt: String
    var subject: String
    var recipients: String
    var status: String
    var note: String?
    var ref: MessageRef { .init(account: account, folder: folder, uid: uid) }
    var date: Date? { ISO8601DateFormatter().date(from: sendAt) }
    var active: Bool { status == "pending" || status == "sending" }
    var title: String {
        switch status {
        case "pending": "Scheduled"
        case "sending": "Sending…"
        case "sent": "Sent"
        case "cancelled": "Cancelled"
        default: "Check Sent before retrying"
        }
    }
}
struct OK: Decodable { var ok: Bool }

enum MailTab: String, CaseIterable, Identifiable, Codable {
    case inbox, needsYou = "needs-you", drafts, sent, search
    var id: String { rawValue }
    var title: String { self == .needsYou ? "Needs You" : rawValue.capitalized }
    var symbol: String {
        switch self { case .inbox: "tray"; case .needsYou: "checklist"; case .drafts: "doc"; case .sent: "paperplane"; case .search: "magnifyingglass" }
    }
}

enum NeedsYouLane: String, CaseIterable, Identifiable, Codable {
    case needsResponse = "needs_response", waiting
    var id: String { rawValue }
    var title: String { self == .needsResponse ? "Needs my response" : "Waiting on them" }
}

/// Text snapshot captured when a saved draft is opened in the composer, so a live
/// remote revision knows whether the user has unsaved local edits.
struct DraftBaseline: Codable, Equatable {
    var to: String
    var cc: String
    var bcc: String
    var subject: String
    var body: String
    var bodyHtml: String? = nil

    init(to: String, cc: String, bcc: String, subject: String, body: String, bodyHtml: String? = nil) {
        self.to = to; self.cc = cc; self.bcc = bcc; self.subject = subject; self.body = body; self.bodyHtml = bodyHtml
    }

    init(preview: DraftPreview) {
        self.to = preview.to.map(\.email).joined(separator: ", ")
        self.cc = preview.cc.map(\.email).joined(separator: ", ")
        self.bcc = preview.bcc.map(\.email).joined(separator: ", ")
        self.subject = preview.subject
        self.body = preview.editText ?? ""
        self.bodyHtml = preview.editHtml
    }
}

struct DraftRevision: Codable, Equatable {
    var ref: MessageRef
    var digest: String
    var from: String
    var attachments: [String]
    /// Lets a save follow the draft when another client saved a newer revision.
    var draftId: String? = nil
    /// Original fields from this revision; nil on older recovered edits (conservatively treated as edited).
    var baseline: DraftBaseline? = nil
}

/// A file attached on the phone; its bytes live beside the draft shelf by id.
struct DraftFile: Codable, Equatable { var id: UUID; var name: String }

struct LocalDraft: Codable, Equatable, Identifiable {
    var id = UUID()
    var account = ""
    var to = ""
    var cc = ""
    var subject = ""
    var body = ""
    var reply: MessageRef?
    var revision: DraftRevision?
    var bcc: String?
    /// Photos added on the phone, stored beside the draft shelf by id (never inline,
    /// since the draft is re-saved on every keystroke).
    var photos: [UUID]?
    var files: [DraftFile]?
    /// A saved draft's formatted body, edited in place of `body` (which then holds
    /// its plain-text alternative). Nil for a plain-text draft or a new message.
    var bodyHtml: String?
    /// Distinguish Reply from Reply All even if a user subsequently changes Cc.
    /// Older versions saved neither the intent nor a reliable recipient baseline.
    var replyAll: Bool?
    var localAttachmentIDs: Set<UUID> { Set((photos ?? []) + (files ?? []).map(\.id)) }
    var hasContent: Bool {
        !to.isEmpty || !cc.isEmpty || !(bcc ?? "").isEmpty || !subject.isEmpty || !body.isEmpty
            || !(bodyHtml ?? "").isEmpty || !localAttachmentIDs.isEmpty
    }
    static func addresses(_ raw: String) -> [String] {
        raw.split(whereSeparator: { $0 == "," || $0 == ";" || $0.isWhitespace }).map(String.init)
    }
    private static func normalizedAddresses(_ raw: String) -> Set<String> {
        Set(addresses(raw).map { $0.lowercased() })
    }
    private static func normalizedText(_ raw: String) -> String {
        raw.trimmingCharacters(in: .whitespacesAndNewlines).replacingOccurrences(of: "\r\n", with: "\n")
    }
    func matches(_ preview: DraftPreview) -> Bool {
        Self.normalizedAddresses(to) == Set(preview.to.map { $0.email.lowercased() })
            && Self.normalizedAddresses(cc) == Set(preview.cc.map { $0.email.lowercased() })
            && Self.normalizedAddresses(bcc ?? "") == Set(preview.bcc.map { $0.email.lowercased() })
            && Self.normalizedText(subject) == Self.normalizedText(preview.subject)
            && (preview.editHtml.map { bodyHtml == $0 }
                ?? (Self.normalizedText(body) == Self.normalizedText(preview.editText ?? "")))
    }
    /// True when the person edited recipients, subject, or body relative to the opened revision.
    var hasLocalTextEdits: Bool {
        guard let baseline = revision?.baseline else { return true }
        return Self.normalizedAddresses(to) != Self.normalizedAddresses(baseline.to)
            || Self.normalizedAddresses(cc) != Self.normalizedAddresses(baseline.cc)
            || Self.normalizedAddresses(bcc ?? "") != Self.normalizedAddresses(baseline.bcc)
            || subject != baseline.subject
            || body != baseline.body
            || bodyHtml != baseline.bodyHtml
    }
    var valid: Bool {
        let recipients = Self.addresses(to)
        let copies = Self.addresses(cc)
        let blindCopies = Self.addresses(bcc ?? "")
        return !account.isEmpty && !recipients.isEmpty && recipients.count <= 50 && copies.count <= 50
            && blindCopies.count <= 50 && (recipients + copies + blindCopies).allSatisfy {
            $0.count < 320 &&
            $0.range(of: #"^[^\s<>@]+@[^\s<>@]+\.[^\s<>@]+$"#, options: .regularExpression) != nil
        } && subject.count <= 998
    }
    static func reply(to message: MailMessage, all: Bool) -> Self {
        let me = (message.accountEmail ?? "").lowercased()
        let sender = message.fromEmail ?? ""
        let direct = sender.lowercased() == me ? (message.to ?? []).map(\.email).filter { $0.lowercased() != me } : [sender]
        var seen = Set((direct + [me]).map { $0.lowercased() })
        let cc = all ? ((message.to ?? []) + (message.cc ?? [])).map(\.email).filter { seen.insert($0.lowercased()).inserted } : []
        return .init(account: message.account, to: direct.joined(separator: ", "), cc: cc.joined(separator: ", "), subject: message.subject.lowercased().hasPrefix("re:") ? message.subject : "Re: " + message.subject, reply: message.ref, replyAll: all)
    }
}

struct SearchPage: Decodable {
    var results: [MailMessage]
    var nextCursor: String?
    var semanticStatus: String
}
