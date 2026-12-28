import SwiftUI

// Shapes mirror `cxmail-db/src/db/campaigns.rs` and `cxmail-mcp/src/remote_campaigns.rs`,
// decoded with `.convertFromSnakeCase`. Everything except identity is optional or
// defaulted, so a newer or older mini never makes the phone fail to decode.

struct CampaignCounts: Decodable, Hashable {
    var totalRecipients = 0, eligible = 0, pending = 0, active = 0, done = 0
    var replied = 0, bounced = 0, unsubscribed = 0, excluded = 0
    var sendsSent = 0, sendsUnknown = 0, sendsFailed = 0
    var sendsTodayCampaign = 0, sendsTodayAccount = 0, deltaNewRecipients = 0
    /// Every send row in any status. `nil` from a mini too old to report it, so
    /// the phone never claims "never sent" or offers Delete on a guess.
    var sendsTotal: Int?

    init() {}
    private enum CodingKeys: String, CodingKey {
        case totalRecipients, eligible, pending, active, done, replied, bounced, unsubscribed, excluded
        case sendsSent, sendsUnknown, sendsFailed, sendsTodayCampaign, sendsTodayAccount, deltaNewRecipients, sendsTotal
    }
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        func n(_ key: CodingKeys) -> Int { (try? c.decodeIfPresent(Int.self, forKey: key)).flatMap { $0 } ?? 0 }
        totalRecipients = n(.totalRecipients); eligible = n(.eligible); pending = n(.pending); active = n(.active)
        done = n(.done); replied = n(.replied); bounced = n(.bounced); unsubscribed = n(.unsubscribed)
        excluded = n(.excluded); sendsSent = n(.sendsSent); sendsUnknown = n(.sendsUnknown); sendsFailed = n(.sendsFailed)
        sendsTodayCampaign = n(.sendsTodayCampaign); sendsTodayAccount = n(.sendsTodayAccount)
        deltaNewRecipients = n(.deltaNewRecipients)
        sendsTotal = (try? c.decodeIfPresent(Int.self, forKey: .sendsTotal)).flatMap { $0 }
    }
}

struct CampaignApproval: Decodable, Hashable {
    var id: Int?
    var stepsSha256: String?
    var listSha256: String?
    var accountId: String?
    var dailyCap: Int?
    var expiresAt: String?
    var approverSurface: String?
    var approvalKind: String?
    var recipientCount: Int?
    var createdAt: String?
    /// The start date the person saw when approving (nil = as soon as approved).
    var startDate: String?
}

/// The limits every campaign and preview carry; shared formatting lives here.
protocol CampaignLimits {
    var dailyCap: Int? { get }
    var minGapSeconds: Int? { get }
    var maxGapSeconds: Int? { get }
    var windowDays: String? { get }
    var windowStartHour: Int? { get }
    var windowEndHour: Int? { get }
}

extension CampaignLimits {
    var windowText: String { CampaignFormat.window(days: windowDays, start: windowStartHour, end: windowEndHour) }
    var gapText: String { CampaignFormat.gap(min: minGapSeconds, max: maxGapSeconds) }
}

struct CampaignSummary: Decodable, Hashable, Identifiable, CampaignLimits {
    var id: String
    var name: String
    var accountId: String?
    var senderEmail: String?
    var senderIsCampaignAccount: Bool?
    var status: String
    var slots: [String]?
    var dailyCap: Int?
    var minGapSeconds: Int?
    var maxGapSeconds: Int?
    var windowDays: String?
    var windowStartHour: Int?
    var windowEndHour: Int?
    var approvalTtlDays: Int?
    var needsReapproval: Bool?
    var reapprovalKind: String?
    var pauseReason: String?
    var createdBy: String?
    var createdAt: String?
    var updatedAt: String?
    var stepCount: Int?
    var counts: CampaignCounts?
    var nextSendAt: String?
    var latestApproval: CampaignApproval?
    /// Local calendar day (`YYYY-MM-DD`) sending may begin; nil = as soon as approved.
    var startDate: String?
    /// Approved but waiting for its start date. A label on the status, not a status.
    var scheduled: Bool?
    /// Whether the emails print the postal address. An older mini doesn't say, and always prints it.
    var showPostalAddress: Bool?
    /// Emails that wait for a person to decide on a suggested edit.
    var editsWaiting: Int?

