import SwiftUI

// What the campaign screens say, worked out from what the mini reports. No views here,
// so every sentence can be tested.

/// The card at the top: what goes out, when, and whether it needs you.
struct CampaignHeadline: Equatable {
    var state: String
    var symbol: String
    var tint: Color
    var big: String
    var note: String
}

/// Someone the campaign can't move on for until a person decides.
struct CampaignNeed: Equatable, Identifiable {
    enum Kind: Equatable { case suggestion, turnedDown, stale, held }
    var id: Int
    var name: String
    var kind: Kind
    var why: String
    var action: String {
        switch kind {
        case .suggestion: "Review new wording"
        case .turnedDown, .stale, .held: "Choose what to do"
        }
    }
}

/// One row of the Emails list.
struct CampaignEmailRow: Equatable, Identifiable {
    var id: Int
    var name: String
    var line: String
    var leftOut: Bool
    /// Where it stands once the campaign is under way. Nil: nothing to say yet.
    var status: String?
    var searchText: String
}

extension CampaignDetail {
    private static let organization = ["brand", "company", "school", "organization", "business", "artist"]
    private static let person = ["greeting_name", "first_name", "name", "greeting"]
    /// Greetings for when nobody's name is known.
    private static let nobody: Set<String> = ["there", "team", "all", "everyone", "folks", "friends"]

    private static func value(_ keys: [String], _ slots: [String: String]) -> String? {
        keys.lazy.compactMap { slots[$0].map(CampaignEmail.trimmed) }
            .first { !$0.isEmpty && $0.count <= 80 && !$0.contains("\n") && !nobody.contains($0.lowercased()) }
    }
    /// Who an email is to: their company or act, then their own name, then the address.
    static func name(_ slots: [String: String]?, _ email: String) -> String {
        value(organization, slots ?? [:]) ?? value(person, slots ?? [:]) ?? email
    }

    func name(of id: Int) -> String {
        guard let row = recipients?.first(where: { $0.id == id }) else { return "This person" }
        return Self.name(row.slots, row.email)
    }
    func subject(of row: CampaignRecipient) -> String {
        if let assigned = subjects?[String(row.id)] { return assigned }
        let first = steps?.min { $0.stepOrder < $1.stepOrder }
        return CampaignEmail.fill(first?.subjectTemplate ?? "", row.slots ?? [:])
    }

    /// People added since the approval, when only they need a new one.
    var newPeople: [CampaignRecipient] {
        guard summary.reapproval, summary.reapprovalKind == "delta" else { return [] }
        return (recipients ?? []).filter { $0.status != "excluded" && $0.approvedAt == nil }
    }
    /// What the check stopped for this person and a person can release. It can be a
    /// follow-up, after their first email went out and nothing can be edited.
    func releasable(_ recipient: Int) -> CampaignEmailCheck.Email? {
        summary.isFinished ? nil : emailCheck?.emails.first { $0.id == recipient && $0.state == "held" && $0.canAllow }
    }

    /// Waiting on a person: new wording first, then what the check held.
    func needs(turnedDown: (CampaignSuggestedEdit) -> Bool) -> [CampaignNeed] {
        guard !summary.isFinished else { return [] }
        let suggested = (edits ?? []).map { edit -> CampaignNeed in
            let name = name(of: edit.recipientId)
            if edit.stale {
                return .init(id: edit.recipientId, name: name, kind: .stale,
                             why: "New wording was suggested, but the email has changed since. \(name) gets nothing until you choose.")
            }
            if turnedDown(edit) {
                return .init(id: edit.recipientId, name: name, kind: .turnedDown,
                             why: "You turned down the new wording. \(name) gets nothing until you choose.")
            }
            return .init(id: edit.recipientId, name: name, kind: .suggestion,
                         why: edit.reason ?? "New wording is ready. \(name) gets nothing until you’ve looked at it.")
        }
        let seen = Set(suggested.map(\.id))
        let held = (emailCheck?.emails ?? []).filter { $0.state == "held" && !seen.contains($0.id) }.map {
            CampaignNeed(id: $0.id, name: name(of: $0.id), kind: .held, why: "Held by the email check. \($0.why).")
        }
        return suggested + held
    }

