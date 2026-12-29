#if DEBUG
import Foundation
import UIKit

/// Fiction-only, in-process transport. UI tests can never touch a real mailbox.
@MainActor enum Fixtures {
    static var draftLinkDelay: Duration = ProcessInfo.processInfo.arguments.contains("--slow-draft-link") ? .seconds(8) : .zero
    static var emailIDUnavailable = false
    /// What the last tapped link asked the mini for.
    static var lastLinkQuery: [String: String] = [:]
    static var draftLinkUnavailable = false
    static var draftLinkUID = 20
    static var messageLinkUnavailable = false
    static var expireSearchCursor = false
    static var searchBusyCount = 0
    static var searchDelay: Duration = .zero
    static var archived = Set<Int>()
    static var starred = Set<Int>()
    static var read = Set<Int>()
    static var notify = Set<Int>()
    static var needsMark: String?
    static var needsRule = "suggested"
    static var saved = false
    static var editedSubject: String?
    static let formattedDraftHTML = "<p>Thanks, Tuesday works.</p><ul><li><strong>Room:</strong> the studio</li><li>Bring the plan</li></ul>"
    static var sent = false
    static var sentUIDs: [Int] = []
    static var sendError: Error? = nil
    static var newerRevisionTriggered = false
    static var liveDraftPolls = 0
    static var composerContextLoads = 0
    static var revision = 0
    static var bodyRequests = 0
    static var chatStarts = 0
    static var lastChatText = ""
    static var lastChatImages = 0
    static var chatSentAt = Date.distantPast
    static let newerRevisionText = "Thanks, Tuesday works. Added on the Mac."
    static let updatedDraftHTML = "<html><head><meta name='viewport' content='width=device-width,initial-scale=1'></head><body style='font:17px -apple-system;line-height:1.6;padding:20px;color:#202124;background:white'><p>Updated version 2 body from Mac.</p></body></html>"
    static var lastDraftPhotos = 0
    /// Same rule as the mini: base64 JPEG only from the phone.
    static func validPhotos(_ value: Any?) throws -> Int {
        guard let list = value as? [String] else { return 0 }
        for item in list {
            guard let data = Data(base64Encoded: item), data.starts(with: [0xFF, 0xD8, 0xFF]) else {
                throw MailError.server("photos must be JPEG, PNG, GIF or WebP")
            }
        }
        return list.count
    }
    /// A fiction-only clipboard image so UI tests can exercise Paste.
    static func seedPasteboardPhoto() {
        let image = UIGraphicsImageRenderer(size: CGSize(width: 320, height: 240)).image { ctx in
            UIColor.systemTeal.setFill(); ctx.fill(CGRect(x: 0, y: 0, width: 320, height: 240))
            UIColor.white.setFill(); ctx.fill(CGRect(x: 100, y: 70, width: 120, height: 100))
        }
        UIPasteboard.general.image = image
    }
    static var scheduled: [[String: Any]] = []
    static var desktopSchedules: [[String: Any]] = []
    static var missingDrafts = Set<Int>()
    static var supersededDrafts: [MessageRef] = []
    static var draftPreviewRequests = 0
    static func message(_ uid: Int = 10, detail: Bool = false) -> [String: Any] {
        var value: [String: Any] = ["account": "work", "folder": "INBOX", "uid": uid,
            "subject": uid == 10 ? "A good place to pick this up" : "The next steps for our project",
            "from_name": uid == 10 ? "Jordan Lee" : "Alex Morgan", "from_email": "jordan@example.org",
            "date": "2026-11-14T17:30:00+00:00", "snippet": "Thanks for the thoughtful notes. Here’s what I’m thinking for next week.",
            "read": read.contains(uid), "starred": starred.contains(uid), "notify": notify.contains(uid), "attachments": true, "category": "primary", "recipients": ["Chris"]]
        let examples: [Int: (String, String, String)] = [
            12: ("Bluebird Billing", "Your November statement is ready", ""),
            13: ("Morgan Chen", "Re: Thursday’s session", "Thursday at 2 works for me. I’ll send the notes over beforehand."),
            14: ("Northline Travel", "Your trip receipt", "Thanks for riding with us. Your receipt is attached."),
            15: ("Casey Brooks", "A couple of ideas for the launch", "I pulled together a short list after our conversation yesterday."),
            16: ("Field Notes", "Something worth reading this weekend", "A few things we’ve been thinking about lately."),
            17: ("Jamie Rivera", "Files for next week", "Here’s everything in one place. Let me know if anything is missing.")
        ]
        if let example = examples[uid] { value["from_name"] = example.0; value["subject"] = example.1; value["snippet"] = example.2; value["attachments"] = uid == 12 || uid == 14 }
        if ProcessInfo.processInfo.arguments.contains("--address-tabs") { value["address_group"] = [13: 4, 15: 5, 17: 4][uid] }
        if detail {
            value.merge(["to": [["email": "me@example.com", "name": "Chris"]], "cc": [["email": "alex@example.org", "name": "Alex"]],
                "cached": true, "has_html": true, "attachment_names": ["Project outline.pdf"], "thread": uid == 10 ? [message(11)] : [],
                "account_email": "me@example.com", "images_trusted": false], uniquingKeysWith: { _, new in new })
            if ProcessInfo.processInfo.arguments.contains("--long-header") {
                value["subject"] = "Revised delivery schedule, usage rights and final cut list for the January video samples, with two open questions"
                value["to"] = ["Chris", "Alex Morgan", "Casey Brooks", "Morgan Chen", "Jamie Rivera"].map { ["email": "person@example.org", "name": $0] }
            }
            if uid == 10, ProcessInfo.processInfo.arguments.contains("--received-attachment-fixture") {
                value["received_attachments"] = [["index": 1, "name": "Project outline.pdf", "token": "fixture-file"]]
            }
        }
        return value
    }
    static var imageSenderTrusted = false
    static func imagePolicy() -> [String: Any] {
        let failed = ProcessInfo.processInfo.arguments.contains("--image-auth-failed")
        return ["authentication": ["status": failed ? "failed" : "passed", "domain": "example.org", "provider": "Google", "explanation": "The sender domain was checked. This does not verify links or attachments."],
                "sender_email": "jordan@example.org", "sender_trusted": imageSenderTrusted,
                "auto_load": imageSenderTrusted && !failed, "suspicious": failed,
                "has_remote_images": true, "blocked_reason": "Images require your permission."]
    }
    static let html = "<html><head><meta name='viewport' content='width=device-width,initial-scale=1'></head><body style='font:17px -apple-system;line-height:1.6;padding:20px;color:#202124;background:white'><p>Hi Chris,</p><p>Thanks for the thoughtful notes. I’ve had a chance to work through the outline, and I think we have a good place to pick this up.</p><p>Could we find a little time next week to talk through the next steps? Tuesday or Thursday would work well on my end.</p><p>I especially liked the idea of keeping the first version focused. Let’s start with what we’ll actually use, then take it from there.</p><p>Talk soon,<br>Jordan</p></body></html>"
    static let signature = """
    <div class="email-signature" style="margin-top:16px;font-family:-apple-system,sans-serif">
      <table cellpadding="0" cellspacing="0" style="border-collapse:collapse"><tr>
        <td style="padding-right:16px;vertical-align:middle;border-right:2px solid #ccc">
          <div style="font-size:36px;font-weight:700;letter-spacing:2px; color: #999;line-height:1">BS</div>
          <div style="font-size:9px;letter-spacing:3px; color: #aaa">STUDIO</div>
        </td>
        <td style="padding-left:16px;vertical-align:middle">
          <div style="font-size:16px;font-weight:600; color: #333">Morgan Reese</div>
          <div style="font-size:13px; color: #777">Bluebird Studio</div>
          <div style="margin-top:8px;font-size:12px; color: #888">morgan@example.com · bluebird.example.org</div>
        </td>
      </tr></table>
    </div>
    """
    // Same 600px table class as fixed-width account notices, with fiction only.
    static let fixedWidthHTML = """
    <html><head><meta name="viewport" content="width=device-width,initial-scale=1"></head>
    <body style="font:18px -apple-system;color:#202124;background:white">
    <table width="600" align="center" style="width:600px;min-width:600px;border-collapse:collapse"><tbody>
    <tr><td style="padding:10px"><span style="float:right">Right edge</span><span>Bluebird Studio</span></td></tr>
    <tr><td style="padding:10px"><h2>New sign-in to your account</h2><p>Hello Alex,</p>
    <p>We noticed a new sign-in to your Bluebird Studio account. You can review the complete details below.</p>
    <p style="white-space:nowrap"><strong>IP address: 2001:db8:1234:5678:90ab:cdef:1234:5678</strong></p>
    <p>Time: 15 November 2026, 12:00 UTC</p>
    <p>If this was you, you can ignore this email.</p>
    <p>If you do not recognise this sign-in, <a href="https://example.org/account">review your account</a> or contact our support team.</p>
    <h2>Need support?</h2><p>Find answers at <a href="https://example.org/help">https://example.org/help</a>.</p>
    <p>Keep this complete account notice for your records.</p><p>Bottom of the complete email</p>
    </td></tr></tbody></table></body></html>
    """
    static func response(_ path: String, query: [URLQueryItem], body: [String: Any]?) throws -> Data {
        let q = Dictionary(query.map { ($0.name, $0.value ?? "") }, uniquingKeysWith: { _, n in n })
        var result: Any = ["ok": true]
        switch path {
        case "/api/accounts": result = [["id": "work", "email": "me@example.com", "name": "Work", "hidden": false], ["id": "personal", "email": "personal@example.com", "name": "Personal", "hidden": false], ["id": "outreach", "email": "outreach@try.example.com", "name": "Outreach inbox", "hidden": true, "group": "Outreach"]]
        case "/api/address-groups":
            result = ProcessInfo.processInfo.arguments.contains("--address-tabs")
                ? [["id": 4, "name": "Harbor Books", "color": "#30d158", "folder": "Shops", "after": "work"],
                   ["id": 5, "name": "Tidewater", "color": "#ff9f0a", "folder": "Shops", "after": "work"]] : [[String: Any]]()
        case "/api/compose-context":
            composerContextLoads += 1
            result = ["from": q["account"] == "personal" ? "personal@example.com" : "me@example.com",
                      "html": q["account"] == "personal" ? NSNull() as Any : signature]
        case "/api/messages":
            if ProcessInfo.processInfo.arguments.contains("--offline") { throw URLError(.notConnectedToInternet) }
            if ProcessInfo.processInfo.arguments.contains("--empty") || q["account"] == "personal" || (q["q"] != nil && q["q"] != "project") { result = [[String: Any]]() }
            else { result = (10...17).map { message($0) }.filter { !archived.contains($0["uid"] as! Int) && (q["view"] != "unread" || !($0["read"] as! Bool)) && (q["view"] != "starred" || ($0["starred"] as! Bool)) && (q["group"] == nil || String($0["address_group"] as? Int ?? 0) == q["group"]) } }
        case "/api/needs-you/history":
            let mark: [String: Any] = ["id": "fixture-mark", "account": "me@example.com",
                "sender": "jordan@example.org", "sender_name": "Jordan Lee", "member_count": 2,
                "subject": "A good place to pick this up", "marked_at": "2026-12-14T10:00:00.000Z", "kind": needsMark ?? "false_positive"]
            let scope: [String: Any] = ["account_id": "work", "account": "me@example.com", "marks": 2,
                "sender": "alerts@example.org", "subject": "Backup stopped unexpectedly", "state": needsRule]
            result = ["marks": needsMark == nil ? [] : [mark], "patterns": [scope]]
        case "/api/needs-you/feedback":
            switch body?["action"] as? String {
            case "mark":
                guard let members = body?["members"] as? [[String: Any]], members.count == 2,
                      members.first?["source_id"] as? Int64 == 80 else { throw MailError.unexpected }
                needsMark = body?["kind"] as? String
                result = ["ok": true, "id": "fixture-mark"]
            case "restore":
                guard body?["id"] as? String == "fixture-mark" else { throw MailError.unexpected }
                needsMark = nil
            case "rule":
                guard body?["account_id"] as? String == "work" else { throw MailError.unexpected }
                let decision = body?["decision"] as? String
                needsRule = decision == "apply" ? "active" : decision == "dismiss" ? "dismissed" : "suggested"
            default: throw MailError.unexpected
            }
        case "/api/needs-you":
            if ProcessInfo.processInfo.arguments.contains("--offline") { throw URLError(.notConnectedToInternet) }
            var needsResponse = message(10)
            needsResponse["needs_lane"] = "needs_response"
            needsResponse["needs_action"] = "reply"
            needsResponse["needs_evidence"] = "Could you confirm a time this week?"
            needsResponse["needs_deadline"] = "2026-12-03"
            needsResponse["needs_reason"] = "Direct question"
            needsResponse["needs_members"] = [10, 12].map { uid -> [String: Any] in
                ["account_id": "work", "folder_name": "INBOX", "uid": uid, "source_id": uid + 70]
            }
            var waiting = message(11)
            waiting["needs_lane"] = "waiting"
            waiting["needs_action"] = "follow_up"
            result = q["account"] == "personal" ? [] : (needsMark == nil ? [needsResponse, waiting] : [waiting])
        case "/api/search":
            if q["cursor"] != nil && expireSearchCursor { expireSearchCursor = false; throw MailError.searchExpired }
            if q["mode"] != "keyword" && searchBusyCount > 0 { searchBusyCount -= 1; throw MailError.searchBusy }
            let matches = ["project", "project notes"].contains(q["q"] ?? "")
            result = ["results": matches ? [message(10), message(11)] : [], "semantic_status": q["mode"] == "keyword" ? "keyword" : "ready", "next_cursor": expireSearchCursor ? "fixture:50" : NSNull()]
        case "/api/message":
            var body = message(Int(q["uid"] ?? "10") ?? 10, detail: true)
            bodyRequests += 1
            if ProcessInfo.processInfo.arguments.contains("--body-unavailable") && bodyRequests == 1 {
                body["has_html"] = false
                body["body_error"] = "We couldn’t load this message. Try again."
            }
            if ProcessInfo.processInfo.arguments.contains("--image-policy") {
                body["image_policy"] = imagePolicy()
            }
            result = body
        case "/api/notifications/thread":
            let uid = body?["uid"] as? Int ?? 0
            if body?["enabled"] as? Bool == true { notify.insert(uid) } else { notify.remove(uid) }
            result = ["ok": true, "notify": notify.contains(uid)]
        case "/api/image-trust":
            imageSenderTrusted = body?["trusted"] as? Bool ?? false
            result = imagePolicy()
        case "/api/body", "/api/draft-body":
            let args = ProcessInfo.processInfo.arguments
            if path == "/api/draft-body",
               (args.contains("--live-draft-update") || args.contains("--stale-send-replaced")),
               q["uid"] == "21" {
                return Data(updatedDraftHTML.utf8)
            }
            return Data((args.contains("--fixed-width-email") ? fixedWidthHTML : html).utf8)
        case "/api/answer-mail":
            let scope = body?["account"] as? String ?? ""
            guard scope.isEmpty || scope == "work" else {
                result = ["text": "No supporting messages in this scope.", "sources": [], "uncited": false]
                break
            }
            result = [
                "text": "The team is ready to pick this up. [1]",
                "sources": [["result": ["account_id": "work", "folder_name": "INBOX", "uid": 10, "subject": "A good place to pick this up"], "source": "Email"]],
                "uncited": false
            ]
        case "/api/folders": result = [["name": "Archive", "label": "Archive", "type": "archive"], ["name": "Projects", "label": "Projects", "type": "other"]]
        case "/api/email-id":
            if emailIDUnavailable { throw MailError.server("This one has no ID. Only sent and received email has one.") }
            result = ["code": "cx-7k3qf2a", "text": "cx-7k3qf2a · Jordan Lee: “A good place to pick this up”"]
        case "/api/message-link":
            lastLinkQuery = q
            if ProcessInfo.processInfo.arguments.contains("--message-link-unavailable") || messageLinkUnavailable { throw URLError(.notConnectedToInternet) }
            result = MessageRef(account: "work", folder: "INBOX", uid: q["kind"] == "thread" ? 11 : 10).payload
        case "/api/draft-status", "/api/draft-link":
            let args = ProcessInfo.processInfo.arguments
            if let uid = Int(q["uid"] ?? "") {
                let ref = MessageRef(account: q["account"] ?? "", folder: q["folder"] ?? "", uid: uid)
                if args.contains("--reply-sent-elsewhere"), draftPreviewRequests > 0 {
                    liveDraftPolls += 1
                    if liveDraftPolls >= 5 { supersededDrafts = [ref] }
                }
                if supersededDrafts.contains(ref) { throw MailError.draftUnavailable }
                if path == "/api/draft-status" { result = ref.payload; break }
            }
            if q["uid"] == nil { lastLinkQuery = q }
            if draftLinkUnavailable || args.contains("--draft-link-unavailable") { throw URLError(.notConnectedToInternet) }
            var uid = draftLinkUID
            if args.contains("--newer-revision") {
                uid = newerRevisionTriggered ? draftLinkUID : 20
            } else if args.contains("--live-draft-update") {
                if draftPreviewRequests >= 1 { liveDraftPolls += 1; uid = 21 } else { uid = 20 }
            } else if args.contains("--composer-live-update") {
                if composerContextLoads >= 1 {
                    liveDraftPolls += 1
                    uid = liveDraftPolls >= 2 ? max(draftLinkUID, 21) : 20
                } else {
                    uid = 20
                }
            } else if args.contains("--missing-draft"), missingDrafts.contains(20) {
                uid = 21
            }
            result = ["account": "work", "folder": "Drafts", "uid": uid]
        case "/api/drafts":
            var draft = message(20); draft["draft"] = true; draft["folder"] = "Drafts"; draft["subject"] = "Re: A good place to pick this up"
            var drafts = [draft]
            if ProcessInfo.processInfo.arguments.contains("--missing-draft") {
                var current = draft; current["uid"] = 21; current["subject"] = "A current draft to review"
                drafts.append(current)
            }
            let active = sent ? [] : drafts.filter {
                let uid = $0["uid"] as! Int
                return !missingDrafts.contains(uid) && !supersededDrafts.contains(MessageRef(account: "work", folder: "Drafts", uid: uid))
            }
            if q["include_superseded"] == "1" {
                result = ["drafts": active, "superseded": supersededDrafts.map(\.payload)]
            } else { result = active }
        case "/api/action":
            let uid = body?["uid"] as? Int ?? 0
            switch body?["action"] as? String {
            case "archive", "move", "trash": archived.insert(uid)
            case "star": starred.insert(uid)
            case "unstar": starred.remove(uid)
            case "read": read.insert(uid)
            case "unread": read.remove(uid)
            default: break
            }
        case "/api/draft":
            lastDraftPhotos = try validPhotos(body?["photos"])
            if ProcessInfo.processInfo.arguments.contains("--paste-photo") && lastDraftPhotos != 1 {
                throw MailError.server("Expected exactly one pasted photo with this draft (got \(lastDraftPhotos), files \((body?["files"] as? [Any])?.count ?? 0)).")
            }
            saved = true
            result = ["ok": true, "draft": ["account": "work", "folder": "Drafts", "uid": 20]]
        case "/api/draft-preview":
            let args = ProcessInfo.processInfo.arguments
            let uid = Int(q["uid"] ?? "20") ?? 20
            draftPreviewRequests += 1
            if args.contains("--missing-draft") && uid == 20 {
                missingDrafts.insert(uid); throw MailError.draftUnavailable
            }
            if args.contains("--draft-preview-unavailable") && draftPreviewRequests == 1 { throw URLError(.timedOut) }
            let isLiveReplaced = (args.contains("--live-draft-update") || args.contains("--stale-send-replaced")) && uid >= 21
            let isNewerText = (args.contains("--newer-revision") || args.contains("--composer-live-update")) && uid >= 21
            let subject = isLiveReplaced ? "Updated subject from Mac" : (uid == 21 ? (editedSubject ?? "Re: A good place to pick this up") : "Re: A good place to pick this up")
            let digest = (isLiveReplaced || (args.contains("--composer-live-update") && uid >= 21)) ? String(repeating: "b", count: 64) : String(repeating: "a", count: 64)
            var preview: [String: Any] = ["account_id": "work", "folder": "Drafts", "uid": uid, "from": ["name": "Chris", "email": "me@example.com"], "to": [["email": "jordan@example.org"]], "cc": [], "bcc": [["email": "copy@example.org"]], "subject": subject, "plain_text": isNewerText ? newerRevisionText : "Thanks, Tuesday works.", "edit_text": isNewerText ? newerRevisionText : "Thanks, Tuesday works.", "draft_id": "0c5c3b0e-1d2f-4a3b-9c4d-5e6f7a8b9c0d", "attachments": args.contains("--draft-attachment-fixture") ? ["Study-planner.docx"] : [], "sendable": true, "digest": digest]
            if args.contains("--formatted-draft") {
                preview["edit_text"] = " Thanks, Tuesday works.  Room: the studio  Bring the plan"
                preview["edit_html"] = formattedDraftHTML
            }
            result = preview
        case "/api/draft-edit":
            let args = ProcessInfo.processInfo.arguments
            if args.contains("--newer-revision") {
                // Revision 20 was replaced elsewhere by 21, whose text differs.
                if body?["uid"] as? Int == 20 {
                    newerRevisionTriggered = true
                    draftLinkUID = 21
                    throw MailError.draftUnavailable
                }
                guard body?["uid"] as? Int == 21, body?["body"] as? String == newerRevisionText else {
                    throw MailError.server("Expected the latest text on revision 21.")
                }
                lastDraftPhotos = try validPhotos(body?["photos"])
                if args.contains("--paste-photo") && lastDraftPhotos != 1 {
                    throw MailError.server("Expected exactly one pasted photo with this draft (got \(lastDraftPhotos), files \((body?["files"] as? [Any])?.count ?? 0)).")
                }
                draftLinkUID = 22
                result = ["ok": true, "draft": ["account": "work", "folder": "Drafts", "uid": 22]]
                break
            }
            if args.contains("--composer-live-update") {
                guard body?["uid"] as? Int == 21, body?["digest"] as? String == String(repeating: "b", count: 64) else {
                    throw MailError.draftUnavailable
                }
                editedSubject = body?["subject"] as? String
                draftLinkUID = 22
                result = ["ok": true, "draft": ["account": "work", "folder": "Drafts", "uid": 22]]
                break
            }
            guard body?["uid"] as? Int == 20, body?["digest"] as? String == String(repeating: "a", count: 64),
                  body?["bcc"] as? [String] == ["copy@example.org"]
            else { throw MailError.reviewExpired }
            if args.contains("--formatted-draft") {
                // The edited body must come back as markup with the list and bold intact.
                let html = body?["body_html"] as? String ?? ""
                guard html.contains("<ul><li><strong>Room:</strong> the studio</li>"),
                      html.contains("<li>Bring the plan</li>"), html.contains("<li>Snacks</li>"),
                      html.hasPrefix("<p>Thanks, Tuesday works.</p><ul>"), html.hasSuffix("</ul>"),
                      (body?["body"] as? String ?? "").contains("• Snacks")
                else { throw MailError.server("Formatting was lost: \(html)") }
            }
            editedSubject = body?["subject"] as? String
            lastDraftPhotos = try validPhotos(body?["photos"])
            if args.contains("--paste-photo") && lastDraftPhotos != 1 {
                throw MailError.server("Expected exactly one pasted photo with this draft (got \(lastDraftPhotos), files \((body?["files"] as? [Any])?.count ?? 0)).")
            }
            draftLinkUID = 21
            result = ["ok": true, "draft": ["account": "work", "folder": "Drafts", "uid": 21]]
        case "/api/message-attachment":
            guard q["account"] == "work", q["folder"] == "INBOX", q["uid"] == "10", q["index"] == "1",
                  q["token"] == "fixture-file" else { throw MailError.server("That attachment is unavailable.") }
            return UIGraphicsPDFRenderer(bounds: CGRect(x: 0, y: 0, width: 612, height: 792)).pdfData { context in
                context.beginPage()
                ("Project outline fixture" as NSString).draw(at: CGPoint(x: 60, y: 60), withAttributes: [
                    .font: UIFont.systemFont(ofSize: 24), .foregroundColor: UIColor.black,
                ])
            }
        case "/api/draft-attachment":
            guard q["uid"] == "20", q["index"] == "0", q["digest"] == String(repeating: "a", count: 64)
            else { throw MailError.reviewExpired }
            if ProcessInfo.processInfo.arguments.contains("--attachment-review-expired") { throw MailError.reviewExpired }
            if q["render"] == "word", ProcessInfo.processInfo.arguments.contains("--word-page-fixture") {
                return UIGraphicsPDFRenderer(bounds: CGRect(x: 0, y: 0, width: 612, height: 792)).pdfData { output in
                    output.beginPage()
                    ("Study planner QA sample" as NSString).draw(at: CGPoint(x: 60, y: 60), withAttributes: [
                        .font: UIFont.systemFont(ofSize: 24), .foregroundColor: UIColor.black,
                    ])
                }
            }
            return Data(base64Encoded: "UEsDBBQAAAAIAFl7cV10JJxTuwAAAD4BAAATAAAAW0NvbnRlbnRfVHlwZXNdLnhtbJWQuQ7CMAyGX6XKiqgRAwNquwArMPACVuq2EbkUuxxvT8o1sDHa//FZrk73SFzcnPVcq0EkrgFYD+SQyxDJZ6ULyaHkMfUQUZ+xJ1guFivQwQt5mcvUoZpqSx2OVordLa/ZBF+rRJZVsXkZJ1atMEZrNErW4eLbH8r8TShz8unhwUSeZYOCpjpcKCXTUnHEJHt0uQ6uIbXQBj26jCgn41+80HVG0zc/tcUUNDEb3ztbfhWHxn/ugOfbmgdQSwMEFAAAAAgAWXtxXWF7L0OJAAAA8gAAAAsAAABfcmVscy8ucmVsc43POw4CIRAG4KsQDrCzWlgYoLLZ1ngBAsMjLo8MGPX2UlisxsJy5p98f0accdU9ltxCrI090pqb5KH3egRoJmDSbSoV80hcoaT7GMlD1eaqPcJ+ng9AW4MrsTXZYiWnxe44uzwr/mMX56LBUzG3hLn/qPi6GLImj13yeyEL9r2eBstBCfh4Ub0AUEsDBBQAAAAIAFl7cV19AY7jgQAAAKkAAAARAAAAd29yZC9kb2N1bWVudC54bWxFzkEKwyAQBdCrSA7QCV10IVboEUpPYNQmAWccRoPN7RvTRTfvM3z4jGk6ZL9hpKo+mKjodh+WWlkDFL9EdOWSOdLRvbOgq8cpM7QsgSX7WMpKMya4juMN0K00WNP0lMPekzvSqfZVt7ArTo4oino+VHHIKRroZVdO+fQ3AP/n7BdQSwECFAMUAAAACABZe3FddCScU7sAAAA+AQAAEwAAAAAAAAAAAAAAgAEAAAAAW0NvbnRlbnRfVHlwZXNdLnhtbFBLAQIUAxQAAAAIAFl7cV1hey9DiQAAAPIAAAALAAAAAAAAAAAAAACAAewAAABfcmVscy8ucmVsc1BLAQIUAxQAAAAIAFl7cV19AY7jgQAAAKkAAAARAAAAAAAAAAAAAACAAZ4BAAB3b3JkL2RvY3VtZW50LnhtbFBLBQYAAAAAAwADALkAAABOAgAAAAA=")!
        case "/api/send":
            if let sendError { throw sendError }
            if ProcessInfo.processInfo.arguments.contains("--stale-draft") { throw MailError.server("The draft changed after you reviewed it. Reopen it and review again.") }
            if ProcessInfo.processInfo.arguments.contains("--stale-send-replaced"), body?["uid"] as? Int == 20 {
                draftLinkUID = 21
                throw MailError.reviewExpired
            }
            if let uid = body?["uid"] as? Int { sentUIDs.append(uid) }
            sent = true
            var response: [String: Any] = ["ok": true, "draft_removed": true]
            if !supersededDrafts.isEmpty { response["superseded"] = supersededDrafts.map(\.payload) }
            result = response
        case "/api/outbox/desktop": result = ["active": true, "rows": desktopSchedules]
        case "/api/outbox/desktop/cancel":
            guard let id = body?["id"] as? Int, let revision = body?["revision"] as? String,
                  let index = desktopSchedules.firstIndex(where: {
                    $0["id"] as? Int == id && $0["revision"] as? String == revision && $0["status"] as? String == "pending"
                  }) else { throw MailError.reviewExpired }
            desktopSchedules.remove(at: index)
            result = ["ok": true]
        case "/api/scheduled": result = scheduled
        case "/api/schedule":
            if ProcessInfo.processInfo.arguments.contains("--stale-draft") { throw MailError.server("The draft changed after you reviewed it. Reopen it and review again.") }
            let row: [String: Any] = ["id": 1, "account": "work", "folder": "Drafts", "uid": 20,
                "send_at": body?["send_at"] as? String ?? "", "subject": "Re: A good place to pick this up",
                "recipients": "jordan@example.org", "status": "pending"]
            scheduled = [row]; result = row
        case "/api/scheduled/cancel":
            if !scheduled.isEmpty { scheduled[0]["status"] = "cancelled" }
        case _ where path.hasPrefix("/api/campaign"): result = try campaignResponse(path, q: q, body: body)
        case _ where path.hasPrefix("/api/send-proposal"): result = try sendProposalResponse(path, q: q, body: body)
        case "/api/chat/start": chatStarts += 1; revision = 0; result = ["ok": true, "chat": 1]
        case "/api/chat/events":
            if q["after"] == "0" { result = ["chat": 1, "seq": 1, "alive": true, "events": [["event": ["type": "ready"]]]] }
            else if revision == 1, ProcessInfo.processInfo.arguments.contains("--paste-photo"),
                    Date().timeIntervalSince(chatSentAt) < 3 {
                // Hold the reply so the test can see the sent photo before it scrolls away.
                result = ["chat": 1, "seq": 1, "alive": true, "events": []]
            }
            else if revision == 1 {
                revision = 2
                if ProcessInfo.processInfo.arguments.contains("--chat-rich") {
                    result = ["chat": 1, "seq": 3, "alive": true, "events": [
                        ["event": ["type": "tool_use", "id": "search-1", "name": "mcp__cxmail__search_emails", "input": ["query": "Jordan"]]],
                        ["event": ["type": "tool_result", "tool_use_id": "search-1", "text": "Two matching messages"]],
                        ["event": ["type": "tool_use", "id": "read-1", "name": "mcp__cxmail__read_email", "input": ["uid": 10]]],
                        ["event": ["type": "tool_result", "tool_use_id": "read-1", "text": "A good place to pick this up"]],
                        ["event": ["type": "tool_use", "id": "read-2", "name": "mcp__cxmail__read_email", "input": ["uid": 11]]],
                        ["event": ["type": "tool_result", "tool_use_id": "read-2", "text": "The next steps for our project"]],
                        ["event": ["type": "assistant_text", "text": "## Next steps\n\nHere’s the **short version**:\n\n- Reply to Jordan\n- Pick **Tuesday** or Thursday\n\n> Nothing is sent until you review it.\n\n```text\nTuesday works well.\n```"]],
                        ["event": ["type": "turn_done"]]]]
                } else {
                    result = ["chat": 1, "seq": 3, "alive": true, "events": [["event": ["type": "assistant_text", "text": "Jordan is asking to meet next week. Tuesday or Thursday works for them."]], ["event": ["type": "permission_request", "request_id": "permission-1", "tool_name": "compose_draft", "display_name": "Write a reply", "input": ["to": ["jordan@example.org"]], "rememberable": true, "context": ["account": "me@example.com"]]]]]
                }
            } else if revision == 3 {
                revision = 4
                result = ["chat": 1, "seq": 4, "alive": true, "events": [["event": ["type": "turn_done"]]]]
            } else { result = ["chat": 1, "seq": revision >= 4 ? 4 : revision == 2 ? 3 : 1, "alive": true, "events": []] }
        case "/api/chat/send":
            lastChatText = body?["text"] as? String ?? ""; revision = 1; chatSentAt = Date()
            lastChatImages = try validPhotos(body?["images"])
            if ProcessInfo.processInfo.arguments.contains("--paste-photo") && lastChatImages != 1 {
                throw MailError.server("Expected exactly one pasted photo with this message.")
            }
        case "/api/chat/interrupt": revision = 3
        case "/api/proposed-reply":
            guard body?["account"] is String, body?["folder"] is String, body?["uid"] is Int else {
                throw MailError.server("The proposed reply request did not name a message.")
            }
            result = ["body": "Hi Maya,\n\nThursday works for me. [Confirm the time.]"]
        case "/api/claude-thread":
            if ProcessInfo.processInfo.arguments.contains("--session-fixture") {
                guard body?["account"] as? String == "work", body?["folder"] as? String == "INBOX",
                      body?["uid"] as? Int == 10, body?["prompt"] as? String == "Summarize next steps" else {
                    throw MailError.server("The session request did not match the selected email and message.")
                }
            }
            result = ["ok": true, "threadId": "fixture-thread"]
        default: break
        }
        return try JSONSerialization.data(withJSONObject: result)
    }
}

