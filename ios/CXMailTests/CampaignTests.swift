import UserNotifications
import XCTest
@testable import CXMail

/// JSON copied from the Rust structs' serde output (snake_case), including the
/// nulls the mini really sends, so decoding never breaks on live data.
@MainActor
final class CampaignTests: XCTestCase {
    static let summaryJSON = """
    {"id":"c-1","name":"Open house","account_id":"acct-1","sender_email":"outreach@try.example.com",
     "sender_is_campaign_account":true,"status":"paused","slots":["first_name"],"daily_cap":30,
     "min_gap_seconds":90,"max_gap_seconds":180,"window_days":"1,2,3,4,5","window_start_hour":8,
     "window_end_hour":18,"approval_ttl_days":14,"needs_reapproval":false,"reapproval_kind":null,
     "pause_reason":"bounce_threshold","created_by":"agent","created_at":"2026-11-29 10:00:00",
     "updated_at":"2026-11-29 10:05:00","step_count":2,
     "counts":{"total_recipients":10,"eligible":8,"pending":3,"active":2,"done":1,"replied":1,"bounced":3,
               "unsubscribed":0,"excluded":2,"sends_sent":6,"sends_unknown":1,"sends_failed":0,
               "sends_today_campaign":2,"sends_today_account":4,"delta_new_recipients":0},
     "next_send_at":null,
     "latest_approval":{"id":3,"campaign_id":"c-1","steps_sha256":"\(String(repeating: "a", count: 64))",
       "list_sha256":"\(String(repeating: "b", count: 64))","account_id":"acct-1","daily_cap":30,
       "min_gap_seconds":90,"max_gap_seconds":180,"window_days":"1,2,3,4,5","window_start_hour":8,
       "window_end_hour":18,"expires_at":"2099-12-13 10:00:00","approver_surface":"remote",
       "approval_kind":"full","recipient_count":8,"created_at":"2026-11-29 10:00:00"}}
    """

    func decode<T: Decodable>(_ type: T.Type, _ json: String) throws -> T {
        try APIClient.decoder.decode(T.self, from: Data(json.utf8))
    }

    func testSummaryDecodesRustShapeAndStopRuleNeedsAttention() throws {
        let list = try decode([CampaignSummary].self, "[\(Self.summaryJSON)]")
        let c = try XCTUnwrap(list.first)
        XCTAssertEqual(c.tally.sendsSent, 6)
        XCTAssertEqual(c.tally.sendsUnknown, 1)
        XCTAssertEqual(c.latestApproval?.stepsSha256, String(repeating: "a", count: 64))
        XCTAssertTrue(c.pausedByStopRule)
        XCTAssertTrue(c.needsAttention)
        XCTAssertEqual(c.section, .paused)
        XCTAssertEqual(c.reviewMode, .resume)
        XCTAssertEqual(c.windowText.hasPrefix("Weekdays"), true)
    }