    /// Everyone who gets an email, new people first, then the people somebody left out. Whoever needs a
    /// decision is above this list, not in it.
    func rows(except waiting: Set<Int> = []) -> [CampaignEmailRow] {
        let all = recipients ?? []
        let unchecked = Set((emailCheck?.emails ?? []).filter { $0.state == "unchecked" }.map(\.id))
        let names = all.map { Self.name($0.slots, $0.email) }
        let count = Dictionary(names.map { ($0, 1) }, uniquingKeysWith: +)
        let new = Set(newPeople.map(\.id))
        var added: [CampaignEmailRow] = [], getting: [CampaignEmailRow] = [], out: [CampaignEmailRow] = []
        for (person, name) in zip(all, names) {
            let subject = subject(of: person)
            // Two people at one place read the same, so those show the address.
            let line = subject.isEmpty || (count[name] ?? 0) > 1 && name != person.email ? person.email : subject
            let search = [name, person.email, subject].joined(separator: "\n")
            if person.status == "excluded" {
                guard person.excludeReason == "removed" else { continue }
                out.append(.init(id: person.id, name: name, line: "Left out. Gets nothing from this campaign.",
                                 leftOut: true, searchText: search))
            } else if !waiting.contains(person.id) {
                let isNew = new.contains(person.id)
                let status = unchecked.contains(person.id) && !summary.isFinished ? isNew ? "New, not checked yet" : "Not checked yet"
                    : isNew ? "New" : Self.status(person)
                let row = CampaignEmailRow(id: person.id, name: name, line: line, leftOut: false, status: status, searchText: search)
                if isNew { added.append(row) } else { getting.append(row) }
            }
        }
        return added + getting + out
    }
    private static func status(_ person: CampaignRecipient) -> String? {
        switch person.status {
        case nil, "", "pending": nil
        case "active", "done": "Sent"
        case let status?: CampaignFormat.recipientStatus(status)
        }
    }

    /// People the mini skipped, by reason. Not the ones a person left out.
    var skipped: [(reason: String, emails: [String])] {
        let rows = (recipients ?? []).filter { $0.status == "excluded" && $0.excludeReason != "removed" }
        return Dictionary(grouping: rows) { $0.excludeReason ?? "excluded" }
            .map { ($0.key, $0.value.map(\.email)) }.sorted { $0.reason < $1.reason }
    }

    /// People whose first email won't go out as things stand.
    var onHold: Int {
        let held = Set((edits ?? []).map(\.recipientId))
            .union((emailCheck?.emails ?? []).filter { $0.state != "allowed" }.map(\.id))
        return (recipients ?? []).count { $0.status == "pending" && held.contains($0.id) }
    }
}

extension CampaignSummary {
    private var oneEmailEach: Bool { (stepCount ?? 1) <= 1 }
    private static func emails(_ n: Int) -> String { n == 1 ? "1 email" : "\(n.formatted()) emails" }
    private static func people(_ n: Int) -> String { n == 1 ? "1 person" : "\(n.formatted()) people" }
    private var opensAt: String { CampaignFormat.hour(windowStartHour ?? 8) }
    /// "3 emails", or "emails to 42 people" when each person can get more than one.
    func amount(_ n: Int) -> String { oneEmailEach ? Self.emails(n) : "emails to \(Self.people(n))" }
    private static func capitalized(_ text: String) -> String { text.prefix(1).uppercased() + text.dropFirst() }