    var tally: CampaignCounts { counts ?? CampaignCounts() }
    var reapproval: Bool { needsReapproval ?? false }
    var isActive: Bool { status == "approved" || status == "sending" }
    var isFinished: Bool { status == "completed" || status == "stopped" }
    /// Zero send rows in any status: nothing was ever handed to SMTP.
    var neverSent: Bool { counts?.sendsTotal == 0 }
    /// A person may delete any campaign that never sent anything, unless it is mid-send.
    /// The mini re-checks this inside one transaction; this only decides what to offer.
    var canDelete: Bool { neverSent && status != "sending" }
    var showsAddress: Bool { showPostalAddress ?? true }
    var isScheduled: Bool { scheduled == true && startDay != nil }
    var startDay: Date? { CampaignFormat.startDay(startDate) }
    /// The first day anything can go out: the start date, or the next sending day after it.
    var firstSendDay: Date? { startDay.map { CampaignFormat.sendDay(from: $0, days: windowDays) } }
    /// The date can move until anything is sent; the mini enforces the same rule.
    var canChangeStartDate: Bool { !isFinished && neverSent }
    /// Same rule as the PWA and the desktop sidebar badge.
    var pausedByStopRule: Bool {
        guard status == "paused", let reason = pauseReason else { return false }
        if ["bounce_threshold", "unsubscribe_threshold", "fingerprint_mismatch", "approval_expired"].contains(reason) { return true }
        return reason.range(of: "bounce|unsubscribe|stop_rule|rate|threshold", options: [.regularExpression, .caseInsensitive]) != nil
    }
    var needsApproval: Bool { reapproval || (status == "draft" && (stepCount ?? 0) > 0 && tally.eligible > 0) }
    var suggestedEdits: Int { editsWaiting ?? 0 }
    var needsAttention: Bool { needsApproval || pausedByStopRule || suggestedEdits > 0 }
    /// Paused, and its approval no longer covers it. The mini refuses to resume
    /// this one: only a new approval restarts it.
    var approvalLapsed: Bool {
        guard status == "paused" else { return false }
        if pauseReason == "approval_expired" || pauseReason == "fingerprint_mismatch" { return true }
        guard let expiry = CampaignFormat.date(latestApproval?.expiresAt) else { return false }
        return expiry <= .now
    }
    /// Approve when a draft, changed or lapsed; resume when an approved campaign was paused.
    /// One paused before anybody approved it has nothing to resume.
    var reviewMode: CampaignReviewMode? {
        if status == "draft" || reapproval || approvalLapsed { return .approve }
        if status == "paused" { return latestApproval == nil ? .approve : .resume }
        return nil
    }
    var section: CampaignSection {
        if needsApproval || suggestedEdits > 0 { return .review }
        if isActive { return .active }
        if status == "paused" { return .paused }
        if status == "stopped" { return .stopped }
        if status == "completed" { return .completed }
        return .drafts
    }
    var badge: CampaignStatusBadge {
        if pausedByStopRule { return .init(title: "Paused by a stop rule", symbol: "exclamationmark.octagon.fill", tint: .red) }
        if reapproval { return .init(title: "Needs re-approval", symbol: "exclamationmark.circle.fill", tint: .orange) }
        if needsApproval { return .init(title: "Needs approval", symbol: "exclamationmark.circle.fill", tint: .orange) }
        if isScheduled, let day = firstSendDay {
            return .init(title: "Scheduled · \(day.formatted(.dateTime.month(.abbreviated).day()))", symbol: "calendar.badge.clock", tint: .accentColor)
        }
        switch status {
        case "draft": return .init(title: "Draft", symbol: "pencil.circle", tint: .secondary)
        case "approved": return .init(title: "Approved", symbol: "checkmark.circle.fill", tint: .green)
        case "sending": return .init(title: "Sending", symbol: "paperplane.circle.fill", tint: .green)
        case "paused": return .init(title: "Paused", symbol: "pause.circle.fill", tint: .orange)
        case "completed": return .init(title: "Completed", symbol: "checkmark.circle", tint: .secondary)
        case "stopped": return .init(title: neverSent ? "Stopped · never sent" : "Stopped", symbol: "stop.circle", tint: .secondary)
        default: return .init(title: status.replacingOccurrences(of: "_", with: " ").capitalized, symbol: "circle", tint: .secondary)
        }
    }
}