    func testEmailCheckDecodesAndSaysWhatWontSend() throws {
        let digest = String(repeating: "7", count: 64)
        let json = """
        {"summary":\(Self.summaryJSON),"steps":[],"recipients":[],"events":[],"email_check":
          {"passed":74,"held":1,"unchecked":1,"allowed":1,"checked_at":"2026-12-24T12:10:00+00:00","emails":[
            {"recipient_id":7,"email":"alex@studio.example","subject":"Open day","state":"held",
             "reasons":["the subject is too long","it asks for two things"],"content_sha256":"\(digest)","can_allow":true},
            {"recipient_id":8,"email":"sam@studio.example","subject":"","state":"unchecked","reasons":[],"content_sha256":"","can_allow":false},
            {"recipient_id":9,"email":"pat@studio.example","subject":"Open day","state":"allowed","reasons":["no proof"],"content_sha256":"\(digest)","can_allow":false}]}}
        """
        let check = try XCTUnwrap(decode(CampaignDetail.self, json).emailCheck)
        XCTAssertEqual(check.counts, "74 passed · 1 held · 1 not checked yet · 1 sending anyway")
        XCTAssertEqual(check.explanation, "Held emails don’t send. Emails not checked yet wait for the next check.")
        XCTAssertEqual(check.emails.map(\.why), ["The subject is too long; it asks for two things", "Not checked yet",
                                                 "You chose to send this anyway. No proof"])
        XCTAssertEqual(check.emails[0].contentSha256, digest)
        XCTAssertNil(try decode(CampaignDetail.self, #"{"summary":\#(Self.summaryJSON),"email_check":null}"#).emailCheck)
    }

    func testSendAnywayRefusesAnEmailItCannotName() async throws {
        let store = CampaignsStore(api: APIClient(baseURL: nil, fixture: true))
        var email = CampaignEmailCheck.Email(recipientId: 1, email: "alex@studio.example", subject: "Open day",
            state: "unchecked", contentSha256: "", reasons: [], canAllow: true)
        do { try await store.sendAnyway("cmp_partners", email); XCTFail("No fingerprint, no release") } catch {}
        email.contentSha256 = String(repeating: "7", count: 64); email.canAllow = false
        do { try await store.sendAnyway("cmp_partners", email); XCTFail("Prepared wording nobody checked") } catch {}
        XCTAssertFalse(Fixtures.releasedEmails.contains(1))
        email.canAllow = true
        try await store.sendAnyway("cmp_partners", email)
        XCTAssertTrue(Fixtures.releasedEmails.contains(1))
        Fixtures.releasedEmails = []
    }

    private static let words = String(repeating: "7", count: 64)
    private func editor(_ rest: String = #""check":null,"suggestion":null"#, blocked: String = "null") throws -> CampaignEmail {
        try decode(CampaignEmail.self, """
        {"campaign_id":"cmp_open_house","campaign_name":"Open house","recipient_id":7,"email":"alex@studio.example","approved":true,
         "blocked":\(blocked),"parts":[{"name":"first_name","value":"Alex","single_line":true},{"name":"gift_url","value":"A visit?","single_line":false}],
         "steps":[{"step_order":1,"subject":"Hello {{first_name}}","body":"Hi {{ first_name }},\\n\\n{{gift_url}}"},
                  {"step_order":2,"subject":null,"body":"Still: {{gift_url}} {{other}}"}],
         "revision":"\(Self.words)",\(rest)}
        """)
    }

    func testOneEmailReadsAsItWillSend() throws {
        let email = try editor()
        XCTAssertEqual(email.values, ["first_name": "Alex", "gift_url": "A visit?"], "Part names keep their underscores")
        XCTAssertEqual(email.rendered(email.values).map(\.subject), ["Hello Alex", "Re: Hello Alex"])
        // Typed text is never read as another placeholder, and spaces around it are no change.
        let typed = ["first_name": "Alex", "gift_url": " $0 {{first_name}} "]
        XCTAssertEqual(email.rendered(typed).map(\.body), ["Hi Alex,\n\n$0 {{first_name}}", "Still: $0 {{first_name}} {{other}}"])
        XCTAssertTrue(email.differs(typed))
        XCTAssertFalse(email.differs(["first_name": "Alex\n", "gift_url": " A visit? "]))
        XCTAssertEqual(["first_name", "gift_url"].map(email.label), ["First name", "Gift link"])
        var replied = email
        replied.steps[0].subject = "RE: {{first_name}}"
        XCTAssertEqual(replied.rendered(email.values).map(\.subject), ["RE: Alex", "RE: Alex"], "One Re: is enough")
        var whole = email
        whole.steps = [.init(stepOrder: 1, subject: "{{subject}}", body: "{{opener}}"), .init(stepOrder: 2, subject: nil, body: "{{followup}}")]
        XCTAssertEqual(["subject", "opener", "followup"].map(whole.label), ["Subject", "First email", "Follow-up"])
    }

    func testCheckSentencesSayWhatWillHappen() {
        let says = { (state: String, reasons: [String]) in CampaignWordsCheck(state: state, reasons: reasons).sentence }
        XCTAssertEqual(says("passed", []), "Passed the email check.")
        XCTAssertEqual(says("held", ["it is long", "it asks twice"]), "Held by the email check, so it won’t send. It is long; it asks twice.")
        XCTAssertEqual(says("unchecked", []), "Not checked yet. It won’t send until it is.")
        XCTAssertEqual(says("allowed", ["it is long"]), "You chose to send this anyway. It is long.")
        XCTAssertEqual(["passed", "allowed", "held", "unchecked", "newer"].map { CampaignWordsCheck(state: $0, reasons: []).stops },
                       [false, false, true, true, true])
    }

    func testAnEditIsBoundToTheWordsAndSuggestionOnScreen() async throws {
        let store = CampaignsStore(api: APIClient(baseURL: nil, fixture: true))
        defer { Fixtures.editedEmails = [:]; Fixtures.suggestedEdit = false }
        Fixtures.suggestedEdit = true
        let shown = try await store.openEmail(.init(campaignID: "cmp_open_house", recipientID: 2))
        let suggestion = try XCTUnwrap(shown.suggestion)
        // Opened before the suggestion arrived, or before the words changed.
        var old = shown; old.revision = String(repeating: "7", count: 32) + String(repeating: "0", count: 32)
        do { _ = try await store.saveEmail(old, parts: shown.values); XCTFail("The suggestion wasn’t on screen") } catch MailError.campaignChanged {}
        do { try await store.discardEdit(old); XCTFail("Nor for a discard") } catch MailError.campaignChanged {}
        old = shown; old.blocked = "Their first email has already gone out."
        do { _ = try await store.saveEmail(old, parts: suggestion.parts); XCTFail("Nothing to save") } catch {}
        XCTAssertTrue(Fixtures.editedEmails.isEmpty)
        let saved = try await store.saveEmail(shown, parts: suggestion.parts)
        XCTAssertEqual(saved.values, suggestion.parts)
        XCTAssertNil(saved.suggestion)
        XCTAssertEqual(store.emailsChanged, 1)
        XCTAssertFalse(store.mutating)
    }

    func testSuggestedEditsNeedAttention() throws {
        var c = try decode(CampaignSummary.self, #"{"id":"c-4","name":"Running","status":"sending","edits_waiting":1,"counts":{}}"#)
        XCTAssertTrue(c.needsAttention)
        XCTAssertFalse(c.needsApproval, "The campaign itself is still approved")
        XCTAssertEqual(c.section, .review)
        c.editsWaiting = nil
        XCTAssertFalse(c.needsAttention)
        let detail = try decode(CampaignDetail.self, """
        {"summary":\(Self.summaryJSON),"edits":[{"recipient_id":7,"email":"alex@studio.example","subject":"","created_at":"x","stale":true,"check":null}]}
        """)
        XCTAssertEqual(detail.edits?.first?.stale, true)
    }

    func testMinimalSummaryNeverFailsDecoding() throws {
        let c = try decode(CampaignSummary.self, #"{"id":"c-2","name":"Bare","status":"draft","counts":{}}"#)
        XCTAssertEqual(c.tally.eligible, 0)
        XCTAssertFalse(c.needsAttention, "A draft with no eligible recipients has nothing to approve yet")
        XCTAssertEqual(c.section, .drafts)
        XCTAssertEqual(c.reviewMode, .approve)
    }

    func testAttentionMatchesPWARule() throws {
        var c = try decode(CampaignSummary.self, Self.summaryJSON)
        c.status = "draft"; c.pauseReason = nil
        XCTAssertTrue(c.needsApproval, "Draft with steps and eligible recipients needs approval")
        c.status = "sending"; c.needsReapproval = true
        XCTAssertTrue(c.needsAttention); XCTAssertEqual(c.reviewMode, .approve, "Changed campaigns re-approve, never resume")
        c.needsReapproval = false
        XCTAssertFalse(c.needsAttention); XCTAssertNil(c.reviewMode)
        c.status = "paused"; c.pauseReason = "remote_pause"
        XCTAssertFalse(c.needsAttention, "A manual pause is not a stop rule")
        c.pauseReason = "approval_expired"
        XCTAssertTrue(c.pausedByStopRule)
        c.status = "stopped"; XCTAssertEqual(c.section, .stopped)
        c.status = "completed"; XCTAssertEqual(c.section, .completed)
    }

    /// Stopped and Completed are different outcomes; a stop that never sent says so.
    func testStoppedNeverSentIsLabelledAndDeletable() throws {
        var c = try decode(CampaignSummary.self, #"{"id":"c-3","name":"Old draft","status":"stopped","counts":{"sends_total":0}}"#)
        XCTAssertEqual(c.section, .stopped)
        XCTAssertEqual(c.badge.title, "Stopped · never sent")
        XCTAssertTrue(c.neverSent); XCTAssertTrue(c.canDelete)
        XCTAssertFalse(c.needsAttention, "Badges and attention are unchanged by the new label")
        c.counts?.sendsTotal = 2
        XCTAssertEqual(c.badge.title, "Stopped")
        XCTAssertFalse(c.canDelete, "Anything that sent keeps its history")
        c.counts?.sendsTotal = 0; c.status = "sending"
        XCTAssertFalse(c.canDelete, "Never while sending")
        c.status = "approved"
        XCTAssertTrue(c.canDelete, "A person may delete an approved campaign before its first send")
        // A mini too old to report sends_total: no guesses.
        let old = try decode(CampaignSummary.self, #"{"id":"c-4","name":"Old","status":"stopped","counts":{"sends_sent":0}}"#)
        XCTAssertNil(old.tally.sendsTotal)
        XCTAssertFalse(old.neverSent); XCTAssertFalse(old.canDelete)
        XCTAssertEqual(old.badge.title, "Stopped")
        XCTAssertEqual(CampaignSection.allCases.map(\.title), ["Needs review", "Active", "Paused", "Drafts", "Stopped", "Completed"])
    }

    func testDeleteRoutesMatchTheirCampaign() {
        XCTAssertEqual(CampaignRoute.campaign("a").campaignID, "a")
        XCTAssertEqual(CampaignRoute.email("a", 3).campaignID, "a")
        XCTAssertNil(CampaignRoute.settings.campaignID)
    }

    func testDetailDecodesStepsRecipientsAndEvents() throws {
        let json = """
        {"summary":\(Self.summaryJSON),
         "steps":[{"id":1,"campaign_id":"c-1","step_order":1,"subject_template":"Hi {{first_name}}","body_template":"Body","delay_days":0,"delay_seconds_override":null},
                  {"id":2,"campaign_id":"c-1","step_order":2,"subject_template":null,"body_template":"Bump","delay_days":3,"delay_seconds_override":null}],
         "recipients":[{"id":7,"campaign_id":"c-1","email":"a@example.org","slots":{"first_name":"Avery"},"status":"excluded",
                        "exclude_reason":"missing_slot:company","approved_at":null,"steps_sent":0,"last_sent_at":null,
                        "reply_account_id":null,"reply_folder_name":null,"reply_message_uid":null,"reply_thread_root_id":null,
                        "created_at":"2026-11-29 10:00:00"}],
         "events":[{"id":9,"campaign_id":"c-1","event_type":"campaign_paused","actor":"runner","detail":{"reason":"bounce_threshold"},"created_at":"2026-11-29 11:00:00"}],
         "steps_sha256":"\(String(repeating: "a", count: 64))","list_sha256":"\(String(repeating: "b", count: 64))"}
        """
        let d = try decode(CampaignDetail.self, json)
        XCTAssertNil(d.performance, "Older servers omit campaign outcomes")
        XCTAssertEqual(d.steps?.count, 2)
        XCTAssertNil(d.steps?[1].subjectTemplate)
        XCTAssertEqual(d.recipients?.first?.slots?["first_name"], "Avery")
        XCTAssertEqual(CampaignFormat.exclusion(d.recipients?.first?.excludeReason ?? ""), "Missing company")
        XCTAssertEqual(CampaignFormat.event(d.events?.first?.eventType ?? ""), "Paused")
        XCTAssertNotNil(CampaignFormat.date(d.events?.first?.createdAt), "SQLite datetime('now') must parse")
    }

    func testCampaignOutcomesAndRenewalForecast() throws {
        let json = """
        {"summary":\(Self.summaryJSON),"performance":{
          "variants":{"A":{"assigned":6,"contacted":4,"interested":1},"B":{"assigned":4}},
          "health":"7d domain DMARC","forecast":{"remaining":10,"before_expiry":4,
          "finish":null,"sharing":1,"scheduled":6,"grouped":6}}}
        """
        let detail = try decode(CampaignDetail.self, json)
        let p = try XCTUnwrap(detail.performance)
        XCTAssertEqual(p.variants["A"]?["interested"], 1)
        XCTAssertEqual(p.health, "7d domain DMARC")
        XCTAssertTrue(p.forecast.report.contains("4 of 10 sends"))
        XCTAssertTrue(p.forecast.report.contains("Further approval needed"))
        XCTAssertTrue(p.forecast.report.contains("undetermined"))
    }

    func testPreviewDecodesAndRequiresBothFingerprints() throws {
        let json = """
        {"campaign_id":"c-1","campaign_name":"Open house","status":"draft","sender_account_id":"acct-1",
         "sender_email":"outreach@try.example.com","sender_display_name":null,"sender_is_campaign_account":true,
         "postal_address":"1 Example Way","steps":[],
         "samples":[{"label":"first","email":"a@example.org","slots":{},"is_delta_new":false,
                     "steps":[{"step_order":1,"delay_days":0,"subject":"Hi","body_plain":"Hello","body_html":null,
                               "list_unsubscribe":"<mailto:x@example.org>","threaded_reply":false}]}],
         "eligible_count":8,"delta_new_count":0,"previously_approved_count":0,"excluded_total":2,
         "exclusions":[{"reason":"duplicate","count":2,"emails":["b@example.org","b@example.org"]}],
         "daily_cap":30,"sends_today_account":0,"min_gap_seconds":90,"max_gap_seconds":180,"window_days":"1,2,3,4,5",
         "window_start_hour":8,"window_end_hour":18,"approval_ttl_days":14,"estimated_expiry":"2026-12-13T10:00:00.123+00:00",
         "steps_sha256":"\(String(repeating: "a", count: 64))","list_sha256":"\(String(repeating: "b", count: 64))",
         "terms_sha256":"\(String(repeating: "c", count: 64))","needs_reapproval":false,"reapproval_kind":null,"blockers":[]}
        """
        var p = try decode(CampaignPreview.self, json)
        XCTAssertEqual(p.samples?.first?.steps?.first?.bodyPlain, "Hello")
        XCTAssertEqual(p.exclusions?.first?.count, 2)
        XCTAssertNotNil(CampaignFormat.date(p.estimatedExpiry), "RFC 3339 with fractional seconds must parse")
        XCTAssertNotNil(p.fingerprints)
        let whole = p
        p.listSha256 = "short"
        XCTAssertNil(p.fingerprints, "Never approve without every full digest")
        p = whole; p.termsSha256 = nil
        XCTAssertNil(p.fingerprints, "A mini that can't say which schedule it showed can't be approved")
    }

    /// A mini from before the switch doesn't send it, and always prints the address.
    func testMailingAddressReadsAsShownUnlessHidden() throws {
        XCTAssertTrue(try decode(CampaignSummary.self, Self.summaryJSON).showsAddress)
        let hidden = Self.summaryJSON.replacingOccurrences(of: #""name":"Open house""#, with: #""name":"Open house","show_postal_address":false"#)
        XCTAssertFalse(try decode(CampaignSummary.self, hidden).showsAddress)
        XCTAssertEqual(CampaignFormat.event("mailing_address_hidden"), "Mailing address hidden")
    }

    func testSettingsAndMutationResultsDecode() throws {
        let s = try decode(CampaignSettings.self, #"{"postal_address":null,"accounts":[{"id":"a","email":"a@example.com","display_name":null,"campaign_sender":true}]}"#)
        XCTAssertEqual(s.statusLine, "1 sending account · postal address missing")
        XCTAssertFalse(s.complete)
        let change = try decode(CampaignSenderChange.self, #"{"account_id":"a","email":"a@example.com","campaign_sender":false,"paused_campaigns":2,"ok":true}"#)
        XCTAssertEqual(change.pausedCampaigns, 2)
        let address = try decode(CampaignPostalAddress.self, #"{"postal_address":"1 Example Way","ok":true}"#)
        XCTAssertEqual(address.postalAddress, "1 Example Way")
    }

    func testStandardCampaignDestinations() throws {
        var row = try decode(CampaignSummary.self, Self.summaryJSON)
        func path() throws -> [CampaignRoute] { try CampaignRoute.standardPath(id: row.id, in: [row]) }
        XCTAssertEqual(try path(), [.campaign(row.id)])
        row.status = "draft"
        XCTAssertEqual(try path(), [.campaign(row.id)])
        for status in ["approved", "sending", "completed", "stopped"] {
            row.status = status
            XCTAssertEqual(try path(), [.campaign(row.id)])
        }
        row.status = "paused"
        row.pauseReason = "experiment_review"
        XCTAssertThrowsError(try path())
        XCTAssertThrowsError(try CampaignRoute.standardPath(id: "missing", in: [row]))
    }

    /// The mini refuses to resume these, so offering Resume would be a dead end.
    func testLapsedApprovalAsksForApprovalNotResume() throws {
        var row = try decode(CampaignSummary.self, Self.summaryJSON)
        for reason in ["approval_expired", "fingerprint_mismatch"] {
            row.pauseReason = reason
            XCTAssertEqual(row.reviewMode, .approve, reason)
            XCTAssertEqual(try CampaignRoute.standardPath(id: row.id, in: [row]), [.campaign(row.id)])
        }
        // Paused by hand, and the approval ran out while it waited.
        row.pauseReason = "remote_pause"
        XCTAssertEqual(row.reviewMode, .resume)
        row.latestApproval?.expiresAt = "2026-12-01T13:00:00+00:00"
        XCTAssertEqual(row.reviewMode, .approve)
        row.status = "sending"
        XCTAssertNil(row.reviewMode, "Only a paused campaign has lapsed")
        // Paused as a draft: the mini has no approval to resume.
        row.status = "paused"; row.latestApproval = nil
        XCTAssertEqual(row.reviewMode, .approve)
    }

    func testOnlyATapOnACampaignAlertOpensIt() {
        let id = "cmp_" + String(repeating: "a", count: 32), tap = UNNotificationDefaultActionIdentifier
        XCTAssertEqual(PushNotifications.campaignAction(identifier: tap, userInfo: ["campaign_id": id]), .openCampaign(id))
        XCTAssertNil(PushNotifications.campaignAction(identifier: UNNotificationDismissActionIdentifier, userInfo: ["campaign_id": id]))
        for bad in ["", "cmp_1", id + "\n", id + "/plan", id.uppercased()] {
            XCTAssertNil(PushNotifications.campaignAction(identifier: tap, userInfo: ["campaign_id": bad]), bad)
        }
        XCTAssertNil(PushNotifications.campaignAction(identifier: tap,
            userInfo: ["campaign_id": id, "account": "a", "folder": "INBOX", "uid": 1]), "An email alert opens its email")
    }

    func testDeepLinksAreStrict() {
        XCTAssertEqual(CampaignRoute.path(from: URL(string: "cxmail://campaigns")!), [])
        XCTAssertEqual(CampaignRoute.path(from: URL(string: "cxmail://campaigns/settings")!), [.settings])
        XCTAssertEqual(CampaignRoute.path(from: URL(string: "cxmail://campaigns/c-1/approve")!), [.campaign("c-1")])
        XCTAssertNil(CampaignRoute.path(from: URL(string: "cxmail://campaigns/c-1/launch")!))
        XCTAssertNil(CampaignRoute.path(from: URL(string: "cxmail://campaigns/a%20b")!))
        XCTAssertNil(CampaignRoute.path(from: URL(string: "https://campaigns/c-1")!))
    }

    func testFormatting() {
        XCTAssertEqual(CampaignFormat.gap(min: 90, max: 180), "90 s–3 min")
        XCTAssertTrue(CampaignFormat.window(days: "6,7", start: nil, end: nil) == "Weekends")
        XCTAssertTrue(CampaignFormat.window(days: "1,3", start: nil, end: nil) == "Mon, Wed")
        XCTAssertEqual(CampaignFormat.pauseReason("sender_disabled"), "Sending account switched off")
    }

    func testFingerprintMismatchIsTypedAndNeverRetried() async throws {
        let config = URLSessionConfiguration.ephemeral; config.protocolClasses = [FailingProtocol.self]
        let api = APIClient(baseURL: URL(string: "https://mini.example.ts.net"), session: URLSession(configuration: config))
        let store = CampaignsStore(api: api)
        FailingProtocol.calls = 0; FailingProtocol.responseCode = 409
        FailingProtocol.responseBody = #"{"error":"fingerprint_mismatch: campaign changed","code":"fingerprint_mismatch"}"#
        defer { FailingProtocol.responseCode = 502; FailingProtocol.responseBody = #"{"error":"The mini is unavailable"}"# }
        let preview = CampaignPreview(campaignId: "c-1", stepsSha256: String(repeating: "a", count: 64), listSha256: String(repeating: "b", count: 64), termsSha256: String(repeating: "c", count: 64))
        do { try await store.review(preview, mode: .approve); XCTFail("Must fail") }
        catch MailError.campaignChanged { } catch { XCTFail("Expected campaignChanged, got \(error)") }
        XCTAssertEqual(FailingProtocol.calls, 1, "Approval must never retry itself")
        XCTAssertGreaterThan(APIClient.timeout(for: "/api/campaigns/approve"), 120, "Outlast the helper's 120s")
    }

    func testSenderSwitchRollsBackOnFailure() async throws {
        let config = URLSessionConfiguration.ephemeral; config.protocolClasses = [FailingProtocol.self]
        let api = APIClient(baseURL: URL(string: "https://mini.example.ts.net"), session: URLSession(configuration: config))
        let store = CampaignsStore(api: api)
        let account = CampaignSenderAccount(id: "a", email: "a@example.com", displayName: nil, campaignSender: false)
        store.settings = CampaignSettings(postalAddress: nil, accounts: [account])
        FailingProtocol.calls = 0
        do { try await store.setSender(account, enabled: true); XCTFail("Must fail") } catch { }
        XCTAssertEqual(store.settings?.accounts?.first?.campaignSender, false, "A failed switch rolls back")
        XCTAssertTrue(store.pendingSenders.isEmpty)
        XCTAssertEqual(FailingProtocol.calls, 1)
    }

    func testFixtureApprovalRequiresCurrentFingerprints() async throws {
        let store = CampaignsStore(api: APIClient(baseURL: URL(string: "https://mini.example.ts.net"), fixture: true))
        var preview = try await store.preview("cmp_open_house")
        XCTAssertEqual(preview.samples?.count, 3)
        XCTAssertTrue(preview.blockers?.isEmpty ?? false)
        let shown = preview
        preview.listSha256 = String(repeating: "0", count: 64)
        do { try await store.review(preview, mode: .approve); XCTFail("Stale fingerprints must be refused") }
        catch MailError.campaignChanged { }
        // Only the schedule, the sender or where it stands moved.
        preview = shown; preview.termsSha256 = String(repeating: "0", count: 64)
        for mode in [CampaignReviewMode.approve, .resume] {
            do { try await store.review(preview, mode: mode); XCTFail("A schedule nobody saw must be refused") }
            catch MailError.campaignChanged { }
        }
    }

    // MARK: What the campaign screen says

    private static let now = Date(timeIntervalSince1970: 1_798_300_000) // December 26, 2026
    private func small(_ status: String, _ rest: String = "", pending: Int = 4, steps: Int = 1, counts: String = "", start: String? = "2027-01-05") throws -> CampaignSummary {
        let day = start.map { #""start_date":"\#($0)","# } ?? ""
        return try decode(CampaignSummary.self, """
        {"id":"c-1","name":"Gallery","status":"\(status)",\(day)\(rest)"daily_cap":30,"window_start_hour":8,"step_count":\(steps),
         "counts":{"eligible":\(pending),"pending":\(pending)\(counts)}}
        """)
    }
    private func detail(_ summary: CampaignSummary, _ rest: String = "") throws -> CampaignDetail {
        var made = try decode(CampaignDetail.self, """
        {"summary":\(Self.summaryJSON),
         "steps":[{"step_order":1,"subject_template":"For {{company}}","body_template":"Hi"}],
         "recipients":[
          {"id":1,"email":"a@one.example","slots":{"company":"Acme"},"status":"pending"},
          {"id":2,"email":"b@one.example","slots":{"company":"Acme"},"status":"pending"},
          {"id":3,"email":"c@two.example","slots":{"greeting_name":"there"},"status":"pending"},
          {"id":4,"email":"d@two.example","slots":{"greeting_name":"Dee"},"status":"pending"},
          {"id":5,"email":"e@out.example","slots":{"company":"Gone"},"status":"excluded","exclude_reason":"removed"},
          {"id":6,"email":"f@bad.example","slots":{"company":"Bad"},"status":"excluded","exclude_reason":"suppressed_domain"}]\(rest)}
        """)
        made.summary = summary
        return made
    }

    func testTheCardSaysWhatGoesOutAndWhen() throws {
        /// Everybody still pending, the first few with an edit waiting.
        func known(_ c: CampaignSummary) throws -> CampaignDetail {
            let people = (0..<c.tally.pending).map { #"{"id":\#($0),"email":"p\#($0)@one.example","status":"pending"}"# }
            let edits = (0..<c.suggestedEdits).map { #"{"recipient_id":\#($0),"email":"p\#($0)@one.example","subject":"","created_at":"x","stale":false,"check":null}"# }
            var made = try decode(CampaignDetail.self, """
            {"summary":\(Self.summaryJSON),"steps":[],"recipients":[\(people.joined(separator: ","))],
             "edits":[\(edits.joined(separator: ","))]}
            """)
            made.summary = c
            return made
        }
        func card(_ c: CampaignSummary, _ d: CampaignDetail? = nil, needs: Bool = false) throws -> CampaignHeadline {
            try c.headline(d ?? known(c), needsYou: needs, now: Self.now)
        }
        let day = CampaignFormat.longDay(try XCTUnwrap(CampaignFormat.startDay("2027-01-05")))
        var c = try card(small("approved"))
        XCTAssertEqual([c.state, c.big, c.note], ["Approved", "4 emails go out \(day)", "Starting at \(CampaignFormat.hour(8)). Nothing needs you."])
        c = try card(small("approved", pending: 1))
        XCTAssertEqual(c.big, "1 email goes out \(day)")
        c = try card(small("approved", pending: 90, steps: 2))
        XCTAssertEqual(c.big, "Emails to 90 people start \(day)", "More than one day's worth only starts then")
        c = try card(small("approved", #""edits_waiting":1,"#), needs: true)
        XCTAssertEqual([c.big, c.note], ["3 emails go out \(day)", "Starting at \(CampaignFormat.hour(8)). 1 more is on hold."])
        c = try card(small("approved", #""edits_waiting":1,"#, pending: 1), needs: true)
        XCTAssertEqual([c.big, c.note], ["Nothing can go out yet", "1 email is on hold."])
        c = try card(small("draft"))
        XCTAssertEqual([c.state, c.big], ["Waiting for your approval", "4 emails would start \(day)"])
        XCTAssertEqual(try card(small("draft", start: nil)).big, "4 emails would start as soon as you approve")
        XCTAssertEqual(try card(small("draft", start: "2026-12-01")).big, "4 emails would start as soon as you approve", "A day already gone holds nothing back")
        XCTAssertEqual(try card(small("draft", pending: 0)).big, "Not ready to approve")
        // January 9 is a Saturday, and this one sends on weekdays.
        let monday = CampaignFormat.longDay(try XCTUnwrap(CampaignFormat.startDay("2027-01-11")))
        let weekend = try small("approved", #""window_days":"1,2,3,4,5","scheduled":true,"#, start: "2027-01-09")
        XCTAssertEqual(try card(weekend).big, "4 emails go out \(monday)")
        XCTAssertTrue(weekend.badge.title.hasSuffix("11"), weekend.badge.title)
        XCTAssertEqual(try small("approved", #""window_days":"6,7","#, start: "2027-01-09").firstSendDay, CampaignFormat.startDay("2027-01-09"))
        XCTAssertEqual(try small("approved", #""window_days":"","#, start: "2027-01-09").firstSendDay, CampaignFormat.startDay("2027-01-09"))
        let checked = try detail(small("draft"), #","email_check":{"passed":3,"held":1,"unchecked":0,"allowed":0,"emails":[{"recipient_id":1,"email":"a@one.example","subject":"x","state":"held","content_sha256":"","reasons":[],"can_allow":true}]}"#)
        XCTAssertEqual(try card(checked.summary, checked).note, "3 passed the email check. 1 won’t send yet.")
        XCTAssertEqual(try card(checked.summary, checked).big, "3 emails would start \(day)", "The held one would not")
        XCTAssertEqual(try card(small("draft", #""edits_waiting":1,"#, pending: 1)).big, "Nothing would go out yet")
        // Somebody chose to send it anyway. That isn't passing.
        let allowed = try detail(small("draft"), #","email_check":{"passed":3,"held":0,"unchecked":0,"allowed":1,"emails":[{"recipient_id":1,"email":"a@one.example","subject":"x","state":"allowed","content_sha256":"","reasons":[],"can_allow":false}]}"#)
        XCTAssertEqual(try card(allowed.summary, allowed).note, "3 passed the email check. 1 goes out anyway.")
        XCTAssertEqual(allowed.onHold, 0)
        // Their first email is at the mail server, so nobody is stuck and nothing is recorded as sent.
        c = try card(small("sending", pending: 0, counts: #","sends_total":1"#))
        XCTAssertEqual([c.state, c.big], ["Sending", "The first email is going out now"])
        c = try card(small("approved", counts: #","sends_total":2,"sends_failed":1,"sends_unknown":1"#))
        XCTAssertEqual(c.state, "Approved", "Those are over")
        XCTAssertEqual(try card(small("approved", pending: 0)).big, "Nobody is waiting for a first email")
        // The check may hold every one of them, and that isn't known until the rest loads.
        func early(_ c: CampaignSummary) -> [String] { let h = c.headline(nil, needsYou: false, now: Self.now); return [h.big, h.note] }
        XCTAssertEqual(early(try small("draft")), ["4 emails are waiting for you", ""])
        XCTAssertEqual(early(try small("draft", pending: 1)), ["1 email is waiting for you", ""])
        XCTAssertEqual(early(try small("approved")), ["Set to start \(day)", "Starting at \(CampaignFormat.hour(8))."])
        let due = #""next_send_at":"2026-12-29T15:00:00Z","#
        XCTAssertEqual(early(try small("approved", due, start: nil)), ["Ready to go", ""])
        XCTAssertEqual(early(try small("sending", due, counts: #","sends_sent":2"#)), ["2 sent", "4 people still to email."])
        XCTAssertEqual(try card(small("sending", due, counts: #","sends_sent":2"#), known(small("sending"))).note, "4 people still to email.")
        XCTAssertTrue(try card(small("sending", due, counts: #","sends_sent":2"#)).note.hasPrefix("Next one around"))
    }

    func testTheCardSaysWhyNothingGoesOut() throws {
        func card(_ status: String, _ rest: String = "", counts: String = "") throws -> CampaignHeadline {
            try small(status, rest, counts: counts).headline(nil, needsYou: false, now: Self.now)
        }
        XCTAssertEqual(try card("paused", #""pause_reason":"approval_expired","#).state, "Your approval ran out")
        XCTAssertEqual(try card("paused", #""pause_reason":"fingerprint_mismatch","#).big, "It changed after you approved it")
        XCTAssertEqual(try card("approved", #""needs_reapproval":true,"reapproval_kind":"delta","#).big, "New people were added")
        let bounced = try card("paused", #""pause_reason":"bounce_threshold","#, counts: #","bounced":3,"sends_sent":22"#)
        XCTAssertEqual([bounced.big, bounced.note], ["Too many emails bounced", "3 of 22 came back. 4 people still to email."])
        XCTAssertEqual(try card("paused", #""pause_reason":"remote_pause","#).note, "4 people still to email.")
        XCTAssertEqual(try card("completed", counts: #","sends_sent":90,"replied":1"#).big, "90 sent, 1 reply")
        XCTAssertEqual(try card("stopped", counts: #","sends_total":0"#).big, "Stopped before anything went out")
    }

    func testRowsNameThePersonAndWhoIsLeftOut() throws {
        let d = try detail(small("draft"))
        let rows = d.rows()
        XCTAssertEqual(rows.map(\.name), ["Acme", "Acme", "c@two.example", "Dee", "Gone"], "“there” is nobody's name")
        XCTAssertEqual(rows.map(\.line).prefix(2), ["a@one.example", "b@one.example"], "Two people at one place show their address")
        XCTAssertEqual(rows.map(\.leftOut), [false, false, false, false, true])
        XCTAssertEqual(d.rows(except: [1, 2]).map(\.id), [3, 4, 5])
        XCTAssertEqual(d.skipped.map(\.reason), ["suppressed_domain"], "Left out by a person is not a skip")
        var assigned = d; assigned.subjects = ["4": "Written for Dee"]
        XCTAssertEqual(assigned.rows().first { $0.id == 4 }?.line, "Written for Dee")
    }

    func testNewPeopleAreMarkedAndComeFirst() throws {
        var d = try detail(small("approved", #""needs_reapproval":true,"reapproval_kind":"delta","#))
        for i in 0..<3 { d.recipients?[i].approvedAt = "2026-12-20 10:00:00" }
        XCTAssertEqual(d.newPeople.map(\.id), [4], "Nobody left out or skipped counts as new")
        XCTAssertEqual(d.rows().map(\.id), [4, 1, 2, 3, 5])
        XCTAssertEqual(d.rows().map(\.status), ["New", nil, nil, nil, nil])
        d.summary.reapprovalKind = "full"
        XCTAssertTrue(d.newPeople.isEmpty, "Everything needs approving, so nobody stands out")
    }

    func testOnlyAPreviewOfTheListedEmailsCanBeApproved() throws {
        let a = String(repeating: "a", count: 64), b = String(repeating: "b", count: 64)
        var d = try detail(small("draft"))
        d.stepsSha256 = a; d.listSha256 = b; d.termsSha256 = a
        let preview = CampaignPreview(campaignId: "c-1", stepsSha256: a, listSha256: b, termsSha256: a)
        XCTAssertTrue(preview.covers(d))
        XCTAssertFalse(preview.covers(nil))
        XCTAssertFalse(CampaignPreview(campaignId: "c-2", stepsSha256: a, listSha256: b, termsSha256: a).covers(d))
        XCTAssertFalse(CampaignPreview(campaignId: "c-1", stepsSha256: a, listSha256: a, termsSha256: a).covers(d))
        XCTAssertFalse(CampaignPreview(campaignId: "c-1", stepsSha256: a, listSha256: b, termsSha256: b).covers(d), "Another schedule")
        d.stepsSha256 = b
        XCTAssertFalse(preview.covers(d), "The words changed since")
        d.stepsSha256 = nil; d.listSha256 = nil; d.termsSha256 = nil
        XCTAssertFalse(CampaignPreview(campaignId: "c-1").covers(d), "Missing codes are not a match")
    }

    func testWhatNeedsYouAsksOncePerPerson() throws {
        let d = try detail(small("approved"), #"""
        ,"edits":[{"recipient_id":2,"email":"b@one.example","subject":"","created_at":"x","reason":"It was too long.","stale":false,"check":null},
                  {"recipient_id":3,"email":"c@two.example","subject":"","created_at":"y","stale":true,"check":null}],
         "email_check":{"passed":2,"held":2,"unchecked":0,"allowed":0,"emails":[
          {"recipient_id":2,"email":"b@one.example","subject":"","state":"held","content_sha256":"","reasons":["it is long"],"can_allow":true},
          {"recipient_id":4,"email":"d@two.example","subject":"","state":"held","content_sha256":"","reasons":["it is long"],"can_allow":true}]}
        """#)
        let needs = d.needs { _ in false }
        XCTAssertEqual(needs.map(\.id), [2, 3, 4])
        XCTAssertEqual(needs.map(\.kind), [.suggestion, .stale, .held])
        XCTAssertEqual(needs[0].why, "It was too long.")
        XCTAssertEqual(needs[2].why, "Held by the email check. It is long.")
        XCTAssertEqual(d.onHold, 3)
        XCTAssertEqual(d.needs { $0.recipientId == 2 }[0].kind, .turnedDown)
        var over = d; over.summary.status = "stopped"
        XCTAssertTrue(over.needs { _ in false }.isEmpty, "Nothing to decide once it is over")
    }

    func testOnlyNewWordsAreMarked() {
        let marks = CampaignWords.marked("We open next Thursday.\n\nCome by", since: "We open soon.\n\nCome by")
        XCTAssertEqual(marks.map(\.text).joined(), "We open next Thursday.\n\nCome by", "Nothing is lost")
        XCTAssertEqual(marks.filter(\.isNew).map(\.text), ["next Thursday."])
        XCTAssertTrue(CampaignWords.marked("Same words", since: "Same words").allSatisfy { !$0.isNew })
        XCTAssertTrue(CampaignWords.marked("", since: "Old").isEmpty)
    }

    func testThePhoneRemembersWhatWasReadAndTurnedDown() throws {
        let defaults = try XCTUnwrap(UserDefaults(suiteName: "campaign-memory-tests"))
        defaults.removePersistentDomain(forName: "campaign-memory-tests")
        defer { defaults.removePersistentDomain(forName: "campaign-memory-tests") }
        let memory = CampaignMemory(defaults: defaults)
        var row = try XCTUnwrap(try detail(small("draft")).recipients?.first)
        memory.markRead(CampaignMemory.key("c-1", row))
        memory.turnDown("c-1", 2, "monday")
        let later = CampaignMemory(defaults: defaults)
        XCTAssertTrue(later.read.contains(CampaignMemory.key("c-1", row)))
        XCTAssertTrue(later.hasTurnedDown("c-1", 2, "monday"))
        XCTAssertFalse(later.hasTurnedDown("c-1", 2, "tuesday"), "New wording is a new question")
        row.slots?["company"] = "Acme Two"
        XCTAssertFalse(later.read.contains(CampaignMemory.key("c-1", row)), "Changed since, so unread again")
    }

    func testLeavingSomeoneOutIsBoundToWhatWasOnScreen() async throws {
        let store = CampaignsStore(api: APIClient(baseURL: nil, fixture: true))
        Fixtures.addSmallCampaigns()
        Fixtures.suggestedEdit = true
        defer {
            Fixtures.suggestedEdit = false; Fixtures.leftOut = ["cmp_gallery": [5]]
            Fixtures.smallCampaigns.forEach { Fixtures.campaigns[$0] = nil }
            Fixtures.campaignOrder.removeAll { Fixtures.smallCampaigns.contains($0) }
        }
        let shown = try await store.openEmail(.init(campaignID: "cmp_supper", recipientID: 2))
        XCTAssertEqual(shown.suggestion?.reason, Fixtures.suggestionReason)
        XCTAssertTrue(shown.ending?.contains("Bluebird") == true)
        var old = shown; old.revision = String(repeating: "9", count: 64)
        do { try await store.leaveOut(old); XCTFail("It changed since") } catch MailError.campaignChanged {}
        XCTAssertNil(Fixtures.leftOut["cmp_supper"])
        try await store.leaveOut(shown)
        XCTAssertEqual(Fixtures.leftOut["cmp_supper"], [2])
        XCTAssertEqual(store.details["cmp_supper"]?.rows().filter(\.leftOut).map(\.id), [2])
    }
}