    /// `detail` is nil while it loads, and stays nil if it can't: what the check holds isn't
    /// known then, so nothing is promised.
    func headline(_ detail: CampaignDetail?, needsYou: Bool, now: Date = .now) -> CampaignHeadline {
        let hold = min(detail?.onHold ?? suggestedEdits, tally.pending)
        let going = tally.pending - hold
        let held = detail == nil || hold == 0 ? nil : "\(hold.formatted()) \(going > 0 ? "more " : "")\(hold == 1 ? "is" : "are") on hold."
        func join(_ parts: String?...) -> String { parts.compactMap { $0 }.joined(separator: " ") }
        func card(_ state: String, _ symbol: String, _ tint: Color, _ big: String, _ note: String) -> CampaignHeadline {
            .init(state: state, symbol: symbol, tint: tint, big: big, note: note)
        }
        let day = firstSendDay.map(CampaignFormat.longDay)
        let ahead = firstSendDay.map { $0 > now } ?? false

        switch status {
        case "completed":
            return card("Finished", "checkmark.circle", .secondary, results, "Nothing more goes out.")
        case "stopped":
            return card("Stopped", "stop.circle", .secondary,
                        neverSent ? "Stopped before anything went out" : results, "Nothing more goes out.")
        default: break
        }
        if pauseReason == "experiment_review", reapproval {
            return card("Waiting for your approval", "exclamationmark.circle.fill", .mailCaution, "New wording is ready",
                        "Nothing sends until you approve it.")
        }
        if reapproval || approvalLapsed && pauseReason == "fingerprint_mismatch" {
            return card("Needs your approval again", "exclamationmark.circle.fill", .mailCaution,
                        reapprovalKind == "delta" ? "New people were added" : "It changed after you approved it",
                        "Nothing sends until you approve it again.")
        }
        if approvalLapsed {
            return card("Your approval ran out", "exclamationmark.circle.fill", .mailCaution,
                        tally.pending > 0 ? "\(Self.people(tally.pending)) still to email" : "Some follow-ups are still to go",
                        "Nothing sends until you approve it again.")
        }
        if status == "paused" {
            let left = tally.pending > 0 ? "\(Self.people(tally.pending)) still to email." : nil
            if pausedByStopRule {
                let bounce = pauseReason?.contains("bounce") == true
                return card("Paused to protect your address", "exclamationmark.octagon.fill", .red,
                            bounce ? "Too many emails bounced"
                                : pauseReason?.contains("unsubscribe") == true ? "Too many people unsubscribed" : "A safety limit was reached",
                            join(bounce ? "\(tally.bounced) of \(tally.sendsSent) came back." : nil, left))
            }
            let why = pauseReason.flatMap { $0 == "remote_pause" ? nil : CampaignFormat.pauseReason($0) + "." }
            return card("Paused", "pause.circle.fill", .mailCaution, "Nothing is going out", join(why, left))
        }
        if status == "draft" {
            guard needsApproval else {
                return card("Draft", "pencil.circle", .secondary, "Not ready to approve",
                            (stepCount ?? 0) == 0 ? "It has no emails yet." : "It has nobody to send to yet.")
            }
            let finish = (detail?.performance?.forecast.finish)
                .flatMap { CampaignFormat.startDay(String($0.prefix(10))) }
                .flatMap { $0 > firstSendDay ?? now ? $0 : nil }.map { "Should finish by \(CampaignFormat.monthDay($0))." }
            return card("Waiting for your approval", "exclamationmark.circle.fill", .mailCaution,
                        going <= 0 ? "Nothing would go out yet"
                            : detail == nil ? Self.capitalized(amount(tally.pending)) + (oneEmailEach && tally.pending == 1 ? " is" : " are") + " waiting for you"
                            : Self.capitalized(amount(going)) + " would start " + (ahead ? day! : "as soon as you approve"),
                        join(checked(detail?.emailCheck), finish))
        }
        // Approved, or already sending. The list's own time comes from the schedule alone, so
        // it can name one when nothing may send.
        let due = CampaignFormat.date(detail?.summary.nextSendAt)
        if tally.sendsSent > 0 {
            let next = due.map { "Next one around \(CampaignFormat.soon($0, now: now))." }
            return card("Sending", "paperplane.circle.fill", .mailGood, results,
                        join(next, going > 0 ? "\(Self.people(detail == nil ? tally.pending : going)) still to email." : nil, held))
        }
        // Handed to the mail server, and the answer isn't recorded yet.
        if (tally.sendsTotal ?? 0) - tally.sendsUnknown - tally.sendsFailed > 0 {
            return card("Sending", "paperplane.circle.fill", .mailGood, "The first email is going out now", join(held))
        }
        let calm = needsYou || hold > 0 ? nil : "Nothing needs you."
        guard going > 0 else {
            guard hold > 0 else { return card("Approved", "checkmark.circle.fill", .mailGood, "Nobody is waiting for a first email", "") }
            return card("Approved", "checkmark.circle.fill", .mailGood, "Nothing can go out yet",
                        "\(Self.capitalized(amount(hold))) \(hold == 1 && oneEmailEach ? "is" : "are") on hold.")
        }
        guard detail != nil else {
            return card("Approved", "checkmark.circle.fill", .mailGood, ahead ? "Set to start \(day!)" : "Ready to go",
                        ahead ? "Starting at \(opensAt)." : "")
        }
        if ahead, let day {
            // More than a day's worth only starts then.
            let verb = going > (dailyCap ?? .max) ? "start" : oneEmailEach && going == 1 ? "goes out" : "go out"
            return card("Approved", "checkmark.circle.fill", .mailGood, Self.capitalized(amount(going)) + " \(verb) \(day)",
                        join("Starting at \(opensAt).", held, calm))
        }
        let next = due.map { "The first goes around \(CampaignFormat.soon($0, now: now))." }
        return card("Approved", "checkmark.circle.fill", .mailGood,
                    Self.capitalized(amount(going)) + (oneEmailEach && going == 1 ? " is" : " are") + " ready to go", join(next, held, calm))
    }

