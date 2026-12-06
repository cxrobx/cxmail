import Foundation

/// Agent-proposed scheduled sends (specs/scheduled-send-proposals.md). Shapes
/// are the serde output of `cxmail-db` `send_proposals::Proposal` /
/// `ProposalItem` and `cxmail-mcp` `send_proposals::ApprovalOutcome`, decoded
/// with the client's snake_case conversion. The digest fields the phone does
/// not need (`draft_digest`, `body_sha256`) are deliberately not decoded.
struct SendProposalItem: Decodable, Identifiable, Hashable {
    var position: Int
    var folder: String
    var uid: Int
    var fromEmail: String
    var fromName: String?
    var to: [MailAddress]
    var cc: [MailAddress]
    var bcc: [MailAddress]
    var subject: String
    var bodyPreview: String
    /// pending · scheduled · rejected · stale · failed
    var status: String
    var scheduledEmailId: Int?
    var note: String?
    /// Set by the mini's live review read: the draft changed or was deleted
    /// after it was proposed, so approving won't send it. Absent from lists.
    var draftChanged: Bool?

    var id: Int { position }
    var from: MailAddress { .init(name: fromName, email: fromEmail) }
    var displaySubject: String { subject.isEmpty ? "(no subject)" : subject }
    var recipientCount: Int { to.count + cc.count + bcc.count }

    /// The per-item outcome the mini recorded at approval, or nil while undecided.
    var outcome: SendProposalItemOutcome? { SendProposalItemOutcome(rawValue: status) }
}

enum SendProposalItemOutcome: String {
    case scheduled, rejected, stale, failed
    var title: String {
        switch self {
        case .scheduled: "Scheduled"
        case .rejected: "Skipped · not scheduled"
        case .stale: "Changed since proposed · not scheduled"
        case .failed: "Couldn’t be scheduled"
        }
    }
    var symbol: String {
        switch self {
        case .scheduled: "clock.badge.checkmark"
        case .rejected: "minus.circle"
        case .stale: "exclamationmark.triangle.fill"
        case .failed: "xmark.octagon.fill"
        }
    }
    var isProblem: Bool { self == .stale || self == .failed }
}

struct SendProposal: Decodable, Identifiable, Hashable {
    var id: String
    var accountId: String
    var sendAt: String
    /// pending · approved · rejected · expired
    var status: String
    /// What the approver echoes back. Taken from the payload on screen, never computed here.
    var proposalSha256: String
    var proposedBy: String?
    var note: String?
    var createdAt: String
    var expiresAt: String
    var decidedAt: String?
    var decidedBy: String?
    var items: [SendProposalItem]

    var sendDate: Date? { SendProposalFormat.date(sendAt) }
    var expiryDate: Date? { SendProposalFormat.date(expiresAt) }
    var isPending: Bool { status == "pending" }
    /// Expiry is applied lazily by the mini on its next read; the phone stops
    /// offering approval as soon as the clock passes it.
    func isApprovable(now: Date = .now) -> Bool {
        guard isPending else { return false }
        guard let expiry = expiryDate else { return true }
        return expiry > now
    }
    /// Every undecided draft changed or vanished since it was proposed, so
    /// approving would schedule nothing (from the mini's live review read).
    var nothingSendable: Bool {
        let open = items.filter { $0.outcome == nil }
        return !open.isEmpty && open.allSatisfy { $0.draftChanged == true }
    }
    var emailCountText: String { "\(items.count) email\(items.count == 1 ? "" : "s")" }
    var statusText: String? {
        switch status {
        case "approved": "Approved"
        case "rejected": "Rejected · nothing was scheduled"
        case "expired": "Expired · nothing was scheduled"
        default: nil
        }
    }
}

struct SendProposalOutcome: Decodable {
    var proposal: SendProposal
    var scheduled: Int
    var stale: Int
    var rejected: Int
    var failed: Int

    /// Same wording as the desktop's toast.
    var summary: String {
        var parts = ["\(scheduled) scheduled for \(SendProposalFormat.when(proposal.sendDate, raw: proposal.sendAt))"]
        if stale > 0 { parts.append("\(stale) changed since proposed — not scheduled") }
        if failed > 0 { parts.append("\(failed) could not be scheduled") }
        if rejected > 0 { parts.append("\(rejected) skipped") }
        return parts.joined(separator: " · ")
    }
    var hasProblems: Bool { stale > 0 || failed > 0 }
}

enum SendProposalFormat {
    /// The mini stores RFC 3339 UTC with milliseconds (`2026-12-07T14:00:00.000Z`).
    static func date(_ value: String) -> Date? {
        let fractional = ISO8601DateFormatter()
        fractional.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return fractional.date(from: value) ?? ISO8601DateFormatter().date(from: value)
    }
    /// Local time with its zone, e.g. "Mon, Dec 7, 9:00 AM EST".
    static func when(_ date: Date?, raw: String, timeZone: TimeZone = .current) -> String {
        guard let date else { return raw }
        var style = Date.FormatStyle.dateTime.weekday(.abbreviated).month(.abbreviated).day()
            .hour().minute().timeZone(.specificName(.short))
        style.timeZone = timeZone
        return date.formatted(style)
    }
}

/// Deep link `cxmail://send-proposal/<id>`, the link the MCP returns to agents.
enum SendProposalLink {
    static func id(from url: URL) -> String? {
        guard url.scheme == "cxmail", url.host == "send-proposal" else { return nil }
        let id = url.pathComponents.dropFirst().first ?? ""
        // Same rule as the mini's `_proposal_id`: a UUID, hex and dashes.
        guard id.count == 36, id.allSatisfy({ $0.isHexDigit || $0 == "-" }) else { return nil }
        return id
    }
}