struct CampaignStatusBadge: Hashable {
    var title: String
    var symbol: String
    var tint: Color
}

enum CampaignReviewMode: String, Hashable {
    case approve, resume
}

enum CampaignSection: Int, CaseIterable, Identifiable {
    case review, active, paused, drafts, stopped, completed
    var id: Int { rawValue }
    var title: String {
        switch self {
        case .review: "Needs review"
        case .active: "Active"
        case .paused: "Paused"
        case .drafts: "Drafts"
        case .stopped: "Stopped"
        case .completed: "Completed"
        }
    }
}

struct CampaignStep: Decodable, Hashable, Identifiable {
    var id: Int?
    var stepOrder: Int
    var subjectTemplate: String?
    var bodyTemplate: String?
    var delayDays: Int?
    var delaySecondsOverride: Int?
    var stableID: Int { id ?? stepOrder }
    var subjectText: String { subjectTemplate.flatMap { $0.isEmpty ? nil : $0 } ?? "Reply in the same thread" }
    var timingText: String { stepOrder == 1 ? "Sent first" : "\(delayDays ?? 0) day\(delayDays == 1 ? "" : "s") later" }
}

struct CampaignRecipient: Decodable, Hashable, Identifiable {
    var id: Int
    var email: String
    var slots: [String: String]?
    var status: String?
    var excludeReason: String?
    var approvedAt: String?
    var stepsSent: Int?
    var lastSentAt: String?
}

struct CampaignEvent: Decodable, Hashable, Identifiable {
    var id: Int
    var eventType: String
    var actor: String?
    var createdAt: String?
}

struct CampaignForecast: Decodable, Hashable {
    var remaining: Int
    var next: String?
    var beforeExpiry: Int
    var finish: String?
    var sharing: Int
    var scheduled: Int
    var grouped: Int

    var report: String {
        let renewal = beforeExpiry < remaining ? " Further approval needed." : ""
        let mailbox = sharing == 0 ? "" : sharing == 1
            ? " One other campaign shares this mailbox."
            : " \(sharing) other campaigns share this mailbox."
        let limits = scheduled == 0 ? "" : " Local windows apply to \(scheduled) recipients and district limits to \(grouped)."
        return "\(beforeExpiry) of \(remaining) sends before expiry.\(renewal) Estimated finish with renewals and no replies is \(finish ?? "undetermined").\(mailbox)\(limits)"
    }
}

struct CampaignPerformance: Decodable, Hashable {
    var assignments: [String: String]?
    var variants: [String: [String: Int]]
    var health: String?
    var forecast: CampaignForecast
}

/// What the owner's check said about every email still to send. A held or
/// unchecked email doesn't send. Absent when no check is in use.
struct CampaignEmailCheck: Decodable, Hashable {
    struct Email: Decodable, Hashable, Identifiable {
        var recipientId: Int
        var email, subject, state, contentSha256: String
        var reasons: [String]
        var canAllow: Bool

        var id: Int { recipientId }
        var why: String {
            let text = reasons.joined(separator: "; ")
            var parts = text.isEmpty ? [] : [text.prefix(1).uppercased() + text.dropFirst()]
            if state == "allowed" { parts.insert("You chose to send this anyway.", at: 0) }
            if state == "unchecked", reasons.isEmpty { parts = ["Not checked yet"] }
            return parts.joined(separator: " ")
        }
    }
    var passed, held, unchecked, allowed: Int
    var emails: [Email]

    var isEmpty: Bool { passed + emails.count == 0 }
    var stopped: Int { held + unchecked }
    var counts: String {
        [(passed, "passed"), (held, "held"), (unchecked, "not checked yet"), (allowed, "sending anyway")]
            .filter { $0.0 > 0 }.map { "\($0.0) \($0.1)" }.joined(separator: " · ")
    }
    var explanation: String {
        [held > 0 ? "Held emails don’t send." : nil,
         unchecked > 0 ? "Emails not checked yet wait for the next check." : nil]
            .compactMap { $0 }.joined(separator: " ")
    }
}