// MARK: - Campaigns (shapes from cxmail-db campaigns.rs / remote_campaigns.rs)

extension Fixtures {
    static var campaignSenders: [String: Bool] = ProcessInfo.processInfo.arguments.contains("--campaign-setup-incomplete")
        ? ["work": false, "personal": false, "outreach": false]
        : ["work": false, "personal": false, "outreach": true]
    static var postalAddress: String? = ProcessInfo.processInfo.arguments.contains("--campaign-setup-incomplete")
        ? nil : "Bluebird Studio\n100 Example Avenue, Suite 4\nSpringfield, ST 00000"
    static var campaignApprovals = 0
    static var stagedPlans = Set<String>()
    static var appliedPlans = Set<String>()
    static let proposalVersion = String(repeating: "d", count: 64)
    static let stagedVersion = String(repeating: "e", count: 64)
    static var campaignChangedOnce = false
    static var campaignListRevision = 1
    static let stepsDigest = String(repeating: "3f", count: 32)
    static let termsDigest = String(repeating: "5e", count: 32)
    static var listDigest: String { String(format: "%064lx", 0xa1b2c3 + campaignListRevision) }
    /// Mutable status for each fictional campaign.
    static var campaigns: [String: [String: Any]] = [
        "cmp_open_house": ["name": "Spring open house invitations", "status": "draft", "needs_reapproval": false,
                           "counts": ["total_recipients": 46, "eligible": 42, "pending": 42, "excluded": 4]],
        "cmp_partners": ["name": "Partner follow-ups", "status": "sending", "needs_reapproval": false,
                         "counts": ["total_recipients": 128, "eligible": 120, "pending": 40, "active": 52, "done": 21, "replied": 7,
                                    "bounced": 1, "unsubscribed": 2, "excluded": 8, "sends_sent": 64, "sends_today_campaign": 12, "sends_today_account": 18]],
        "cmp_newsletter": ["name": "Gallery newsletter intro", "status": "paused", "pause_reason": "bounce_threshold", "needs_reapproval": false,
                           "counts": ["total_recipients": 60, "eligible": 57, "pending": 30, "active": 20, "bounced": 3, "excluded": 3, "sends_sent": 22]],
        "cmp_workshop": ["name": "Autumn workshop invites", "status": "completed", "needs_reapproval": false,
                         "counts": ["total_recipients": 95, "eligible": 90, "done": 79, "replied": 11, "excluded": 5, "sends_sent": 90]],
        // An agent's superseded draft that it stopped instead of deleting: never sent anything.
        "cmp_retired": ["name": "Open house invitations (first draft)", "status": "stopped", "needs_reapproval": false,
                        "counts": ["total_recipients": 40, "eligible": 38, "pending": 38, "excluded": 2]],
    ]
    /// One email each, few enough people to read them all: a draft, and one already approved.
    static let smallCampaigns = ["cmp_gallery", "cmp_supper"]
    static var leftOut: [String: Set<Int>] = ["cmp_gallery": [5]]
    static func addSmallCampaigns() {
        let start = CampaignFormat.startDayString(Calendar.current.date(byAdding: .day, value: 9, to: .now)!)
        campaigns["cmp_gallery"] = ["name": "Gallery night, January list", "status": "draft", "start_date": start]
        campaigns["cmp_supper"] = ["name": "Supper club, January list", "status": "approved", "start_date": start,
                                   "needs_reapproval": ProcessInfo.processInfo.arguments.contains("--added-people")]
        campaignOrder = smallCampaigns + campaignOrder
    }
    /// Its approval ran out with people still waiting. Added when its link or alert opens.
    static let expiredCampaign = "cmp_" + String(repeating: "8", count: 32)
    static var campaignOrder = ["cmp_open_house", "cmp_partners", "cmp_newsletter", "cmp_workshop", "cmp_retired"]