    private var results: String {
        let sent = "\(tally.sendsSent.formatted()) sent"
        return tally.replied == 0 ? sent : sent + ", \(tally.replied.formatted()) \(tally.replied == 1 ? "reply" : "replies")"
    }
    private func checked(_ check: CampaignEmailCheck?) -> String? {
        guard let check, !check.isEmpty else { return nil }
        guard check.stopped + check.allowed > 0 else {
            return check.passed == 1 ? "It passed the email check." : "All \(check.passed.formatted()) passed the email check."
        }
        return ["\(check.passed.formatted()) passed the email check.",
                check.allowed > 0 ? "\(check.allowed.formatted()) \(check.allowed == 1 ? "goes" : "go") out anyway." : nil,
                check.stopped > 0 ? "\(check.stopped.formatted()) won’t send yet." : nil].compactMap { $0 }.joined(separator: " ")
    }
}

extension CampaignFormat {
    /// "Tuesday, January 5"
    static func longDay(_ date: Date) -> String { date.formatted(.dateTime.weekday(.wide).month(.wide).day()) }
    static func monthDay(_ date: Date) -> String { date.formatted(.dateTime.month(.wide).day()) }
    /// "2:30 PM" today, "Monday at 8:00 AM" this week, "January 5" after that.
    static func soon(_ date: Date, now: Date = .now) -> String {
        let time = date.formatted(date: .omitted, time: .shortened)
        if Calendar.current.isDate(date, inSameDayAs: now) || date < now { return time }
        if date.timeIntervalSince(now) < 6 * 86_400 { return date.formatted(.dateTime.weekday(.wide)) + " at " + time }
        return monthDay(date)
    }
}

/// Which words of an email are new, for marking them.
enum CampaignWords {
    /// Words keep the space after them, so the marked text joins up.
    private static func pieces(_ text: String) -> [Substring] {
        var out: [Substring] = [], start = text.startIndex, inSpace = false
        for i in text.indices {
            let space = text[i].isWhitespace
            if inSpace, !space { out.append(text[start..<i]); start = i }
            inSpace = space
        }
        if start < text.endIndex { out.append(text[start...]) }
        return out
    }
    private static func word(_ piece: Substring) -> String { CampaignEmail.trimmed(String(piece)) }