struct CampaignDetail: Decodable, Hashable {
    var edits: [CampaignSuggestedEdit]?
    /// First subject by recipient id, when a plan wrote each email.
    var subjects: [String: String]?
    var emailCheck: CampaignEmailCheck?
    var performance: CampaignPerformance?
    var summary: CampaignSummary
    var steps: [CampaignStep]?
    var recipients: [CampaignRecipient]?
    var events: [CampaignEvent]?
    var stepsSha256: String?
    var listSha256: String?
    /// The schedule, the sender and where it stands. Words and people have their own.
    var termsSha256: String?
}

struct RenderedSampleStep: Decodable, Hashable {
    var stepOrder: Int
    var delayDays: Int?
    var subject: String?
    var bodyPlain: String?
    var threadedReply: Bool?
}

struct RenderedSample: Decodable, Hashable {
    var label: String?
    var email: String
    var isDeltaNew: Bool?
    var steps: [RenderedSampleStep]?
}

struct ExclusionGroup: Decodable, Hashable {
    var reason: String
    var count: Int?
    var emails: [String]?
}

struct CampaignPreview: Decodable, Hashable, CampaignLimits {
    var emailCheck: CampaignEmailCheck?
    var reviewSha256: String?
    var forecast: CampaignForecast?
    var campaignId: String
    var campaignName: String?
    var status: String?
    var senderAccountId: String?
    var senderEmail: String?
    var senderDisplayName: String?
    var senderIsCampaignAccount: Bool?
    var postalAddress: String?
    var showPostalAddress: Bool?
    var steps: [CampaignStep]?
    var samples: [RenderedSample]?
    var eligibleCount: Int?
    var deltaNewCount: Int?
    var previouslyApprovedCount: Int?
    var excludedTotal: Int?
    var exclusions: [ExclusionGroup]?
    var dailyCap: Int?
    var sendsTodayAccount: Int?
    var minGapSeconds: Int?
    var maxGapSeconds: Int?
    var windowDays: String?
    var windowStartHour: Int?
    var windowEndHour: Int?
    var approvalTtlDays: Int?
    var estimatedExpiry: String?
    var startDate: String?
    var stepsSha256: String?
    var listSha256: String?
    var termsSha256: String?
    var needsReapproval: Bool?
    var reapprovalKind: String?
    var blockers: [String]?

    var showsAddress: Bool { showPostalAddress ?? true }
    /// Only a preview carrying all three 64-hex fingerprints can be approved.
    var fingerprints: (steps: String, list: String, terms: String)? {
        guard let s = stepsSha256, let l = listSha256, let t = termsSha256,
              [s, l, t].allSatisfy(CampaignFormat.isDigest) else { return nil }
        return (s, l, t)
    }
    /// It is about exactly the emails `detail` lists, on the schedule and from the sender it shows.
    func covers(_ detail: CampaignDetail?) -> Bool {
        guard let prints = fingerprints, let detail else { return false }
        return campaignId == detail.summary.id && prints.steps == detail.stepsSha256 && prints.list == detail.listSha256
            && prints.terms == detail.termsSha256
    }
    var stepTotal: Int { max(steps?.count ?? 0, samples?.first?.steps?.count ?? 0) }
}

struct CampaignSenderAccount: Decodable, Hashable, Identifiable {
    var id: String
    var email: String
    var displayName: String?
    var campaignSender: Bool
}

struct CampaignSettings: Decodable, Hashable {
    var postalAddress: String?
    var accounts: [CampaignSenderAccount]?
    var senders: Int { (accounts ?? []).filter(\.campaignSender).count }
    var hasPostalAddress: Bool { !(postalAddress ?? "").trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
    var complete: Bool { senders > 0 && hasPostalAddress }
    var statusLine: String {
        let accounts = senders == 0 ? "No sending account yet" : senders == 1 ? "1 sending account" : "\(senders) sending accounts"
        return accounts + " · " + (hasPostalAddress ? "postal address set" : "postal address missing")
    }
}

struct CampaignSenderChange: Decodable, Hashable {
    var accountId: String?
    var email: String?
    var campaignSender: Bool
    var pausedCampaigns: Int?
}

struct CampaignPostalAddress: Decodable, Hashable {
    var postalAddress: String?
}

/// Navigation inside the Campaigns sheet. One path drives both the compact
/// stack and the wide split, so a layout change keeps the user's place.
enum CampaignRoute: Hashable {
    case settings
    /// The campaign: what goes out, who gets it, and its approval.
    case campaign(String)
    /// One person's finished email (campaign id, recipient id).
    case email(String, Int)
    case people(String)
    case details(String)
    case template(String)
    case activity(String)
    case skipped(String)
    /// Prepared wording waiting for approval, or the progress of a tested one.
    case plan(String)
    /// One step's full message (campaign id, step order).
    case step(String, Int)