    static func campaignSummary(_ id: String) -> [String: Any] {
        let c = campaigns[id] ?? [:]
        let small = smallCampaigns.contains(id), waiting = 5 - (leftOut[id]?.count ?? 0)
        var counts: [String: Any] = ["total_recipients": 0, "eligible": 0, "pending": 0, "active": 0, "done": 0, "replied": 0,
            "bounced": 0, "unsubscribed": 0, "excluded": 0, "sends_sent": 0, "sends_unknown": 0, "sends_failed": 0,
            "sends_today_campaign": 0, "sends_today_account": 0, "delta_new_recipients": 0]
        counts.merge(c["counts"] as? [String: Any] ?? (small ? ["total_recipients": 6, "eligible": waiting, "pending": waiting, "excluded": 6 - waiting] : [:])) { _, new in new }
        // Every send row in any status, as the mini reports it.
        counts["sends_total"] = ["sends_sent", "sends_unknown", "sends_failed"].reduce(0) { $0 + (counts[$1] as? Int ?? 0) }
        let status = c["status"] as? String ?? "draft"
        let active = status == "approved" || status == "sending"
        let approved = status != "draft"
        let startDate = c["start_date"] as? String
        let today = CampaignFormat.startDayString(.now)
        let scheduled = active && (startDate.map { $0 > today } ?? false)
        return ["id": id, "start_date": startDate as Any? ?? NSNull(), "scheduled": scheduled,
                "show_postal_address": c["show_postal_address"] as? Bool ?? true, "name": c["name"] as? String ?? id, "account_id": "outreach", "sender_email": "outreach@try.example.com",
                "sender_is_campaign_account": campaignSenders["outreach"] ?? false, "status": status,
                "slots": ["first_name", "company"], "daily_cap": 30, "min_gap_seconds": 90, "max_gap_seconds": 180,
                "window_days": "1,2,3,4,5", "window_start_hour": 8, "window_end_hour": 18, "approval_ttl_days": 14,
                "needs_reapproval": c["needs_reapproval"] as? Bool ?? false, "reapproval_kind": addedSince(id).isEmpty ? NSNull() as Any : "delta" as Any,
                "pause_reason": c["pause_reason"] ?? NSNull(), "created_by": "agent",
                "edits_waiting": suggestedEdit && suggestionCampaigns.contains(id) ? 1 : 0,
                "created_at": "2026-11-24 15:02:11", "updated_at": "2026-11-29 09:14:40", "step_count": small ? 1 : 2, "counts": counts,
                // As the mini estimates it: never before the start day's window opens.
                "next_send_at": !active ? NSNull() as Any
                    : ISO8601DateFormatter().string(from: scheduled
                        ? Calendar.current.date(bySettingHour: 8, minute: 0, second: 0, of: CampaignFormat.startDay(startDate) ?? .now) ?? .now
                        : Date().addingTimeInterval(240)) as Any,
                "latest_approval": approved ? ["id": 1, "campaign_id": id, "steps_sha256": stepsDigest, "list_sha256": listDigest, "terms_sha256": termsDigest,
                    "account_id": "outreach", "daily_cap": 30, "min_gap_seconds": 90, "max_gap_seconds": 180, "window_days": "1,2,3,4,5",
                    "window_start_hour": 8, "window_end_hour": 18, "expires_at": ISO8601DateFormatter().string(from: Date().addingTimeInterval(c["pause_reason"] as? String == "approval_expired" ? -3_600 : 10 * 86_400)), "approver_surface": "remote",
                    "approval_kind": "full", "recipient_count": counts["eligible"] ?? 0, "created_at": "2026-11-24 16:00:00"] as [String: Any] as Any : NSNull() as Any]
    }