    static func marked(_ new: String, since old: String) -> [(text: String, isNew: Bool)] {
        let now = pieces(new)
        let added = Set(now.map(word).difference(from: pieces(old).map(word)).insertions.compactMap { change -> Int? in
            if case .insert(let offset, _, _) = change { offset } else { nil }
        })
        var out: [(text: String, isNew: Bool)] = []
        for (index, piece) in now.enumerated() {
            let isNew = added.contains(index)
            // The space after the last marked word stays plain.
            let text = String(piece), body = isNew && !added.contains(index + 1) ? text.replacing(#/\s+$/#, with: "") : text
            if out.last?.isNew == isNew { out[out.count - 1].text += body } else { out.append((body, isNew)) }
            if body.count < text.count { out.append((String(text.dropFirst(body.count)), false)) }
        }
        return out
    }

    static func highlighted(_ new: String, since old: String) -> AttributedString {
        marked(new, since: old).reduce(into: AttributedString()) { all, piece in
            var text = AttributedString(piece.text)
            if piece.isNew { text.backgroundColor = Color.accentColor.opacity(0.2) }
            all += text
        }
    }
}

/// What this phone remembers about campaign emails. Nothing here changes what sends.
@MainActor @Observable
final class CampaignMemory {
    private static let readKey = "campaignEmailsRead", turnedDownKey = "campaignWordingTurnedDown", limit = 2_000
    private let defaults: UserDefaults
    private(set) var read: [String]
    private(set) var turnedDown: [String]

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        read = defaults.stringArray(forKey: Self.readKey) ?? []
        turnedDown = defaults.stringArray(forKey: Self.turnedDownKey) ?? []
    }
    static func forget(_ defaults: UserDefaults = .standard) {
        defaults.removeObject(forKey: readKey); defaults.removeObject(forKey: turnedDownKey)
    }
    /// The words are part of the key: an email that changed since is unread again.
    static func key(_ campaign: String, _ row: CampaignRecipient) -> String {
        let words = (row.slots ?? [:]).sorted { $0.key < $1.key }.map { "\($0.key)=\($0.value)" }.joined(separator: "\n")
        // Stable across launches, unlike `hashValue`.
        let sum = words.utf8.reduce(UInt64(14_695_981_039_346_656_037)) { ($0 ^ UInt64($1)) &* 1_099_511_628_211 }
        return "\(campaign)/\(row.id)/\(String(sum, radix: 36))"
    }
    func markRead(_ key: String) {
        guard !read.contains(key) else { return }
        read = Array((read + [key]).suffix(Self.limit))
        defaults.set(read, forKey: Self.readKey)
    }
    func turnDown(_ campaign: String, _ recipient: Int, _ suggestedAt: String?) {
        let key = Self.key(campaign, recipient, suggestedAt)
        guard !turnedDown.contains(key) else { return }
        turnedDown = Array((turnedDown + [key]).suffix(Self.limit))
        defaults.set(turnedDown, forKey: Self.turnedDownKey)
    }
    func hasTurnedDown(_ campaign: String, _ recipient: Int, _ suggestedAt: String?) -> Bool {
        turnedDown.contains(Self.key(campaign, recipient, suggestedAt))
    }
    /// New wording for the same person is a new question.
    private static func key(_ campaign: String, _ recipient: Int, _ suggestedAt: String?) -> String {
        "\(campaign)/\(recipient)/\(suggestedAt ?? "")"
    }
}

extension CampaignFormat {
    /// Who did it, as the activity list says it.
    static func actor(_ actor: String) -> String {
        switch actor {
        case "remote": "You, on iPhone or the web"
        case "desktop": "You, on the Mac"
        case "mcp", "agent": "An agent"
        case "runner": "CXMail"
        default: actor.prefix(1).uppercased() + actor.dropFirst()
        }
    }
}
