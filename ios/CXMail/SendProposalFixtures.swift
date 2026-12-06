#if DEBUG
import Foundation

// MARK: - Send proposals (shapes from cxmail-db send_proposals.rs / cxmail-mcp ApprovalOutcome)

extension Fixtures {
    static let proposalID = "5f0c2b9e-1a2b-4c3d-8e9f-0123456789ab"
    static let proposalDigest = String(repeating: "7c", count: 32)
    static var proposalStatus = ProcessInfo.processInfo.arguments.contains("--no-proposals") ? "approved" : "pending"
    static var proposalItemStatus: [Int: String] = [:]
    static var proposalItemNote: [Int: String] = [:]
    /// The last approve body, for assertions in fixture-driven unit tests.
    static var lastProposalApproval: [String: Any]?

    static func proposalSendAt() -> String {
        // Next Monday 9:00 local, stored as the mini does: UTC with milliseconds.
        let next = Calendar.current.nextDate(after: .now, matching: .init(hour: 9, minute: 0, weekday: 2), matchingPolicy: .nextTime) ?? .now
        let f = ISO8601DateFormatter(); f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f.string(from: next)
    }

    static func proposalItems() -> [[String: Any]] {
        let rows: [(String, [[String: Any]], [[String: Any]], [[String: Any]], String)] = [
            ("A quick hello from the Riverside team",
             [["name": "Jordan Avery", "email": "jordan.avery@example.org"],
              ["name": NSNull(), "email": "planning-committee-long-address@riverside-community.example.com"],
              ["name": "Sam Ortiz", "email": "sam@example.net"]],
             [["name": "Priya Raman", "email": "priya@example.org"], ["name": NSNull(), "email": "office@example.com"]],
             [["name": "Records", "email": "records-archive@example.com"]],
             "Hi Jordan, Sam and the committee — following up on the open house next week. We would love to walk you through the new space and answer questions about the schedule.\n\nThe doors open at ten. Parking is behind the library, and the side entrance has a ramp. We will have coffee, the printed floor plans, and a short tour every half hour until two. If anyone on the committee can't make it, I'm glad to set up a separate visit later in the week or share a recorded walkthrough instead.\n\nThe draft schedule is attached to last month's minutes; the only change is that the music room now opens at eight on weekdays.\n\nThanks again for all the help this year.\n\nRiley Quinn\nRiverside planning team"),
            ("Checking in about Thursday",
             [["name": "Morgan Lee", "email": "morgan.lee@example.com"]], [], [],
             "Hi Morgan, are we still on for Thursday? I can bring the printed plans."),
            ("Notes from our call",
             [["name": "Taylor Brooks", "email": "taylor@example.net"]], [], [["name": NSNull(), "email": "notes@example.com"]],
             "Thanks for the time today. Here are the three things we agreed on."),
        ]
        return rows.enumerated().map { index, row in
            ["position": index, "folder": "Drafts", "uid": 40 + index, "draft_digest": String(repeating: "d\(index)", count: 32),
             "from_email": "me@example.com", "from_name": "Fixture Sender",
             "to": row.1, "cc": row.2, "bcc": row.3, "subject": row.0, "body_preview": row.4,
             "body_sha256": String(repeating: "b\(index)", count: 32),
             "status": proposalItemStatus[index] ?? (proposalStatus == "pending" ? "pending" : "rejected"),
             "scheduled_email_id": proposalItemStatus[index] == "scheduled" ? 900 + index : NSNull(),
             "note": proposalItemNote[index] ?? NSNull(),
             "draft_changed": ProcessInfo.processInfo.arguments.contains("--proposal-all-changed")]
        }
    }

    static func proposal() -> [String: Any] {
        let now = ISO8601DateFormatter().string(from: .now)
        let expires = ISO8601DateFormatter().string(from: .now.addingTimeInterval(36 * 3600))
        return ["id": proposalID, "account_id": "work", "send_at": proposalSendAt(), "status": proposalStatus,
                "proposal_sha256": proposalDigest, "proposed_by": "mcp", "note": "Open house follow-ups for Monday morning",
                "created_at": now, "expires_at": expires,
                "decided_at": proposalStatus == "pending" ? NSNull() : now as Any,
                "decided_by": proposalStatus == "pending" ? NSNull() : "remote" as Any,
                "items": proposalItems()]
    }

    static func sendProposalResponse(_ path: String, q: [String: String], body: [String: Any]?) throws -> Any {
        switch path {
        case "/api/send-proposals":
            return q["status"] == "pending" && proposalStatus != "pending" ? [] : [proposal()]
        case "/api/send-proposal":
            guard q["id"] == proposalID else { throw MailError.server("Send proposal not found") }
            return proposal()
        case "/api/send-proposals/approve":
            lastProposalApproval = body
            guard proposalStatus == "pending" else { throw MailError.server("This proposal is \(proposalStatus) and can no longer be approved.") }
            guard body?["proposal_sha256"] as? String == proposalDigest else {
                throw MailError.server("The proposal you approved does not match the stored one. Reopen it and review again.")
            }
            let rejected = Set(body?["reject_positions"] as? [Int] ?? [])
            var counts = ["scheduled": 0, "stale": 0, "rejected": 0, "failed": 0]
            for index in 0..<3 {
                if rejected.contains(index) { proposalItemStatus[index] = "rejected" }
                else if index == 1 && ProcessInfo.processInfo.arguments.contains("--proposal-stale") {
                    proposalItemStatus[index] = "stale"
                    proposalItemNote[index] = "The draft changed after it was proposed. Not scheduled: propose it again."
                } else { proposalItemStatus[index] = "scheduled" }
                counts[proposalItemStatus[index]!, default: 0] += 1
            }
            proposalStatus = "approved"
            return ["proposal": proposal(), "scheduled": counts["scheduled"]!, "stale": counts["stale"]!,
                    "rejected": counts["rejected"]!, "failed": counts["failed"]!, "ok": true]
        case "/api/send-proposals/reject":
            guard proposalStatus == "pending" else { throw MailError.server("This proposal was already decided.") }
            proposalStatus = "rejected"
            var out = proposal(); out["ok"] = true
            return out
        default:
            throw MailError.server("not found")
        }
    }
}
#endif