    static var releasedEmails = Set<Int>()
    /// Absent unless asked for, like an install that never recorded a check.
    static func emailCheck(_ names: [String], _ id: String = "") -> Any {
        if smallCampaigns.contains(id) {
            // The one with new wording waiting is the only one the check stopped.
            let held = suggestedEdit && id == "cmp_supper"
            let email: [String: Any] = ["recipient_id": 2, "email": names[1], "subject": "A quick invitation for \(campaignPeople[1].2)", "state": "held",
                                        "reasons": ["the opening is too long"], "content_sha256": String(repeating: "7", count: 64), "can_allow": true]
            return ["passed": 5 - (leftOut[id]?.count ?? 0) - (held ? 1 : 0), "held": held ? 1 : 0, "unchecked": 0, "allowed": 0,
                    "checked_at": NSNull(), "emails": held ? [email] : []] as [String: Any]
        }
        guard ProcessInfo.processInfo.arguments.contains("--email-check") else { return NSNull() }
        let reasons = [["the subject is too long"], ["it asks for more than one thing", "the opener is not about their business"]]
        let emails: [[String: Any]] = names.enumerated().map { index, name in
            let state = releasedEmails.contains(index + 1) ? "allowed" : index < 2 ? "held" : "unchecked"
            return ["recipient_id": index + 1, "email": name, "subject": "A quick invitation for the whole team",
                    "state": state, "reasons": index < 2 ? reasons[index] : [], "content_sha256": String(repeating: "7", count: 64),
                    "can_allow": state != "allowed"]
        }
        let count = { (state: String) in emails.filter { $0["state"] as? String == state }.count }
        return ["passed": 38, "held": count("held"), "unchecked": count("unchecked"), "allowed": count("allowed"),
                "checked_at": NSNull(), "emails": emails] as [String: Any]
    }