    /// The campaign a route shows, if any.
    var campaignID: String? {
        switch self {
        case .settings: nil
        case .campaign(let id), .email(let id, _), .step(let id, _), .people(let id), .details(let id),
             .template(let id), .activity(let id), .skipped(let id), .plan(let id): id
        }
    }

    static func standardPath(id: String, in summaries: [CampaignSummary]) throws -> [CampaignRoute] {
        guard let summary = summaries.first(where: { $0.id == id }) else {
            throw MailError.server("This campaign is no longer available.")
        }
        guard summary.pauseReason != "experiment_review" else { throw MailError.noCampaignPlan }
        return [.campaign(id)]
    }

    /// `cxmail://campaigns[/settings | /<id>[/approve | /resume]]`. Approving and
    /// resuming happen on the campaign's own screen, so those open it too.
    static func path(from url: URL) -> [CampaignRoute]? {
        guard url.scheme == "cxmail", url.host == "campaigns" else { return nil }
        let parts = url.pathComponents.filter { $0 != "/" }
        let canonical = "cxmail://campaigns" + parts.map { "/" + $0 }.joined()
        guard url.absoluteString == canonical else { return nil }
        guard let first = parts.first else { return [] }
        if first == "settings" { return parts.count == 1 ? [.settings] : nil }
        guard first.range(of: #"^[A-Za-z0-9_-]{1,128}$"#, options: .regularExpression) != nil else { return nil }
        if parts.count == 1 { return [.campaign(first)] }
        if parts.count == 2, CampaignReviewMode(rawValue: parts[1]) != nil { return [.campaign(first)] }
        return nil
    }
}

enum CampaignFormat {
    static func isDigest(_ value: String) -> Bool {
        value.count == 64 && value.allSatisfy { $0.isHexDigit }
    }
    /// `window_days` is ISO weekday numbers, 1 = Monday.
    static func window(days: String?, start: Int?, end: Int?) -> String {
        let numbers = (days ?? "").split(separator: ",").compactMap { Int($0.trimmingCharacters(in: .whitespaces)) }
        let set = Set(numbers)
        let names = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
        let dayText: String
        if set.isEmpty || set == Set(1...7) { dayText = "Every day" }
        else if set == Set(1...5) { dayText = "Weekdays" }
        else if set == Set([6, 7]) { dayText = "Weekends" }
        else { dayText = numbers.sorted().compactMap { (1...7).contains($0) ? names[$0 - 1] : nil }.joined(separator: ", ") }
        guard let start, let end else { return dayText }
        return "\(dayText), \(hour(start))–\(hour(end))"
    }
    static func hour(_ value: Int) -> String {
        let h = ((value % 24) + 24) % 24
        let date = Calendar.current.date(bySettingHour: h, minute: 0, second: 0, of: Date(timeIntervalSince1970: 86_400 * 3)) ?? .now
        return date.formatted(.dateTime.hour())
    }
    static func gap(min: Int?, max: Int?) -> String {
        guard let min, let max else { return "—" }
        func text(_ s: Int) -> String { s < 120 ? "\(s) s" : s % 60 == 0 ? "\(s / 60) min" : String(format: "%.1f min", Double(s) / 60) }
        return min == max ? text(min) : "\(text(min))–\(text(max))"
    }
    /// A start date is a local calendar day, so it's parsed in the phone's
    /// calendar and zone; it never shifts a day the way a UTC parse can.
    static func startDay(_ value: String?) -> Date? {
        guard let value, value.count == 10 else { return nil }
        let parts = value.split(separator: "-").compactMap { Int($0) }
        guard parts.count == 3 else { return nil }
        return Calendar.current.date(from: DateComponents(year: parts[0], month: parts[1], day: parts[2]))
    }
    /// `day`, or the next one after it that `days` (ISO weekday numbers) sends on.
    static func sendDay(from day: Date, days: String?) -> Date {
        let sends = Set((days ?? "").split(separator: ",").compactMap { Int($0.trimmingCharacters(in: .whitespaces)) })
        return (0..<7).lazy.compactMap { Calendar.current.date(byAdding: .day, value: $0, to: day) }
            // Calendar counts from Sunday = 1.
            .first { sends.contains((Calendar.current.component(.weekday, from: $0) + 5) % 7 + 1) } ?? day
    }
    static func startDayString(_ date: Date) -> String {
        let c = Calendar.current.dateComponents([.year, .month, .day], from: date)
        return String(format: "%04d-%02d-%02d", c.year ?? 0, c.month ?? 0, c.day ?? 0)
    }
    static func startDayText(_ date: Date) -> String {
        date.formatted(.dateTime.weekday(.abbreviated).month(.abbreviated).day())
    }
    /// SQLite `datetime('now')` (UTC, no zone) or RFC 3339.
    static func date(_ value: String?) -> Date? {
        guard let value, !value.isEmpty else { return nil }
        let iso = ISO8601DateFormatter()
        iso.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        if let d = iso.date(from: value) { return d }
        iso.formatOptions = [.withInternetDateTime]
        if let d = iso.date(from: value) { return d }
        let sql = DateFormatter()
        sql.locale = Locale(identifier: "en_US_POSIX"); sql.timeZone = TimeZone(identifier: "UTC")
        sql.dateFormat = "yyyy-MM-dd HH:mm:ss"
        return sql.date(from: String(value.prefix(19)))
    }
    static func pauseReason(_ reason: String) -> String {
        switch reason {
        case "needs_reapproval", "fingerprint_mismatch": "Changed after approval"
        case "sender_disabled": "Sending account switched off"
        case "bounce_threshold": "Bounce rate too high"
        case "unsubscribe_threshold": "Unsubscribe rate too high"
        case "approval_expired": "Approval expired"
        case "remote_pause": "Paused from iPhone"
        default: reason.replacingOccurrences(of: "_", with: " ").capitalizedSentence
        }
    }
    static func exclusion(_ reason: String) -> String {
        if reason.hasPrefix("missing_slot:") { return "Missing \(reason.dropFirst("missing_slot:".count).replacingOccurrences(of: "_", with: " "))" }
        switch reason {
        case "suppressed_address": return "Suppressed address"
        case "suppressed_domain": return "Suppressed domain"
        case "duplicate": return "Duplicate"
        case "invalid_address": return "Invalid address"
        case "previously_emailed": return "Already emailed from this account"
        default: return reason.replacingOccurrences(of: "_", with: " ").capitalizedSentence
        }
    }
    static func event(_ type: String) -> String {
        switch type {
        case "campaign_created": "Created"
        case "campaign_updated": "Edited"
        case "campaign_updated_reapproval_required": "Edited, needs re-approval"
        case "campaign_approved": "Approved"
        case "campaign_delta_approved": "New recipients approved"
        case "campaign_resumed": "Resumed"
        case "recipients_removed": "Left out of this campaign"
        case "recipients_added": "People added"
        case "campaign_start_date_changed": "Start date changed"
        case "mailing_address_shown": "Mailing address shown"
        case "mailing_address_hidden": "Mailing address hidden"
        case "email_edited": "One email edited"
        case "email_edit_suggested": "Edit suggested to one email"
        case "email_edit_discarded": "Suggested edit discarded"
        case "campaign_paused": "Paused"
        case "campaign_stopped": "Stopped"
        case "campaign_completed": "Completed"
        case "approval_expired": "Approval expired"
        case "recipient_replied": "Recipient replied"
        case "recipient_bounced": "Recipient bounced"
        case "recipient_unsubscribed": "Recipient unsubscribed"
        case "recipient_suppressed_pre_send": "Suppressed before sending"
        case "send_failed": "Send failed"
        case "send_unknown": "Send outcome unknown"
        default: type.replacingOccurrences(of: "_", with: " ").capitalizedSentence
        }
    }
    static func recipientStatus(_ status: String?) -> String {
        guard let status, !status.isEmpty else { return "Pending" }
        return status.capitalizedSentence
    }
}

private extension String {
    var capitalizedSentence: String { prefix(1).uppercased() + dropFirst() }
}