    /// One recipient's text after an edit, and whether a suggestion waits for the second person.
    static var editedEmails: [Int: [String: String]] = [:]
    static var suggestedEdit = ProcessInfo.processInfo.arguments.contains("--suggested-edit")
    static let suggestionCampaigns = ["cmp_open_house", "cmp_supper"]
    static func emailRevision(_ recipient: Int) -> String {
        String(repeating: editedEmails[recipient] == nil ? "7" : "8", count: 32) + String(repeating: suggestedEdit && recipient == 2 ? "1" : "0", count: 32)
    }

    /// As `edits::open` on the mini answers it.
    static func campaignEmail(_ id: String, _ recipient: Int) throws -> [String: Any] {
        guard campaigns[id] != nil, campaignPeople.indices.contains(recipient - 1) else { throw MailError.server("This email isn’t in the campaign any more.") }
        let person = campaignPeople[recipient - 1]
        let small = smallCampaigns.contains(id)
        let waiting = suggestedEdit && recipient == 2 && suggestionCampaigns.contains(id)
        let checked = small || ProcessInfo.processInfo.arguments.contains("--email-check")
        let address = campaignSummary(id)["show_postal_address"] as? Bool == false ? "" : "\n" + (postalAddress ?? "").replacingOccurrences(of: "\n", with: " · ")
        let parts = editedEmails[recipient] ?? ["company": person.2, "first_name": person.1,
            "opening": "We’re opening the studio for an afternoon of short demos and coffee. I thought the team at \(person.2) might enjoy it."]
        func verdict(_ text: [String: String]) -> Any {
            guard checked else { return NSNull() }
            if small { return ["state": waiting && text == parts ? "held" : "passed", "reasons": waiting && text == parts ? ["the opening is too long"] : []] as [String: Any] }
            // The same two people `emailCheck` stops, until somebody rewrites or releases them.
            if releasedEmails.contains(recipient) { return ["state": "allowed", "reasons": ["the subject is too long"]] as [String: Any] }
            let long = (text["company"] ?? "").count > 30 || recipient <= 2 && editedEmails[recipient] == nil && text == parts
            return ["state": long ? "held" : "passed", "reasons": long ? ["the subject is too long"] : []] as [String: Any]
        }
        var suggested = parts
        suggested["opening"] = "We’re opening the studio next Thursday, and the letterpress will be running."
        let suggestion: [String: Any] = ["parts": suggested, "suggested_by": "mcp", "reason": small ? suggestionReason as Any : NSNull() as Any,
                                         "created_at": "2026-12-24T18:00:00Z", "stale": false, "check": verdict(suggested)]
        let started = id != "cmp_open_house" && !small && recipient != 1
        return ["campaign_id": id, "campaign_name": campaigns[id]?["name"] as? String ?? id, "recipient_id": recipient, "email": person.0,
                "approved": campaigns[id]?["status"] as? String != "draft",
                "ending": "No thanks? Reply “unsubscribe” and you won’t hear from us again.\(address)",
                "blocked": started ? "Their first email has already gone out, so it can’t be edited." as Any : NSNull() as Any,
                "parts": ["company", "first_name", "opening"].map { ["name": $0, "value": parts[$0]!, "single_line": $0 == "company"] as [String: Any] },
                "steps": [["step_order": 1, "subject": "A quick invitation for {{company}}",
                           "body": "Hi {{first_name}},\n\n{{opening}}\n\nWould a visit next Thursday work?\n\nMorgan"],
                          ["step_order": 2, "subject": NSNull(), "body": "Hi {{first_name}}, happy to hold a spot for {{company}}."]].prefix(small ? 1 : 2).map { $0 as [String: Any] },
                "revision": emailRevision(recipient), "check": verdict(parts),
                "suggestion": waiting ? suggestion as Any : NSNull() as Any]
    }

    static let suggestionReason = "The old opening was too long, and it didn’t say when the evening starts."
    static func campaignSteps(_ id: String) -> [[String: Any]] {
        let steps: [[String: Any]] = [["id": 1, "campaign_id": id, "step_order": 1, "subject_template": "A quick invitation for {{company}}",
          "body_template": "Hi {{first_name}},\n\nWe’re opening the studio for an afternoon of short demos and coffee. I thought the team at {{company}} might enjoy it.\n\nWould a visit next Thursday work?\n\nMorgan", "delay_days": 0, "delay_seconds_override": NSNull()],
         ["id": 2, "campaign_id": id, "step_order": 2, "subject_template": NSNull(),
          "body_template": "Hi {{first_name}}, just bringing this back to the top of your inbox. Happy to hold a spot for {{company}}.", "delay_days": 3, "delay_seconds_override": NSNull()]]
        return Array(steps.prefix(smallCampaigns.contains(id) ? 1 : 2))
    }

    /// `--added-people`: an agent put two more people on the approved supper list.
    static func addedSince(_ id: String) -> Set<Int> {
        id == "cmp_supper" && campaigns[id]?["needs_reapproval"] as? Bool == true ? [4, 5] : []
    }
    static let campaignPeople: [(String, String, String)] = [
        ("avery@northwind.example", "Avery", "Northwind Studio"), ("blake@harbor.example", "Blake", "Harbor & Pine"),
        ("casey@lumen.example", "Casey", "Lumen Works"), ("devon@fieldnote.example", "Devon", "Fieldnote"),
        ("emery@quill.example", "Emery", "Quill Press"), ("frankie@orchard.example", "Frankie", "Orchard Labs"),
    ]

    static func campaignDetail(_ id: String) -> [String: Any] {
        let statuses = ["pending", "active", "replied", "done", "bounced", "excluded"]
        let recipients: [[String: Any]] = campaignPeople.enumerated().map { index, person in
            let gone = leftOut[id]?.contains(index + 1) == true
            let waiting = id == "cmp_open_house" || smallCampaigns.contains(id)
            let status = gone ? "excluded" : waiting ? (index == 5 ? "excluded" : "pending") : statuses[index]
            return ["id": index + 1, "campaign_id": id, "email": person.0, "slots": index == 2 && ProcessInfo.processInfo.arguments.contains("--somebody-unnamed") ? ["first_name": "there"] : ["first_name": person.1, "company": person.2],
                    "status": status, "exclude_reason": gone ? "removed" as Any : status == "excluded" ? "suppressed_domain" as Any : NSNull() as Any,
                    "approved_at": campaignSummary(id)["status"] as? String == "draft" || addedSince(id).contains(index + 1) ? NSNull() as Any : "2026-11-24 16:00:00" as Any,
                    "steps_sent": status == "pending" ? 0 : 1, "last_sent_at": NSNull(),
                    "reply_account_id": NSNull(), "reply_folder_name": NSNull(), "reply_message_uid": NSNull(),
                    "reply_thread_root_id": NSNull(), "created_at": "2026-11-24 15:05:00"]
        }
        var events: [[String: Any]] = [["id": 1, "campaign_id": id, "event_type": "campaign_created", "actor": "agent",
                                        "detail": ["recipient_count": 46], "created_at": "2026-11-24 15:02:11"]]
        if (campaigns[id]?["status"] as? String) != "draft" {
            events.insert(["id": 2, "campaign_id": id, "event_type": "campaign_approved", "actor": "remote", "detail": [:], "created_at": "2026-11-24 16:00:00"], at: 0)
        }
        if id == "cmp_newsletter" {
            events.insert(["id": 3, "campaign_id": id, "event_type": "campaign_paused", "actor": "runner",
                           "detail": ["reason": "bounce_threshold"], "created_at": "2026-11-28 11:40:00"], at: 0)
        }
        let edits: [[String: Any]] = !suggestedEdit || !suggestionCampaigns.contains(id) ? [] : [
            ["recipient_id": 2, "email": campaignPeople[1].0, "subject": "A quick invitation for \(campaignPeople[1].2)",
             "reason": smallCampaigns.contains(id) ? suggestionReason as Any : NSNull() as Any,
             "created_at": "2026-12-24T18:00:00Z", "stale": false, "check": NSNull()]]
        return ["summary": campaignSummary(id), "steps": campaignSteps(id), "recipients": recipients, "events": events, "edits": edits,
                "email_check": emailCheck(campaignPeople.map(\.0), id),
                "steps_sha256": stepsDigest, "list_sha256": listDigest, "terms_sha256": termsDigest]
    }

    /// A draft with prepared wording nobody has approved. Added when its approval link opens.
    static let preparedCampaign = "cmp_" + String(repeating: "a", count: 32)
    static func campaignPreview(_ id: String) -> [String: Any] {
        let summary = campaignSummary(id)
        let counts = summary["counts"] as? [String: Any] ?? [:]
        let eligible = counts["eligible"] as? Int ?? 0
        let samples: [[String: Any]] = [("first", 0), ("last", 4), ("random", 2)].map { label, index in
            let person = campaignPeople[index]
            return ["label": label, "email": person.0, "slots": ["first_name": person.1, "company": person.2], "is_delta_new": false,
                    "steps": [["step_order": 1, "delay_days": 0, "subject": "A quick invitation for \(person.2)",
                               "body_plain": "Hi \(person.1),\n\nWe’re opening the studio for an afternoon of short demos and coffee. I thought the team at \(person.2) might enjoy it.\n\nWould a visit next Thursday work?\n\nMorgan\n\n—\nReply “unsubscribe” and you won’t hear from us again.\(summary["show_postal_address"] as? Bool == false ? "" : "\nBluebird Studio · 100 Example Avenue, Suite 4 · Springfield, ST 00000")",
                               "body_html": NSNull(), "list_unsubscribe": "<mailto:outreach@try.example.com?subject=unsubscribe>", "threaded_reply": false],
                              ["step_order": 2, "delay_days": 3, "subject": "Re: A quick invitation for \(person.2)",
                               "body_plain": "Hi \(person.1), just bringing this back to the top of your inbox. Happy to hold a spot for \(person.2).",
                               "body_html": NSNull(), "list_unsubscribe": "<mailto:outreach@try.example.com?subject=unsubscribe>", "threaded_reply": true]].prefix(smallCampaigns.contains(id) ? 1 : 2).map { $0 as [String: Any] }]
        }
        var blockers: [String] = []
        if postalAddress == nil { blockers.append("A postal address is required by CAN-SPAM before any campaign can be approved.") }
        if campaignSenders["outreach"] != true {
            blockers.append("Sender account outreach@try.example.com is not marked as a campaign account in Settings → Campaigns.")
        }
        if eligible == 0 { blockers.append("No eligible recipients to send to.") }
        if id == preparedCampaign, !appliedPlans.contains(id) {
            blockers.append("Newer wording is waiting for this draft. Review that wording to approve it.")
        }
        return ["email_check": emailCheck(campaignPeople.map(\.0), id),
                "campaign_id": id, "campaign_name": summary["name"] ?? id, "status": summary["status"] ?? "draft",
                "sender_account_id": "outreach", "sender_email": "outreach@try.example.com", "sender_display_name": "Morgan at Bluebird",
                "sender_is_campaign_account": campaignSenders["outreach"] ?? false, "postal_address": postalAddress as Any? ?? NSNull(),
                "show_postal_address": summary["show_postal_address"] ?? true,
                "steps": campaignSteps(id), "samples": samples, "eligible_count": eligible, "delta_new_count": addedSince(id).count,
                "previously_approved_count": 0, "excluded_total": 4,
                "exclusions": [["reason": "suppressed_domain", "count": 2, "emails": ["frankie@orchard.example", "gray@orchard.example"]],
                               ["reason": "missing_slot:company", "count": 1, "emails": ["harper@example.net"]],
                               ["reason": "duplicate", "count": 1, "emails": ["avery@northwind.example"]]],
                "daily_cap": 30, "sends_today_account": 18, "min_gap_seconds": 90, "max_gap_seconds": 180,
                "window_days": "1,2,3,4,5", "window_start_hour": 8, "window_end_hour": 18, "approval_ttl_days": 14,
                "estimated_expiry": ISO8601DateFormatter().string(from: Date().addingTimeInterval(14 * 86_400)),
                "start_date": summary["start_date"] ?? NSNull(),
                "steps_sha256": stepsDigest, "list_sha256": listDigest, "terms_sha256": termsDigest, "needs_reapproval": summary["needs_reapproval"] ?? false,
                "reapproval_kind": summary["reapproval_kind"] ?? NSNull(), "blockers": blockers]
    }

    static func campaignResponse(_ path: String, q: [String: String], body: [String: Any]?) throws -> Any {
        let id = q["id"] ?? body?["campaign_id"] as? String ?? ""
        if ProcessInfo.processInfo.arguments.contains("--small-campaigns"), campaigns["cmp_gallery"] == nil { addSmallCampaigns() }
        func require() throws { if campaigns[id] == nil { throw MailError.server("campaign '\(id)' not found") } }
        switch path {
        case "/api/campaign-plan":
            guard body == nil, !id.hasSuffix("f") else { throw MailError.server("Refresh this plan on the Mac.") }
            let rows: [[String: Any]] = ["alex", "sam", "casey"].enumerated().map { index, name in
                ["id": index + 1, "email": "\(name)@studio.example", "variant": index == 2 ? "Tour" : "Invitation",
                 "timezone": "America/Chicago", "subject": "Open studio for \(name)", "opener": "Visit the print studio on Friday.",
                 "followup_subject": "Re: Open studio for \(name)", "followup": "Would Saturday work better?"]
            }
            let staged = stagedPlans.contains(id)
            return ["campaign_id": id, "staged": staged, "review_sha256": staged ? stagedVersion : proposalVersion,
                    "name": id.hasSuffix("a") ? "Studio weekend" : "Workshop weekend",
                    "sender_name": "Morgan", "sender_email": "hello@studio.example", "window_days": "1,2,3,4,5",
                    "window_start_hour": 8, "window_end_hour": 18, "daily_cap": 10, "delay_days": 4,
                    "start_date": "2027-01-05", "assignments": rows] as [String: Any]
        case "/api/campaign-change":
            if id == "cmp_" + String(repeating: "7", count: 32) {
                campaigns[id] = campaigns["cmp_open_house"]
                if !campaignOrder.contains(id) { campaignOrder.append(id) }
                throw MailError.noCampaignPlan
            }
            if id == expiredCampaign {
                if campaigns[id] == nil {
                    campaigns[id] = ["name": "Winter workshop invites", "status": "paused", "pause_reason": "approval_expired",
                                     "needs_reapproval": false,
                                     "counts": ["total_recipients": 80, "eligible": 76, "pending": 61, "active": 15, "excluded": 4, "sends_sent": 15]]
                    campaignOrder.append(id)
                }
                throw MailError.noCampaignPlan
            }
            if appliedPlans.contains(id) { return ["campaign_id": id, "progress": true] as [String: Any] }
            var plan = try campaignResponse("/api/campaign-plan", q: q, body: nil) as! [String: Any]
            plan["continuing"] = 2
            plan["completed"] = 19
            let samples: [[String: Any]] = ["alex", "casey"].map { name in
                ["email": "\(name)@studio.example", "label": name == "alex" ? "Invitation" : "Tour",
                 "steps": [["step_order": 1, "subject": "Open studio for \(name)", "body_plain": "Visit the print studio on Friday."],
                           ["step_order": 2, "subject": "Re: Open studio for \(name)", "body_plain": "Would Saturday work better?", "threaded_reply": true]]]
            }
            let forecast: [String: Any] = ["remaining": 8, "before_expiry": 8, "sharing": 0,
                                         "scheduled": 3, "grouped": 0, "next": "2027-01-05T13:00:00Z"]
            let preview: [String: Any] = ["campaign_id": id, "sender_email": "hello@studio.example", "sender_display_name": "Morgan",
                "review_sha256": plan["review_sha256"]!, "steps_sha256": stepsDigest, "list_sha256": listDigest, "terms_sha256": termsDigest,
                "daily_cap": 10, "status": "paused", "needs_reapproval": true, "samples": samples,
                "start_date": "2027-01-05", "window_days": "1,2,3,4,5", "window_start_hour": 8, "window_end_hour": 18,
                "blockers": ProcessInfo.processInfo.arguments.contains("--blocked-change") ? ["Postal address required"] : [],
                "forecast": forecast, "email_check": emailCheck(["alex@studio.example", "sam@studio.example"])]
            return ["campaign_id": id, "plan": plan, "preview": preview] as [String: Any]
        case "/api/campaigns/approve-changes":
            guard body?.count == 5, body?["terms_sha256"] as? String == termsDigest, body?["review_sha256"] as? String == proposalVersion,
                  body?["steps_sha256"] as? String == stepsDigest, body?["list_sha256"] as? String == listDigest,
                  !appliedPlans.contains(id), !ProcessInfo.processInfo.arguments.contains("--stale-plan")
            else { throw MailError.campaignChanged }
            appliedPlans.insert(id)
            campaignApprovals += 1
            campaigns[id] = ["name": "Studio weekend", "status": "sending", "needs_reapproval": false,
                             "counts": ["total_recipients": 24, "eligible": 24, "pending": 3, "sends_sent": 40, "replied": 1]]
            if !campaignOrder.contains(id) { campaignOrder.insert(id, at: 0) }
            if ProcessInfo.processInfo.arguments.contains("--approval-response-lost") { throw URLError(.timedOut) }
            return ["campaign_id": id, "steps_sha256": stepsDigest, "list_sha256": listDigest, "terms_sha256": termsDigest]
        case "/api/campaigns":
            return ProcessInfo.processInfo.arguments.contains("--no-campaigns") ? [[String: Any]]() : campaignOrder.map(campaignSummary)
        case "/api/campaign":
            if id == preparedCampaign, campaigns[id] == nil {
                campaigns[id] = ["name": "Studio weekend", "status": "draft", "counts": ["total_recipients": 3, "eligible": 3, "pending": 3]]
            }
            try require()
            var detail = campaignDetail(id)
            if appliedPlans.contains(id) {
                detail["performance"] = ["variants": ["Invitation": ["assigned": 2, "contacted": 1], "Tour": ["assigned": 1]],
                    "assignments": ["3": "Invitation"], "forecast": ["remaining": 8, "before_expiry": 8, "sharing": 0, "scheduled": 3, "grouped": 0]] as [String: Any]
            }
            return detail
        case "/api/campaign-preview":
            try require()
            var result = campaignPreview(id)
            if stagedPlans.contains(id) {
                result["review_sha256"] = stagedVersion
                result["sender_email"] = "hello@studio.example"
                result["sender_display_name"] = "Morgan"
                result["samples"] = [["label": "Invitation", "email": "alex@studio.example", "steps": [
                    ["step_order": 1, "subject": "Open studio for alex", "body_plain": "Visit the print studio on Friday."],
                    ["step_order": 2, "subject": "Re: Open studio for alex", "body_plain": "Would Saturday work better?"]
                ]]]
            }
            return result
        case "/api/campaigns/send-anyway":
            guard body?.count == 3, let recipient = body?["recipient_id"] as? Int,
                  body?["content_sha256"] as? String == String(repeating: "7", count: 64)
            else { throw MailError.campaignChanged }
            releasedEmails.insert(recipient)
            return ["ok": true]
        case "/api/campaign-email":
            return try campaignEmail(id, Int(q["recipient"] ?? "") ?? 0)
        case "/api/campaigns/edit-email", "/api/campaigns/discard-edit":
            let recipient = body?["recipient_id"] as? Int ?? 0
            guard body?["revision"] as? String == emailRevision(recipient) else { throw MailError.campaignChanged }
            if path.hasSuffix("/edit-email") {
                guard !ProcessInfo.processInfo.arguments.contains("--campaign-changed"),
                      let parts = body?["parts"] as? [String: String], Set(parts.keys) == ["company", "first_name", "opening"]
                else { throw MailError.campaignChanged }
                if let empty = parts.first(where: { CampaignEmail.trimmed($0.value).isEmpty }) {
                    throw MailError.server("“\(empty.key.replacingOccurrences(of: "_", with: " "))” can’t be empty.")
                }
                editedEmails[recipient] = parts.mapValues(CampaignEmail.trimmed)
            }
            if recipient == 2, suggestionCampaigns.contains(id) { suggestedEdit = false }
            return try campaignEmail(id, recipient)
        case "/api/campaigns/leave-out":
            let recipient = body?["recipient_id"] as? Int ?? 0
            guard body?.count == 3, body?["revision"] as? String == emailRevision(recipient) else { throw MailError.campaignChanged }
            leftOut[id, default: []].insert(recipient)
            if recipient == 2 { suggestedEdit = false }
            return ["ok": true]
        case "/api/campaigns/approve", "/api/campaigns/resume":
            try require()
            if ProcessInfo.processInfo.arguments.contains("--campaign-changed") && !campaignChangedOnce {
                // An agent added a recipient after the phone rendered its preview.
                campaignChangedOnce = true; campaignListRevision += 1
                throw MailError.campaignChanged
            }
            guard body?["steps_sha256"] as? String == stepsDigest, body?["list_sha256"] as? String == listDigest,
                  body?["terms_sha256"] as? String == termsDigest
            else { throw MailError.campaignChanged }
            if stagedPlans.contains(id), body?["review_sha256"] as? String != stagedVersion { throw MailError.campaignChanged }
            let resume = path.hasSuffix("/resume")
            if resume, campaigns[id]?["pause_reason"] as? String == "approval_expired" { throw MailError.campaignChanged }
            campaignApprovals += 1
            campaigns[id]?["status"] = resume ? "sending" : "approved"
            campaigns[id]?["needs_reapproval"] = false
            campaigns[id]?["pause_reason"] = nil
            return resume ? campaignDetail(id) : (campaignSummary(id)["latest_approval"] ?? [:])
        case "/api/campaigns/pause":
            try require()
            campaigns[id]?["status"] = "paused"
            campaigns[id]?["pause_reason"] = body?["reason"] as? String ?? "remote_pause"
            return campaignDetail(id)
        case "/api/campaigns/start-date":
            // The mini's rules: not once anything was sent, never a past day.
            try require()
            let sent = (campaignSummary(id)["counts"] as? [String: Any])?["sends_total"] as? Int ?? 0
            if sent > 0 {
                throw MailError.server("this campaign has already started sending (\(sent) sends); pause it instead of changing its start date")
            }
            if let day = body?["start_date"] as? String {
                guard day >= CampaignFormat.startDayString(.now) else { throw MailError.server("start_date \(day) is in the past") }
                campaigns[id]?["start_date"] = day
            } else {
                campaigns[id]?["start_date"] = nil
            }
            return campaignDetail(id)
        case "/api/campaigns/mailing-address":
            try require()
            if ProcessInfo.processInfo.arguments.contains("--mailing-address-fails") { throw URLError(.timedOut) }
            guard let show = body?["show"] as? Bool else { throw MailError.server("show must be true or false") }
            campaigns[id]?["show_postal_address"] = show
            return campaignDetail(id)
        case "/api/campaigns/stop":
            try require()
            campaigns[id]?["status"] = "stopped"
            return campaignDetail(id)
        case "/api/campaigns/delete":
            // The mini's rule: no send rows, and not mid-send. Same wording as cxmail-db.
            try require()
            let summary = campaignSummary(id)
            let sent = (summary["counts"] as? [String: Any])?["sends_total"] as? Int ?? 0
            if sent > 0 {
                throw MailError.server("This campaign has already sent \(sent) email\(sent == 1 ? "" : "s"); stop it instead so its history is kept.")
            }
            if summary["status"] as? String == "sending" {
                throw MailError.server("This campaign is sending right now; pause or stop it before deleting it.")
            }
            campaigns[id] = nil
            campaignOrder.removeAll { $0 == id }
            return ["deleted": summary, "ok": true]
        case "/api/campaign-settings":
            let emails = ["work": ("me@example.com", "Chris"), "personal": ("personal@example.com", "Chris"), "outreach": ("outreach@try.example.com", "Morgan at Bluebird")]
            return ["postal_address": postalAddress as Any? ?? NSNull(),
                    "accounts": ["work", "personal", "outreach"].map { ["id": $0, "email": emails[$0]!.0, "display_name": emails[$0]!.1, "campaign_sender": campaignSenders[$0] ?? false] }]
        case "/api/campaign-settings/sender":
            let account = body?["account_id"] as? String ?? ""
            let enabled = body?["enabled"] as? Bool ?? false
            guard campaignSenders[account] != nil else { throw MailError.server("account '\(account)' not found") }
            if ProcessInfo.processInfo.arguments.contains("--campaign-sender-fails") { throw URLError(.timedOut) }
            campaignSenders[account] = enabled
            var paused = 0
            if !enabled && account == "outreach" {
                for key in campaignOrder where ["approved", "sending"].contains(campaigns[key]?["status"] as? String ?? "") {
                    campaigns[key]?["status"] = "paused"; campaigns[key]?["pause_reason"] = "sender_disabled"; paused += 1
                }
            }
            let email = ["work": "me@example.com", "personal": "personal@example.com", "outreach": "outreach@try.example.com"][account] ?? ""
            return ["account_id": account, "email": email, "campaign_sender": enabled, "paused_campaigns": paused, "ok": true]
        case "/api/campaign-settings/postal-address":
            let trimmed = (body?["address"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            postalAddress = trimmed.isEmpty ? nil : trimmed
            return ["postal_address": postalAddress as Any? ?? NSNull(), "ok": true]
        default:
            throw MailError.server("not found")
        }
    }
}
#endif
