import XCTest
import UserNotifications
import UIKit
@testable import CXMail

final class FailingProtocol: URLProtocol {
    static var calls = 0
    static var responseCode = 502
    static var responseBody = #"{"error":"The mini is unavailable"}"#
    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func startLoading() {
        Self.calls += 1
        let response = HTTPURLResponse(url: request.url!, statusCode: Self.responseCode, httpVersion: nil, headerFields: ["Content-Type": "application/json"])!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(Self.responseBody.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }
    override func stopLoading() { }
}

final class ImageDocumentProtocol: URLProtocol {
    static var permission: String?
    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func startLoading() {
        let headers = Self.permission.map { ["X-CXMail-Images-Allowed": $0] } ?? [:]
        let response = HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: nil, headerFields: headers)!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data("<p>Fictional message</p>".utf8))
        client?.urlProtocolDidFinishLoading(self)
    }
    override func stopLoading() {}
}

final class PushUpdateProtocol: URLProtocol {
    static let lock = NSLock()
    static var registration: PushUpdateProtocol?
    static var started: XCTestExpectation?
    static var serverEnabled = false
    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func startLoading() {
        if request.url?.path == "/api/notifications/device" {
            Self.lock.lock(); Self.registration = self; let started = Self.started; Self.lock.unlock()
            started?.fulfill()
        } else {
            Self.lock.lock(); Self.serverEnabled = false; Self.lock.unlock()
            complete()
        }
    }
    override func stopLoading() {}
    func complete() {
        let response = HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: nil, headerFields: ["Content-Type":"application/json"])!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(#"{"configured":true,"trusted_senders":[]}"#.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }
    static func releaseRegistration() {
        lock.lock(); let current = registration; registration = nil
        if current != nil { serverEnabled = true }; lock.unlock()
        current?.complete()
    }
}

@MainActor
final class CXMailTests: XCTestCase {
    func api() -> APIClient { APIClient(baseURL: URL(string: "https://mini.example.ts.net:18706"), fixture: true) }
    func cache() -> MailCache { MailCache(directory: FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)) }
    let linkID = "0278e6ec-4dd4-4661-bd7e-b1cf34edb637"
    func testOpenInSessionOnlyFollowsT3ThreadAndRexLinks() {
        func url(_ json: String) -> URL? { MailStore.sessionURL(from: Data(json.utf8)) }
        XCTAssertEqual(url(#"{"url":"rex://","harness":"herdr"}"#)?.absoluteString, "rex://")
        XCTAssertNil(url(#"{"url":"rex://settings/server"}"#))
        XCTAssertNil(url(#"{"url":"moshi://anything"}"#))
        XCTAssertTrue(MailStore.isHerdrSession(Data(#"{"harness":"herdr"}"#.utf8)))
        XCTAssertFalse(MailStore.isHerdrSession(Data(#"{"harness":"t3"}"#.utf8)))
        XCTAssertEqual(url(#"{"url":"https://app.t3.codes/threads/env-1/mcp:t-1"}"#)?.absoluteString,
                       "https://app.t3.codes/threads/env-1/mcp:t-1")
        XCTAssertNil(url(#"{"url":"https://evil.example/threads/env-1/t-1"}"#))
        XCTAssertNil(url(#"{"url":"http://app.t3.codes/threads/env-1/t-1"}"#))
        XCTAssertNil(url(#"{"url":"https://app.t3.codes/settings"}"#))
        XCTAssertEqual(MailStore.cxCodeURL(for: URL(string: "https://app.t3.codes/threads/env-1/mcp:t-1?prompt=a%20b")!)?.absoluteString,
                       "cxcode://threads/env-1/mcp:t-1?prompt=a%20b")
        XCTAssertNil(MailStore.cxCodeURL(for: URL(string: "rex://")!))
        XCTAssertNil(url(#"{"ok":true}"#))
    }

    func testNotificationOptOutWinsOverLateRegistration() async throws {
        let name = "cxmail-push-test-" + UUID().uuidString
        let defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name); PushUpdateProtocol.releaseRegistration() }
        defaults.set(true, forKey: "pushEnabled")
        let config = URLSessionConfiguration.ephemeral; config.protocolClasses = [PushUpdateProtocol.self]
        let api = APIClient(baseURL: URL(string: "https://fixture.example.ts.net"), session: URLSession(configuration: config))
        let push = PushNotifications(api: api, defaults: defaults)
        let started = expectation(description: "Registration waiting on mini")
        PushUpdateProtocol.lock.lock(); PushUpdateProtocol.started = started; PushUpdateProtocol.serverEnabled = false; PushUpdateProtocol.lock.unlock()
        let registering = Task { await push.registered(Data(repeating: 0xab, count: 32)) }
        await fulfillment(of: [started], timeout: 5)
        let disabling = Task { await push.disable() }
        for _ in 0..<20 { if !push.enabled { break }; await Task.yield() }
        XCTAssertFalse(push.enabled)
        PushUpdateProtocol.releaseRegistration()
        await registering.value; await disabling.value
        XCTAssertFalse(PushUpdateProtocol.serverEnabled, "Late registration must not re-enable delivery after opt-out")
        XCTAssertEqual(push.status, "Notifications are off")
    }

    func testNotificationTapIsNavigationOnlyAndRequiresExactReference() {
        XCTAssertEqual(PushNotifications.messageReference(["account":"work", "folder":"INBOX", "uid":12]),
                       MessageRef(account:"work", folder:"INBOX", uid:12))
        for info: [AnyHashable: Any] in [["url":"https://evil.example"], ["account":"work","folder":"INBOX","uid":0],
                                       ["account":"","folder":"INBOX","uid":1], ["account":"work","folder":"INBOX","uid":"12"]] {
            XCTAssertNil(PushNotifications.messageReference(info))
        }
    }

    func testSessionNotificationActionRequiresMatchingCategoryAndOptIn() {
        let ref = MessageRef(account: "work", folder: "INBOX", uid: 12)
        let category = PushNotifications.mailCategory
        let custom = PushNotifications.openSessionIdentifier
        XCTAssertEqual(PushNotifications.action(identifier: custom, category: category, ref: ref,
                                                sessionActionEnabled: true), .openSession(ref))
        XCTAssertNil(PushNotifications.action(identifier: custom, category: category, ref: ref,
                                              sessionActionEnabled: false))
        XCTAssertNil(PushNotifications.action(identifier: custom, category: "", ref: ref,
                                              sessionActionEnabled: true))
        XCTAssertNil(PushNotifications.action(identifier: UNNotificationDismissActionIdentifier, category: category,
                                              ref: ref, sessionActionEnabled: true))
        XCTAssertEqual(PushNotifications.action(identifier: UNNotificationDefaultActionIdentifier, category: category,
                                                ref: ref, sessionActionEnabled: true), .read(ref))
    }

    func testReplyActionsAreAlwaysOfferedAndRouteOnlyForMailAlerts() {
        let ref = MessageRef(account: "work", folder: "INBOX", uid: 12)
        let category = PushNotifications.mailCategory
        XCTAssertEqual(PushNotifications.mailActions(sessionAction: false).map(\.title), ["Reply", "Proposed Reply"])
        XCTAssertEqual(PushNotifications.mailActions(sessionAction: true).map(\.title),
                       ["Reply", "Proposed Reply", "Open in Session"])
        XCTAssertTrue(PushNotifications.mailActions(sessionAction: true).allSatisfy {
            $0.options.contains(.foreground) && $0.options.contains(.authenticationRequired) })
        // Reply actions do not depend on the Open in Session opt-in.
        XCTAssertEqual(PushNotifications.action(identifier: PushNotifications.replyIdentifier, category: category,
                                                ref: ref, sessionActionEnabled: false), .reply(ref))
        XCTAssertEqual(PushNotifications.action(identifier: PushNotifications.proposedReplyIdentifier, category: category,
                                                ref: ref, sessionActionEnabled: false), .proposedReply(ref))
        XCTAssertNil(PushNotifications.action(identifier: PushNotifications.replyIdentifier, category: "",
                                              ref: ref, sessionActionEnabled: true))
        XCTAssertNil(PushNotifications.action(identifier: PushNotifications.proposedReplyIdentifier, category: "other",
                                              ref: ref, sessionActionEnabled: true))
    }

    func testProposedReplyCallsUseTheHelperTimeout() {
        XCTAssertEqual(APIClient.timeout(for: "/api/proposed-reply"), 150)
    }

    func testDraftLinksAcceptOnlyExactTrustedNavigation() {
        XCTAssertEqual(DraftLink.parse(URL(string: "cxmail://draft/\(linkID)")!), linkID)
        XCTAssertEqual(DraftLink.parse(URL(string: "https://links.example.com/draft/\(linkID)")!, host: "links.example.com"), linkID)
        for url in ["https://evil.example/draft/\(linkID)", "http://links.example.com/draft/\(linkID)",
                    "https://links.example.com:443/draft/\(linkID)", "https://user@links.example.com/draft/\(linkID)",
                    "cxmail://draft/\(linkID)?server=https://evil.example", "cxmail://draft/\(linkID)#send",
                    "cxmail://draft/\(linkID)/", "cxmail://draft/abc", "cxmail://draft/\(linkID.uppercased())",
                    "cxmail://draft/\(linkID)/1", "cxmail://draft/%30\(linkID.dropFirst())"] {
            XCTAssertNil(DraftLink.parse(URL(string: url)!, host: "links.example.com"), url)
        }
    }
    func testDraftLinkResolvesCurrentRevisionAndOnlyOpensReview() async {
        Fixtures.draftLinkUID = 21
        defer { Fixtures.draftLinkUID = 20 }
        let store = MailStore(api: api(), cache: cache())
        let beforeSent = Fixtures.sent
        store.receiveDraftLink(URL(string: "cxmail://draft/\(linkID)")!)
        await store.resolvePendingDraftLink()
        XCTAssertEqual(store.review, MessageRef(account: "work", folder: "Drafts", uid: 21))
        XCTAssertNil(store.pendingDraftLink)
        XCTAssertEqual(Fixtures.sent, beforeSent)
    }
    /// A tapped link may sync mail in on the mini. Revision checks, which also
    /// run just before a send, must stay a plain lookup.
    func testOnlyATappedLinkAsksTheMiniToFetch() async throws {
        let store = MailStore(api: api(), cache: cache())
        store.receiveDraftLink(URL(string: "cxmail://draft/\(linkID)")!)
        await store.resolvePendingDraftLink()
        XCTAssertEqual(Fixtures.lastLinkQuery, ["id": linkID, "fetch": "1"])
        store.receiveMessageLink(try XCTUnwrap(MessageLink.parse(messageURL)))
        await store.resolvePendingMessageLink()
        XCTAssertEqual(Fixtures.lastLinkQuery["fetch"], "1")
        XCTAssertEqual(Fixtures.lastLinkQuery["kind"], "message")
        // The mini gives up after about 28 seconds; the phone has to wait longer.
        XCTAssertGreaterThan(APIClient.timeout(for: "/api/draft-link"), 40)
        XCTAssertGreaterThan(APIClient.timeout(for: "/api/message-link"), 40)
    }
    func testCopyIDPutsTheMinisLineOnTheClipboard() async {
        let store = MailStore(api: api(), cache: cache())
        let ref = MessageRef(account: "work", folder: "INBOX", uid: 10)
        await store.copyID(of: ref)
        XCTAssertEqual(UIPasteboard.general.string, "cx-7k3qf2a · Jordan Lee: “A good place to pick this up”")
        XCTAssertEqual(store.copiedID, "cx-7k3qf2a"); XCTAssertNil(store.mutationFeedback)
        // No ID: the clipboard keeps what it had, and the reason shows.
        Fixtures.emailIDUnavailable = true
        defer { Fixtures.emailIDUnavailable = false }
        UIPasteboard.general.string = "mine"
        await store.copyID(of: ref)
        XCTAssertEqual(UIPasteboard.general.string, "mine")
        XCTAssertNil(store.copiedID); XCTAssertEqual(store.mutationFeedback?.contains("has no ID"), true)
    }
    func testReceivingTheSameLinkStartsAFreshResolutionRequest() {
        let store = MailStore(api: api(), cache: cache())
        let url = URL(string: "cxmail://draft/\(linkID)")!
        store.receiveDraftLink(url)
        let request = store.draftLinkRequest
        store.receiveDraftLink(url)
        XCTAssertEqual(store.draftLinkRequest, request + 1)
        XCTAssertEqual(store.pendingDraftLink, linkID)
    }
    func testDraftLinkOfflineRetainsLinkAndRecoveryForRetry() async {
        let store = MailStore(api: api(), cache: cache())
        Fixtures.draftLinkUnavailable = true
        defer { Fixtures.draftLinkUnavailable = false }
        store.receiveDraftLink(URL(string: "cxmail://draft/\(linkID)")!)
        await store.resolvePendingDraftLink()
        XCTAssertEqual(store.pendingDraftLink, linkID); XCTAssertNotNil(store.draftLinkError)
        XCTAssertNil(store.review)
        Fixtures.draftLinkUnavailable = false
        await store.resolvePendingDraftLink()
        XCTAssertEqual(store.review?.uid, 20)
    }
    func testSlowDraftLinkCannotReplaceNewerSelectionOrDismissal() async throws {
        Fixtures.draftLinkDelay = .milliseconds(100)
        defer { Fixtures.draftLinkDelay = .zero }
        let store = MailStore(api: api(), cache: cache())
        store.receiveDraftLink(URL(string: "cxmail://draft/\(linkID)")!)
        let work = Task { await store.resolvePendingDraftLink() }
        try await Task.sleep(for: .milliseconds(20))
        store.selected = .init(account: "work", folder: "INBOX", uid: 10)
        await work.value
        XCTAssertNil(store.review); XCTAssertEqual(store.selected?.uid, 10)
        let retry = Task { await store.resolvePendingDraftLink() }
        try await Task.sleep(for: .milliseconds(20)); store.dismissDraftLink()
        await retry.value
        XCTAssertNil(store.review); XCTAssertNil(store.pendingDraftLink)
    }
    func testDraftLinkKeepsAnOpenComposerOnThisIPhoneAndOpensTheLinkedDraft() async throws {
        let store = MailStore(api: api(), cache: cache())
        store.newDraft()
        store.composer?.subject = "Half written"; store.composer?.body = "Keep me"
        let written = try XCTUnwrap(store.composer)
        store.receiveDraftLink(URL(string: "cxmail://draft/\(linkID)")!)
        await store.resolvePendingDraftLink()
        XCTAssertNil(store.composer)
        XCTAssertEqual(store.localDrafts.first { $0.id == written.id }?.body, "Keep me")
        XCTAssertEqual(store.review?.uid, 20); XCTAssertNil(store.pendingDraftLink)
    }
    func testDraftLinkDropsAnEmptyComposerWithoutShelvingIt() async {
        let store = MailStore(api: api(), cache: cache())
        store.newDraft()
        let empty = store.composer
        store.receiveDraftLink(URL(string: "cxmail://draft/\(linkID)")!)
        await store.resolvePendingDraftLink()
        XCTAssertNil(store.composer)
        XCTAssertFalse(store.localDrafts.contains { $0.id == empty?.id })
        XCTAssertEqual(store.review?.uid, 20)
    }
    func testOfflineDraftLinkLeavesTheOpenComposerAlone() async {
        let store = MailStore(api: api(), cache: cache())
        Fixtures.draftLinkUnavailable = true
        defer { Fixtures.draftLinkUnavailable = false }
        store.newDraft()
        store.composer?.body = "Still writing"
        let original = store.composer
        store.receiveDraftLink(URL(string: "cxmail://draft/\(linkID)")!)
        await store.resolvePendingDraftLink()
        XCTAssertEqual(store.composer?.id, original?.id)
        XCTAssertEqual(store.pendingDraftLink, linkID); XCTAssertNil(store.review)
    }
    private let messageURL = URL(string: "cxmail://message/plan%2Bnotes%2F1%40mail.example.org?account=me%2Btag%40example.com&folder=%5BGmail%5D%2FAll%20Mail&uid=5")!
    func testMessageLinkParsesTheMacsFormAndRejectsEverythingElse() throws {
        let link = try XCTUnwrap(MessageLink.parse(messageURL))
        XCTAssertEqual(link, MessageLink(kind: .message, messageID: "plan+notes/1@mail.example.org",
                                         account: "me+tag@example.com", folder: "[Gmail]/All Mail", uid: 5))
        XCTAssertEqual(link.query.map(\.name), ["kind", "id", "account", "folder", "uid"])
        XCTAssertEqual(MessageLink.parse(URL(string: "cxmail://thread/x%40y.example")!),
                       MessageLink(kind: .thread, messageID: "x@y.example"))
        for uid in ["0", "99999999999", "12x"] {
            XCTAssertEqual(MessageLink.parse(URL(string: "cxmail://message/x%40y?uid=\(uid)")!), MessageLink(kind: .message, messageID: "x@y"))
        }
        for bad in ["cxmail://message/", "cxmail://message/no-at-sign", "cxmail://message/a%40b/extra", "cxmail://messages/a%40b",
                    "cxmail://message/12/\(String(repeating: "a", count: 64))", "cxmail://message/a%40b%0D%0Ax",
                    "cxmail://message/\(String(repeating: "a", count: 1000))%40b", "https://message/a%40b",
                    "cxmail://user@message/a%40b", "cxmail://draft/\(linkID)", "cxmail://inbox"] {
            XCTAssertNil(MessageLink.parse(try XCTUnwrap(URL(string: bad), bad)), bad)
        }
    }
    func testAPlusInALinkReachesTheMiniAsAPlus() throws {
        let link = try XCTUnwrap(MessageLink.parse(messageURL))
        let url = try XCTUnwrap(api().request("/api/message-link", query: link.query).url)
        let sent = try XCTUnwrap(URLComponents(url: url, resolvingAgainstBaseURL: false))
        let raw = try XCTUnwrap(sent.percentEncodedQuery)
        XCTAssertFalse(raw.contains("+"), raw)
        XCTAssertTrue(raw.contains("id=plan%2Bnotes"), raw); XCTAssertTrue(raw.contains("account=me%2Btag"), raw)
        XCTAssertEqual(sent.queryItems, link.query)
    }
    func testMessageLinkKeepsAnOpenComposerOnThisIPhoneAndOpensTheEmail() async throws {
        let store = MailStore(api: api(), cache: cache())
        store.newDraft()
        store.composer?.subject = "Half written"; store.composer?.body = "Keep me"
        let written = try XCTUnwrap(store.composer)
        store.receiveMessageLink(try XCTUnwrap(MessageLink.parse(messageURL)))
        await store.resolvePendingMessageLink()
        XCTAssertNil(store.composer)
        XCTAssertEqual(store.localDrafts.first { $0.id == written.id }?.body, "Keep me")
        XCTAssertEqual(store.linkedMessage, MessageRef(account: "work", folder: "INBOX", uid: 10))
        XCTAssertNil(store.pendingMessageLink); XCTAssertNil(store.review)
    }
    func testOfflineMessageLinkLeavesTheOpenComposerAloneAndCanBeRetried() async throws {
        let store = MailStore(api: api(), cache: cache())
        Fixtures.messageLinkUnavailable = true
        defer { Fixtures.messageLinkUnavailable = false }
        store.newDraft(); store.composer?.body = "Still writing"
        let original = store.composer
        store.receiveMessageLink(try XCTUnwrap(MessageLink.parse(messageURL)))
        await store.resolvePendingMessageLink()
        XCTAssertEqual(store.composer?.id, original?.id)
        XCTAssertNotNil(store.messageLinkError); XCTAssertNil(store.linkedMessage)
        Fixtures.messageLinkUnavailable = false
        await store.resolvePendingMessageLink()
        XCTAssertEqual(store.linkedMessage?.uid, 10); XCTAssertNil(store.pendingMessageLink)
    }
    func testTheLatestLinkWinsBetweenAnEmailAndADraft() async throws {
        let store = MailStore(api: api(), cache: cache())
        let link = try XCTUnwrap(MessageLink.parse(messageURL))
        store.receiveMessageLink(link)
        store.receiveDraftLink(URL(string: "cxmail://draft/\(linkID)")!)
        XCTAssertNil(store.pendingMessageLink); XCTAssertEqual(store.pendingDraftLink, linkID)
        store.receiveMessageLink(link)
        XCTAssertNil(store.pendingDraftLink); XCTAssertEqual(store.pendingMessageLink, link)
    }
    func testDraftLinkReplacesOpenChatAndAnotherReview() async {
        let store = MailStore(api: api(), cache: cache())
        store.review = MessageRef(account: "work", folder: "Drafts", uid: 99)
        store.receiveDraftLink(URL(string: "cxmail://draft/\(linkID)")!)
        await store.resolvePendingDraftLink()
        XCTAssertEqual(store.review?.uid, 20)
        store.review = nil; store.clearLinkedReview()
        store.chatPresented = true
        store.receiveDraftLink(URL(string: "cxmail://draft/\(linkID)")!)
        await store.resolvePendingDraftLink()
        XCTAssertFalse(store.chatPresented); XCTAssertEqual(store.review?.uid, 20)
    }
    func testRepeatedLinkForTheOpenDraftIsIgnoredAndSendingLeavesNoBanner() async {
        let store = MailStore(api: api(), cache: cache())
        let url = URL(string: "cxmail://draft/\(linkID)")!
        store.receiveDraftLink(url)
        await store.resolvePendingDraftLink()
        XCTAssertEqual(store.review?.uid, 20)
        let request = store.draftLinkRequest
        store.receiveDraftLink(url)
        XCTAssertEqual(store.draftLinkRequest, request); XCTAssertNil(store.pendingDraftLink)
        // A link already waiting for this draft is stale once its review closes (here: sent).
        store.pendingDraftLink = linkID; store.draftLinkError = "stale"
        store.review = nil; store.clearLinkedReview()
        XCTAssertNil(store.pendingDraftLink); XCTAssertNil(store.draftLinkError)
    }
    func testMailActionUndoRestoresTheRowWithoutMutatingTheFixture() async throws {
        let store = MailStore(api: api(), cache: cache())
        await store.load()
        let row = try XCTUnwrap(store.rows.first)
        let staged = await store.action("archive", row)
        XCTAssertTrue(staged)
        XCTAssertFalse(store.visibleRows.contains { $0.ref == row.ref })
        XCTAssertTrue(store.snapshot.lists[store.listKey]?.contains { $0.ref == row.ref } ?? false)
        store.undoMailActions()
        XCTAssertTrue(store.visibleRows.contains { $0.ref == row.ref })
        await store.load()
        XCTAssertTrue(store.rows.contains { $0.ref == row.ref })
    }

    func testNeedsFeedbackRoundTripAndIsolation() async throws {
        Fixtures.needsMark = nil
        Fixtures.needsRule = "suggested"
        defer { Fixtures.needsMark = nil; Fixtures.needsRule = "suggested" }
        let store = MailStore(api: api(), cache: cache())
        await store.load()
        let inbox = store.snapshot.lists[store.listKey]
        let key = store.listKey
        store.tab = .needsYou
        await store.load()
        let request = try XCTUnwrap(store.rows.first)
        let waiting = try XCTUnwrap(store.rows.last)
        XCTAssertEqual(request.needsMembers?.count, 2)
        XCTAssertEqual(request.needsReason, "Direct question")
        await store.markNeeds(waiting, as: .notImportant)
        XCTAssertNil(Fixtures.needsMark)
        for kind in [NeedsMark.notImportant, .falsePositive] {
            await store.markNeeds(request, as: kind)
            XCTAssertEqual(store.rows.map(\.needsLane), [.waiting])
            XCTAssertEqual(inbox, store.snapshot.lists[key])
            let history: NeedsHistory = try await store.api.get("/api/needs-you/history")
            XCTAssertEqual(history.marks.first?.kind, kind)
            let undo = try XCTUnwrap(store.needsUndo)
            try await store.restoreNeeds(undo.id)
            XCTAssertEqual(store.rows.first?.id, request.id)
            XCTAssertNil(store.needsUndo)
            let pattern = try XCTUnwrap(history.patterns.first)
            try await store.decideNeeds(pattern, .apply)
            XCTAssertEqual(Fixtures.needsRule, "active")
            try await store.decideNeeds(pattern, .remove)
            XCTAssertEqual(Fixtures.needsRule, "suggested")
        }
    }

    func testNeedsYouLoadsBothLanesAndRespectsAccountScope() async {
        let store = MailStore(api: api(), cache: cache())
        store.tab = .needsYou
        await store.load()
        XCTAssertEqual(store.rows.map(\.needsLane), [.needsResponse, .waiting])
        XCTAssertEqual(store.rows.first?.needsDeadline, "2026-12-03")
        XCTAssertNotNil(store.lastMailboxRefresh)
        XCTAssertFalse(store.hasMore)
        store.account = "personal"
        await store.load()
        XCTAssertTrue(store.rows.isEmpty)
    }

    func testCacheMigrationPreservesUnreadAndNormalizesDrafts() async throws {
        let directory = cache()
        let old = MailStore(api: api(), cache: directory)
        await old.load()
        let row = try XCTUnwrap(old.rows.first)
        let legacy = MailSnapshot(lists: [
            "unread|primary||": [row],
            "drafts|promotions||project": [row]
        ])
        try directory.save(legacy, name: "mail-v2.json")
        let migrated = MailStore(api: api(), cache: directory)
        migrated.category = "unread"
        XCTAssertEqual(migrated.snapshot.lists[migrated.listKey]?.first?.ref, row.ref)
        migrated.tab = .drafts
        XCTAssertEqual(migrated.snapshot.lists[migrated.listKey]?.first?.ref, row.ref)
    }

    func testCacheReconciliationRetainsUnrelatedListsAndExactIdentity() async throws {
        let store = MailStore(api: api(), cache: cache())
        await store.load()
        let row = try XCTUnwrap(store.rows.first)
        var differentAccount = row
        differentAccount.account = "personal"
        let inbox = store.listKey
        let unread = "inbox|unread||"
        let sent = "sent|||"
        store.snapshot.saveList([row, differentAccount], key: inbox)
        store.snapshot.saveList([row, differentAccount], key: unread)
        store.snapshot.saveList([differentAccount], key: sent)
        let dates = store.snapshot.listDates
        store.updateCachedLists(for: "read", message: row)
        XCTAssertEqual(store.snapshot.lists[inbox]?.first?.read, true)
        XCTAssertEqual(store.snapshot.lists[unread], [differentAccount])
        store.updateCachedLists(for: "archive", message: row)
        XCTAssertEqual(store.snapshot.lists[inbox], [differentAccount])
        XCTAssertEqual(store.snapshot.lists[sent], [differentAccount])
        XCTAssertEqual(store.snapshot.listDates, dates)
    }

    func testHybridSearchUsesRankedResultsAndStatus() async throws {
        let store=MailStore(api:api(),cache:cache())
        store.tab = .search; store.searchText = "project"
        await store.load()
        XCTAssertEqual(store.rows.map(\.uid),[10,11])
        XCTAssertEqual(store.searchStatus,"ready")
        XCTAssertFalse(store.hasMore)
        store.searchText = "no match"
        await store.load()
        XCTAssertTrue(store.rows.isEmpty)
        XCTAssertEqual(store.searchStatus,"ready")
    }
    func testChangedQueryInvalidatesInFlightSemanticResponseBeforeNextLoad() async throws {
        Fixtures.searchDelay = .milliseconds(100)
        defer { Fixtures.searchDelay = .zero }
        let store=MailStore(api:api(),cache:cache())
        store.tab = .search; store.searchText = "project"
        let oldKey=store.listKey
        let load=Task { await store.load() }
        try await Task.sleep(for: .milliseconds(30))
        store.searchText = "no match"
        await load.value
        XCTAssertNil(store.searchStatus, "Old query cannot install its semantic status or cursor during debounce")
        XCTAssertNil(store.snapshot.lists[oldKey], "Old response must not be committed as current search state")
        await store.load()
        XCTAssertTrue(store.rows.isEmpty)
        XCTAssertEqual(store.searchStatus,"ready")
    }
    func testExpiredSearchRefreshesFirstPageAndStaysOnline() async throws {
        Fixtures.expireSearchCursor = true
        defer { Fixtures.expireSearchCursor = false }
        let store=MailStore(api:api(),cache:cache())
        store.tab = .search; store.searchText = "project"
        await store.load()
        XCTAssertTrue(store.hasMore)
        await store.load(more:true)
        XCTAssertFalse(Fixtures.expireSearchCursor)
        XCTAssertFalse(store.hasMore)
        XCTAssertEqual(store.rows.map(\.uid),[10,11])
        XCTAssertTrue(store.online); XCTAssertNil(store.error)
    }
    func testSearchFiltersApplyToTheQueryAndCacheKey() {
        let store = MailStore(api: api(), cache: cache())
        store.tab = .search
        store.searchText = "quarterly budget"
        let key = store.listKey
        store.searchSender = "Avery Example"
        store.searchAttachments = true
        XCTAssertEqual(store.query, "quarterly budget from:\"Avery Example\" has:attachment")
        XCTAssertNotEqual(store.listKey, key)
        store.searchDate = .week
        XCTAssertTrue(store.query.contains("after:"))
    }

    func testBusySemanticSearchRetriesOnce() async throws {
        Fixtures.searchBusyCount = 1
        defer { Fixtures.searchBusyCount = 0 }
        let store=MailStore(api:api(),cache:cache())
        store.tab = .search; store.searchText = "project"
        await store.load()
        XCTAssertEqual(store.searchStatus,"ready")
        XCTAssertTrue(store.online)
    }
    func testTypingRetainsResultsWhileNextQueryIsLoading() async throws {
        let store=MailStore(api:api(),cache:cache())
        store.tab = .search; store.searchText = "project"
        await store.load()
        let previous=store.rows
        Fixtures.searchDelay = .milliseconds(100)
        defer { Fixtures.searchDelay = .zero }
        store.searchText = "no match"
        let load=Task { await store.load() }
        try await Task.sleep(for: .milliseconds(30))
        XCTAssertEqual(store.rows,previous,"Typing must not blank to skeletons on every query")
        await load.value
        XCTAssertTrue(store.rows.isEmpty)
    }
    func testAutomaticImagesRequireTrustAuthenticationAndMatchingSender() throws {
        let json = #"{"account":"work","folder":"INBOX","uid":10,"subject":"Notes","from_email":"jordan@example.org","date":"2026-11-15T12:00:00Z","snippet":"Hi","read":true,"starred":false,"attachments":false,"image_policy":{"authentication":{"status":"passed","domain":"example.org","provider":"Google","explanation":"Domain authenticated, not content verified."},"sender_email":"jordan@example.org","sender_trusted":true,"auto_load":true,"suspicious":false,"has_remote_images":true}}"#
        let message = try APIClient.decoder.decode(MailMessage.self, from: Data(json.utf8))
        XCTAssertTrue(message.permitsAutomaticImages)
        for status in ["failed", "unknown"] {
            var changed = message; changed.imagePolicy?.authentication.status = status
            XCTAssertFalse(changed.permitsAutomaticImages)
        }
        var changed = message; changed.imagePolicy?.senderTrusted = false
        XCTAssertFalse(changed.permitsAutomaticImages)
        changed = message; changed.imagePolicy?.suspicious = true
        XCTAssertFalse(changed.permitsAutomaticImages)
        changed = message; changed.imagePolicy?.senderEmail = "other@example.org"
        XCTAssertFalse(changed.permitsAutomaticImages)
        changed = message; changed.imagePolicy = nil; changed.imagesTrusted = true
        XCTAssertFalse(changed.permitsAutomaticImages, "The old address-only flag is never permission")
    }
    func testImageOptInsNeverPersistAnUnblockedOfflineBody() async throws {
        let store = MailStore(api: api(), cache: cache())
        let ref = MessageRef(account: "work", folder: "INBOX", uid: 10)
        _ = try await store.body(ref, images: true, automatic: true)
        XCTAssertNil(store.snapshot.html[ref.id])
        _ = try await store.body(ref)
        XCTAssertNotNil(store.snapshot.html[ref.id])
    }
    func testFinalBodyPermissionOverridesAnEarlierAutomaticDecision() async throws {
        let config = URLSessionConfiguration.ephemeral; config.protocolClasses = [ImageDocumentProtocol.self]
        let api = APIClient(baseURL: URL(string: "https://mini.example.ts.net:18706"), session: URLSession(configuration: config))
        let query = [URLQueryItem(name: "images", value: "auto")]
        for header in [nil, "0", "unexpected"] as [String?] {
            ImageDocumentProtocol.permission = header
            let document = try await api.imageDocument(query: query)
            XCTAssertFalse(document.imagesAllowed, "Missing or revoked final permission cannot enable WKWebView images")
        }
        ImageDocumentProtocol.permission = "1"
        let document = try await api.imageDocument(query: query)
        XCTAssertTrue(document.imagesAllowed)
        XCTAssertEqual(document.html, "<p>Fictional message</p>")
        ImageDocumentProtocol.permission = nil
    }
    func testDuoGeometryChoosesPushOverlayAndColumns() {
        XCTAssertFalse(DuoLayout.resolve(width: 382, height: 644, fold: nil).split)
        XCTAssertFalse(DuoLayout.resolve(width: 594, height: 432, fold: nil).split)
        XCTAssertFalse(DuoLayout.resolve(width: 669, height: 835, fold: CGRect(x: 0, y: 373.5, width: 669, height: 40)).split)
        XCTAssertTrue(DuoLayout.resolve(width: 669, height: 835, fold: nil).overlay)
        XCTAssertFalse(DuoLayout.resolve(width: 382, height: 644, fold: nil).overlay)
        let wide = DuoLayout.resolve(width: 867, height: 635, fold: CGRect(x: 455.5, y: 0, width: 40, height: 669))
        XCTAssertTrue(wide.split); XCTAssertEqual(wide.leading, 455.5); XCTAssertEqual(wide.gap, 40)
        let flat = DuoLayout.resolve(width: 867, height: 635, fold: nil)
        XCTAssertGreaterThan(867 - flat.leading - flat.gap, 500)
        XCTAssertEqual(flat.inboxWidth(total: 867, fraction: 0), flat.leading)
        XCTAssertEqual(flat.inboxWidth(total: 867, fraction: 0.9), 566)
        XCTAssertEqual(flat.inboxWidth(total: 867, fraction: 0.1), 300)
        XCTAssertEqual(wide.inboxWidth(total: 867, fraction: 0.9), 455.5)
        // A transient previous-orientation region must not create an off-screen pane.
        XCTAssertTrue(DuoLayout.resolve(width: 867, height: 635, fold: CGRect(x: 900, y: 0, width: 40, height: 669)).split)
    }
    func testRequestsStayHTTPSOnTailnetAndPreserveOpaqueReferences() throws {
        let ref = MessageRef(account: "a&b", folder: "[Gmail]/All Mail & Friends", uid: 12)
        let request = try api().request("/api/message", query: ref.query)
        let query = URLComponents(url: request.url!, resolvingAgainstBaseURL: false)!.queryItems!
        XCTAssertEqual(query.first(where: { $0.name == "folder" })?.value, ref.folder)
        XCTAssertEqual(query.first(where: { $0.name == "account" })?.value, ref.account)
        for url in ["http://mini.example.ts.net", "https://example.com", "https://mini.example.ts.net.evil.com", "https://user:pass@mini.example.ts.net"] {
            XCTAssertThrowsError(try APIClient(baseURL: URL(string: url)).request("/api/accounts"))
        }
    }
    func testMutationCarriesCSRFHeaderAndExactReviewedDigest() throws {
        var body = MessageRef(account: "work", folder: "Drafts", uid: 20).payload
        body["digest"] = String(repeating: "b", count: 64)
        let request = try api().request("/api/send", body: body)
        XCTAssertEqual(request.httpMethod, "POST")
        XCTAssertEqual(request.value(forHTTPHeaderField: "X-CXMail-Remote"), "1")
        let sent = try JSONSerialization.jsonObject(with: request.httpBody!) as! [String: Any]
        XCTAssertEqual(sent["digest"] as? String, body["digest"] as? String)
    }
    func testReplyAllExcludesSelfAndDeduplicatesCaseInsensitively() throws {
        var message = try APIClient.decoder.decode(MailMessage.self, from: JSONSerialization.data(withJSONObject: Fixtures.message(detail: true)))
        message.cc = [.init(email: "JORDAN@example.org"), .init(email: "alex@example.org"), .init(email: "ALEX@example.org")]
        let draft = LocalDraft.reply(to: message, all: true)
        XCTAssertEqual(draft.to, "jordan@example.org")
        XCTAssertEqual(draft.cc, "alex@example.org")
        XCTAssertEqual(draft.reply, message.ref)
        XCTAssertEqual(draft.account, "work")
        message.fromEmail = "me@example.com"
        message.to = [.init(email: "jordan@example.org")]
        XCTAssertEqual(LocalDraft.reply(to: message, all: false).to, "jordan@example.org")
    }
    func testInvalidCcCannotBeSilentlyDropped() {
        var draft = LocalDraft(account: "work", to: "jordan@example.org", subject: "Hello", body: "Hi")
        XCTAssertTrue(draft.valid)
        draft.cc = "alex@example.org, wrong"
        XCTAssertFalse(draft.valid)
        draft.cc = ""; draft.to = ""; XCTAssertFalse(draft.valid)
        draft.to = Array(repeating: "jordan@example.org", count: 51).joined(separator: ",")
        XCTAssertFalse(draft.valid, "The mini caps each recipient list at 50; never truncate silently")
    }
    func testFailedMutationRollsBackAndDoesNotRetry() async throws {
        let config = URLSessionConfiguration.ephemeral; config.protocolClasses = [FailingProtocol.self]
        let api = APIClient(baseURL: URL(string: "https://mini.example.ts.net"), session: URLSession(configuration: config))
        let store = MailStore(api: api, cache: cache())
        let message = try APIClient.decoder.decode(MailMessage.self, from: JSONSerialization.data(withJSONObject: Fixtures.message()))
        store.rows = [message]; FailingProtocol.calls = 0
        let queued = await store.action("archive", message)
        XCTAssertTrue(queued)
        XCTAssertTrue(store.visibleRows.isEmpty)
        XCTAssertEqual(FailingProtocol.calls, 0)
        for _ in 0..<100 where store.mutationFeedback == nil {
            try await Task.sleep(for: .milliseconds(100))
        }
        XCTAssertEqual(store.visibleRows, [message])
        XCTAssertNotNil(store.mutationFeedback); XCTAssertTrue(store.pending.isEmpty)
        XCTAssertEqual(FailingProtocol.calls, 1)
        do { let _: OK = try await api.post("/api/send", body: message.ref.payload); XCTFail("Must fail") } catch { }
        XCTAssertEqual(FailingProtocol.calls, 2, "Sending must never retry itself")
    }
    func testNativeTimeoutsOutlastTheMini() {
        XCTAssertGreaterThan(APIClient.timeout(for: "/api/send"), 120)
        XCTAssertGreaterThan(APIClient.timeout(for: "/api/draft-preview"), 120)
        XCTAssertGreaterThan(APIClient.timeout(for: "/api/action"), 90)
        XCTAssertGreaterThan(APIClient.timeout(for: "/api/chat/events"), 25)
    }
    func testOnlyAuthoritativeDraftGoneResponseIsTypedWithoutRetry() async {
        let config = URLSessionConfiguration.ephemeral; config.protocolClasses = [FailingProtocol.self]
        let client = APIClient(baseURL: URL(string: "https://mini.example.ts.net"), session: URLSession(configuration: config))
        defer { FailingProtocol.responseCode = 502; FailingProtocol.responseBody = #"{"error":"The mini is unavailable"}"# }
        for (status, code, missing) in [(410, "draft_gone", true), (502, "draft_gone", false), (410, "other", false)] {
            FailingProtocol.calls = 0; FailingProtocol.responseCode = status
            FailingProtocol.responseBody = "{\"error\":\"Unavailable\",\"code\":\"\(code)\"}"
            do { let _: DraftPreview = try await client.get("/api/draft-preview"); XCTFail("Must fail") }
            catch MailError.draftUnavailable { XCTAssertTrue(missing) }
            catch { XCTAssertFalse(missing) }
            XCTAssertEqual(FailingProtocol.calls, 1)
        }
    }
    func testConfirmedReplyRetiresOnlyServerIdentifiedCopiesAcrossCaches() async throws {
        Fixtures.sent = false
        Fixtures.sentUIDs = []
        Fixtures.draftLinkUID = 20
        defer { Fixtures.supersededDrafts = []; Fixtures.sent = false; Fixtures.sentUIDs = [] }
        let store = MailStore(api: api(), cache: cache())
        var sent = try APIClient.decoder.decode(MailMessage.self, from: JSONSerialization.data(withJSONObject: Fixtures.message()))
        sent.account = "work"; sent.folder = "Drafts"; sent.uid = 20
        var old = sent; old.uid = 19
        var other = old; other.account = "personal"
        var newer = old; newer.uid = 21
        let rows = [old, sent, other, newer]
        store.rows = rows
        store.snapshot.lists = ["drafts|||": rows, "drafts||work|": [old, sent, newer], "search|||saved": rows]
        store.snapshot.messages[old.id] = old; store.snapshot.html[old.id] = "Obsolete"
        store.selected = newer.ref
        let local = LocalDraft(account: "work", to: "jordan@example.org", body: "Unsent edits")
        store.remember(local)
        Fixtures.supersededDrafts = [old.ref]
        let preview: DraftPreview = try await store.api.get("/api/draft-preview", query: sent.ref.query)
        _ = try await store.sendReviewedDraft(preview, draftId: nil)
        XCTAssertEqual(Fixtures.sentUIDs, [20])
        XCTAssertEqual(store.rows, [other, newer])
        XCTAssertEqual(store.selected, newer.ref)
        let restored = MailStore(api: api(), cache: store.cache)
        XCTAssertEqual(restored.snapshot.lists["drafts|||"], [other, newer])
        XCTAssertEqual(restored.snapshot.lists["drafts||work|"], [newer])
        XCTAssertEqual(restored.snapshot.lists["search|||saved"], [other, newer])
        XCTAssertNil(restored.snapshot.messages[old.id]); XCTAssertNil(restored.snapshot.html[old.id])
        XCTAssertEqual(restored.recoveredDraft, local)
    }

    func testDraftRefreshAfterDesktopSendRetiresExactCopiesEvenWithoutLink() async throws {
        defer { Fixtures.supersededDrafts = [] }
        let store = MailStore(api: api(), cache: cache())
        store.tab = .drafts
        var old = try APIClient.decoder.decode(MailMessage.self, from: JSONSerialization.data(withJSONObject: Fixtures.message()))
        old.account = "work"; old.folder = "Drafts"; old.uid = 20
        var unrelated = old; unrelated.uid = 90
        store.snapshot.lists["saved-search"] = [old, unrelated]
        Fixtures.supersededDrafts = [old.ref]
        let state = await store.checkLatestRevision(for: old.ref, draftId: nil)
        XCTAssertEqual(state, .gone)
        await store.load()
        XCTAssertNil(store.mailboxError)
        XCTAssertFalse(store.rows.contains(old))
        XCTAssertEqual(store.snapshot.lists["saved-search"], [unrelated])
        let legacy = try APIClient.decoder.decode(DraftPage.self, from: Data("[]".utf8))
        XCTAssertTrue(legacy.superseded.isEmpty)
    }

    func testMissingDraftClearsAllCachedReferencesAndPreservesLocalReply() async throws {
        Fixtures.missingDrafts = [20]
        defer { Fixtures.missingDrafts = [] }
        let store = MailStore(api: api(), cache: cache()); store.tab = .drafts
        var old = try APIClient.decoder.decode(MailMessage.self, from: JSONSerialization.data(withJSONObject: Fixtures.message()))
        old.folder = "Drafts"; old.uid = 20
        var other = old; other.uid = 21
        store.rows = [old, other]; store.selected = old.ref; store.review = old.ref
        store.snapshot.lists = [store.listKey: [old, other], "saved-search": [old, other]]
        store.snapshot.messages[old.id] = old; store.snapshot.html[old.id] = "Old draft body"
        let reply = LocalDraft(account: "work", to: "jordan@example.org", body: "Keep my unsent typing")
        store.remember(reply)
        await store.refreshAfterMissingDraft(old.ref)
        XCTAssertFalse(store.snapshot.lists.values.flatMap { $0 }.contains { $0.ref == old.ref })
        XCTAssertEqual(store.snapshot.lists["saved-search"], [other])
        XCTAssertNil(store.snapshot.messages[old.id]); XCTAssertNil(store.snapshot.html[old.id])
        XCTAssertNil(store.selected); XCTAssertNil(store.review)
        XCTAssertEqual(store.recoveredDraft, reply)
        XCTAssertEqual(MailStore(api: api(), cache: store.cache).recoveredDraft, reply)
    }
    func testLinkedDraftThatIsGoneSaysSoOnAnyTab() async {
        Fixtures.draftLinkUID = 21
        defer { Fixtures.draftLinkUID = 20 }
        let store = MailStore(api: api(), cache: cache())
        store.tab = .inbox
        store.receiveDraftLink(URL(string: "cxmail://draft/\(linkID)")!)
        await store.resolvePendingDraftLink()
        let ref = MessageRef(account: "work", folder: "Drafts", uid: 21)
        XCTAssertEqual(store.review, ref)
        await store.refreshAfterMissingDraft(ref)
        XCTAssertNil(store.review)
        XCTAssertEqual(store.notice, MailStore.linkedDraftGoneNotice)
        XCTAssertNil(store.linkedReview)
    }
    func testMissingDraftOpenedFromListDoesNotRaiseLinkNotice() async {
        let store = MailStore(api: api(), cache: cache()); store.tab = .drafts
        let ref = MessageRef(account: "work", folder: "Drafts", uid: 20)
        store.review = ref
        await store.refreshAfterMissingDraft(ref)
        XCTAssertNil(store.notice)
        XCTAssertEqual(store.unavailableDraft, ref)
    }
    func testAccountFolderUIDIdentityDoesNotCollide() {
        XCTAssertNotEqual(MessageRef(account: "ab", folder: "c", uid: 1).id, MessageRef(account: "a", folder: "bc", uid: 1).id)
        XCTAssertNotEqual(MessageRef(account: "a", folder: "Inbox", uid: 1).id, MessageRef(account: "a", folder: "Archive", uid: 1).id)
    }
    func testDesktopAndPhoneScheduleIDsCannotCrossCancel() async throws {
        let before = Fixtures.scheduled
        defer { Fixtures.scheduled = before; Fixtures.desktopSchedules = [] }
        Fixtures.scheduled = [["id": 1, "status": "pending"]]
        Fixtures.desktopSchedules = [["id": 1, "subject":"Cover", "recipients":"pat@example.org",
            "send_at":"2027-01-02T16:30:00.000Z", "status":"pending", "revision": String(repeating: "a", count: 64)]]
        let client = api()
        let desktop: DesktopOutbox = try await client.get("/api/outbox/desktop")
        let item = try XCTUnwrap(desktop.rows.first)
        XCTAssertNotNil(item.date)
        var stale = item
        stale.revision = String(repeating: "b", count: 64)
        do {
            try await ScheduleCancellation.desktop(stale).send(using: client)
            XCTFail("Stale review accepted")
        } catch MailError.reviewExpired {}
        XCTAssertEqual(Fixtures.desktopSchedules.count, 1)
        try await ScheduleCancellation.desktop(item).send(using: client)
        XCTAssertTrue(Fixtures.desktopSchedules.isEmpty)
        XCTAssertEqual(Fixtures.scheduled.first?["status"] as? String, "pending")
    }

    func testLocalRepliesResumeOnlyTheirExactOriginAndKeepFilesAcrossRestart() throws {
        let disk = cache(); defer { try? FileManager.default.removeItem(at: disk.directory) }
        let store = MailStore(api: api(), cache: disk)
        let original = MailMessage(account: "work", folder: "INBOX", uid: 7, subject: "Proof",
                                   fromEmail: "pat@example.org", date: "", snippet: "", read: false,
                                   starred: false, attachments: false)
        var other = original
        other.folder = "Archive"
        let file = ComposePhoto(file: Data("Original".utf8), name: "proof.txt")
        let otherFile = ComposePhoto(file: Data("Other".utf8), name: "proof.txt")
        var one = LocalDraft.reply(to: original, all: false)
        var two = LocalDraft.reply(to: other, all: false)
        one.files = [.init(id: file.id, name: file.name)]
        two.files = [.init(id: otherFile.id, name: otherFile.name)]
        XCTAssertFalse(store.keepAttachments([], for: one))
        XCTAssertTrue(store.keepAttachments([file], for: one))
        try store.storePhoto(otherFile)
        store.remember(one); store.remember(two)
        let restarted = MailStore(api: api(), cache: disk)
        XCTAssertEqual(restarted.localDrafts, [two, one])
        restarted.newDraft(reply: original)
        XCTAssertEqual(restarted.composer, one)
        XCTAssertNil(restarted.matchingReply(to: original.ref, all: true))
        XCTAssertNil(restarted.matchingReply(to: .init(account: "personal", folder: "INBOX", uid: 7)))
        restarted.clearDraft(two)
        XCTAssertEqual(restarted.composer, one)
        XCTAssertEqual(restarted.loadFiles(one.files!).first?.data, file.data)
        XCTAssertTrue(restarted.loadFiles(two.files!).isEmpty)
        restarted.composer = nil
        restarted.newDraft()
        XCTAssertNotEqual(restarted.composer?.id, one.id)
        XCTAssertNil(restarted.composer?.reply)
        XCTAssertEqual(MailStore(api: api(), cache: disk).localDrafts, [one])
    }

    func testLegacyDraftShelfMigrationAndRevisionRebasePreserveDistinctEdits() throws {
        let disk = cache(); defer { try? FileManager.default.removeItem(at: disk.directory) }
        let local = LocalDraft(account: "a", bcc: "pat@example.org")
        XCTAssertTrue(local.hasContent)
        let ref = MessageRef(account: "a", folder: "Drafts", uid: 3)
        var edit = LocalDraft(account: "a", body: "Mine", revision: .init(ref: ref, digest: "a", from: "me@example.org", attachments: []))
        try disk.save(local, name: "draft.json")
        try disk.save([ref.id: edit], name: "draft-edits.json")
        let first = MailStore(api: api(), cache: disk)
        XCTAssertEqual(first.localDrafts, [local, edit])
        edit.revision?.ref.uid = 5
        edit.revision?.digest = "b"
        var other = edit
        other.id = UUID(); other.body = "Other device"
        first.remember(other); first.remember(edit)
        let second = MailStore(api: api(), cache: disk)
        XCTAssertEqual(second.localDrafts, [edit, other, local])
        second.clearDraft(edit)
        XCTAssertEqual(second.localDrafts, [other, local])
        second.account = "b"
        XCTAssertTrue(second.visibleLocalDrafts.isEmpty)
    }

    func testUnreadableDraftShelfCannotBeSilentlyReplaced() throws {
        let disk = cache(); defer { try? FileManager.default.removeItem(at: disk.directory) }
        try disk.save("legacy format", name: MailCache.shelf)
        let store = MailStore(api: api(), cache: disk)
        XCTAssertFalse(store.remember(LocalDraft(account: "a", body: "New")))
        XCTAssertEqual(disk.load(MailCache.shelf, as: String.self), "legacy format")
    }
    func testDraftSurvivesRelaunchAndCacheClearing() throws {
        let disk = cache(); defer { try? FileManager.default.removeItem(at: disk.directory) }
        let store = MailStore(api: api(), cache: disk)
        let draft = LocalDraft(account: "work", to: "jordan@example.org", body: "An unfinished reply")
        store.remember(draft); store.clearCache()
        let relaunched = MailStore(api: api(), cache: disk)
        XCTAssertEqual(relaunched.recoveredDraft, draft)
        XCTAssertEqual(relaunched.snapshot.messages.count, 0)
        relaunched.clearDraft()
        XCTAssertNil(MailStore(api: api(), cache: disk).recoveredDraft)
    }
    func testReadFlagUpdatesOtherCachedListsAndPreservesOfflineBody() async throws {
        Fixtures.read = []; Fixtures.archived = []
        let store = MailStore(api: api(), cache: cache())
        await store.load()
        let ref = store.rows[0].ref
        let message = try await store.message(ref)
        let html = try await store.body(ref)
        store.snapshot.lists["old-search"] = [message]
        let success = await store.action("read", message)
        XCTAssertTrue(success)
        XCTAssertTrue(store.snapshot.messages[ref.id]?.read == true)
        XCTAssertEqual(store.snapshot.html[ref.id], html)
        XCTAssertEqual(store.snapshot.lists["old-search"]?.first?.ref, ref)
        XCTAssertEqual(store.snapshot.lists["old-search"]?.first?.read, true)
        let relaunched = MailStore(api: api(), cache: store.cache)
        XCTAssertEqual(relaunched.snapshot.html[ref.id], html)
    }
    func testPreviewDecodesAllRecipientsAndDigest() async throws {
        let preview: DraftPreview = try await api().get("/api/draft-preview")
        XCTAssertEqual(preview.bcc.first?.email, "copy@example.org")
        XCTAssertEqual(preview.from.email, "me@example.com")
        XCTAssertEqual(preview.digest.count, 64)
        XCTAssertEqual(preview.ref.account, "work")
    }
    func testStreamingReconciliationAndPermissionExpiry() {
        let chat = ChatStore(api: api())
        chat.apply(["type": "text_delta", "text": "Hel"])
        chat.apply(["type": "text_delta", "text": "lo"])
        chat.apply(["type": "assistant_text", "text": "Hello there"])
        XCTAssertEqual(chat.items.count, 1); XCTAssertEqual(chat.items[0].text, "Hello there")
        chat.apply(["type": "permission_request", "request_id": "r1", "tool_name": "compose_draft", "rememberable": false, "input": ["to": "jordan@example.org"]])
        XCTAssertFalse(chat.items[1].rememberable)
        chat.apply(["type": "exited", "code": 1])
        XCTAssertEqual(chat.items[1].permissionState, "No longer waiting")
        XCTAssertFalse(chat.busy); XCTAssertFalse(chat.alive)
    }
    func testChatMarkdownKeepsBlocksAndUnfinishedStreamingCode() {
        let blocks = ChatMarkdownBlock.parse("## Next steps\n\nA **short** reply.\n\n- Tuesday\n1. Review\n> Quoted\n\n```swift\nlet day = 2")
        XCTAssertEqual(blocks, [.heading("Next steps"), .paragraph("A **short** reply."),
            .list("•", "Tuesday"), .list("1.", "Review"), .quote("Quoted"), .code("swift", "let day = 2")])
    }
    func testChatSendKeepsUserBeforeStreamAndPreservesEditedDraft() async {
        let chat = ChatStore(api: api())
        await chat.start(seed: nil)
        chat.draft = "Find my mail"
        let sent = await chat.send(chat.draft)
        XCTAssertTrue(sent)
        XCTAssertEqual(chat.items.first?.kind, .user)
        XCTAssertEqual(chat.draft, "")
        chat.draft = "A follow-up in progress"
        chat.apply(["type": "text_delta", "text": "Found it."])
        chat.apply(["type": "turn_done"])
        XCTAssertEqual(chat.draft, "A follow-up in progress")
        XCTAssertFalse(chat.busy)
        chat.pause()
    }
    func testChatContextReachesTransportWithoutResettingHistory() async {
        let chat = ChatStore(api: api())
        let original = MessageRef(account: "work", folder: "INBOX", uid: 10)
        let other = MessageRef(account: "personal", folder: "Receipts", uid: 42)
        await chat.start(seed: original)
        let starts = Fixtures.chatStarts
        let sent = await chat.send("Summarize this", context: other)
        XCTAssertTrue(sent)
        XCTAssertTrue(Fixtures.lastChatText.contains("\"account_id\":\"personal\""))
        XCTAssertTrue(Fixtures.lastChatText.contains("\"uid\":42"))
        XCTAssertEqual(chat.items.first?.text, "Summarize this", "Transport instructions do not appear in the user's bubble")
        chat.draft = "Unsent question"
        await chat.ensure(seed: other)
        XCTAssertEqual(Fixtures.chatStarts, starts, "Changing context or presentation must not restart the provider")
        XCTAssertEqual(chat.draft, "Unsent question")
        XCTAssertEqual(chat.items.first?.text, "Summarize this")
        XCTAssertTrue(ChatStore.requestText("Find receipts", context: nil).contains("all of my mail"))
        chat.pause()
    }
    func testCurrentEmailContextFollowsSelectionWithoutFallingBack() {
        let store = MailStore(api: api(), cache: cache())
        store.chatContextScope = .currentEmail
        store.selected = .init(account: "work", folder: "INBOX", uid: 10)
        XCTAssertEqual(store.chatSeed?.uid, 10)
        store.selected = .init(account: "work", folder: "INBOX", uid: 11)
        XCTAssertEqual(store.chatSeed?.uid, 11)
        store.selected = nil
        XCTAssertNil(store.chatSeed)
        XCTAssertEqual(store.chatContextScope, .currentEmail, "Opening the inbox must not silently select mailbox-wide context")
    }

    func testDraftLinkRetainsDraftIdAndFollowsReplacedRevision() async {
        Fixtures.draftLinkUID = 20
        defer { Fixtures.draftLinkUID = 20 }
        let store = MailStore(api: api(), cache: cache())
        store.receiveDraftLink(URL(string: "cxmail://draft/\(linkID)")!)
        await store.resolvePendingDraftLink()
        let v1 = MessageRef(account: "work", folder: "Drafts", uid: 20)
        XCTAssertEqual(store.review, v1)
        XCTAssertEqual(store.linkedDraftId, linkID)
        let same = await store.checkLatestRevision(for: v1, draftId: store.linkedDraftId)
        XCTAssertEqual(same, .current)

        Fixtures.draftLinkUID = 21
        let updated = await store.checkLatestRevision(for: v1, draftId: store.linkedDraftId)
        XCTAssertEqual(updated, .updated(MessageRef(account: "work", folder: "Drafts", uid: 21)))
        let noId = await store.checkLatestRevision(for: v1, draftId: nil)
        XCTAssertEqual(noId, .current, "Never guess replacements without a draft_id")

        // If the followed revision is later deleted, refreshAfterMissingDraft still clears the sheet.
        await store.refreshAfterMissingDraft(MessageRef(account: "work", folder: "Drafts", uid: 21), presented: v1)
        XCTAssertNil(store.review)
        XCTAssertNil(store.linkedReview)
        XCTAssertNil(store.linkedDraftId)
        XCTAssertEqual(store.notice, MailStore.linkedDraftGoneNotice)
    }

    func testSendReviewedDraftRefusesStaleRevisionWithoutSending() async throws {
        Fixtures.draftLinkUID = 20
        Fixtures.sentUIDs = []
        Fixtures.sendError = nil
        defer { Fixtures.draftLinkUID = 20; Fixtures.sentUIDs = []; Fixtures.sendError = nil }
        let store = MailStore(api: api(), cache: cache())
        let preview: DraftPreview = try await store.api.get("/api/draft-preview", query: MessageRef(account: "work", folder: "Drafts", uid: 20).query)

        // Draft is replaced (UID 20 -> 21) while the review screen is still showing UID 20.
        Fixtures.draftLinkUID = 21
        let outcome = try await store.sendReviewedDraft(preview, draftId: preview.draftId)
        XCTAssertEqual(outcome, .superseded(MessageRef(account: "work", folder: "Drafts", uid: 21)))
        XCTAssertTrue(Fixtures.sentUIDs.isEmpty, "Stale revision 20 must never be posted to /api/send")

        // Server-side 409 review_expired without a newer link still blocks send cleanly.
        Fixtures.draftLinkUID = 20
        Fixtures.sendError = MailError.reviewExpired
        do {
            _ = try await store.sendReviewedDraft(preview, draftId: preview.draftId)
            XCTFail("Expected reviewExpired")
        } catch MailError.reviewExpired {
            XCTAssertTrue(Fixtures.sentUIDs.isEmpty)
        }

        // Once reviewing the current UID, sending succeeds.
        Fixtures.sendError = nil
        let sentOutcome = try await store.sendReviewedDraft(preview, draftId: preview.draftId)
        XCTAssertEqual(sentOutcome, .sent(SendResult(ok: true, draftRemoved: true, note: nil)))
        XCTAssertEqual(Fixtures.sentUIDs, [20])
    }

    /// The review screen's "Edit draft" showed a formatted draft as flattened text,
    /// with each bullet turned into a leading space and the bold gone.
    func testFormattedDraftOpensWithBulletsAndBold() {
        let html = "<p>Hi Jordan,</p><p>My recommendations, your call:</p><ul>"
            + "<li><strong>Skip &quot;audit&quot;.</strong> You&#39;d pay twice.</li>"
            + "<li><strong>Clarify the fee,</strong> since it&rsquo;s included.</li></ul>"
        let text = RichText.attributed(from: html)
        XCTAssertEqual(text.string, "Hi Jordan,\nMy recommendations, your call:\n• Skip \"audit\". You'd pay twice.\n• Clarify the fee, since it’s included.")
        let bold = (text.string as NSString).range(of: "Skip \"audit\".")
        let font = text.attribute(.font, at: bold.location, effectiveRange: nil) as? UIFont
        XCTAssertTrue(font?.fontDescriptor.symbolicTraits.contains(.traitBold) == true)
        let plain = (text.string as NSString).range(of: "You'd")
        let regular = text.attribute(.font, at: plain.location, effectiveRange: nil) as? UIFont
        XCTAssertFalse(regular?.fontDescriptor.symbolicTraits.contains(.traitBold) == true)
        XCTAssertEqual(RichText.html(from: text),
            "<p>Hi Jordan,</p><p>My recommendations, your call:</p><ul>"
            + "<li><strong>Skip &quot;audit&quot;.</strong> You'd pay twice.</li>"
            + "<li><strong>Clarify the fee,</strong> since it’s included.</li></ul>")
    }

    func testRichTextRoundTripsLinksNumberedListsAndBlankLines() {
        let html = "<p>See <a href=\"https://example.org/a?b=1&amp;c=2\"><em>the plan</em></a></p>"
            + "<p><br></p><ol><li>First</li><li><u>Second</u></li></ol><h2>Next</h2><p>Line<br>break</p>"
        let text = RichText.attributed(from: html)
        XCTAssertEqual(text.string, "See the plan\n\n1. First\n2. Second\nNext\nLine\nbreak")
        XCTAssertEqual(RichText.html(from: text),
            "<p>See <a href=\"https://example.org/a?b=1&amp;c=2\"><em>the plan</em></a></p><p><br></p>"
            + "<ol><li>First</li><li><u>Second</u></li></ol><h2>Next</h2><p>Line</p><p>break</p>")
    }

    func testFormattedDraftEditDetection() {
        let html = "<ul><li><strong>One</strong></li></ul>"
        let baseline = DraftBaseline(to: "a@example.org", cc: "", bcc: "", subject: "S", body: " One", bodyHtml: html)
        var draft = LocalDraft(account: "work", to: "a@example.org", subject: "S", body: " One",
                               revision: DraftRevision(ref: .init(account: "work", folder: "Drafts", uid: 1), digest: "d",
                                                       from: "me@example.com", attachments: [], baseline: baseline),
                               bodyHtml: html)
        XCTAssertFalse(draft.hasLocalTextEdits)
        draft.bodyHtml = RichText.html(from: RichText.attributed(from: "<ul><li>One</li></ul>"))
        XCTAssertTrue(draft.hasLocalTextEdits)
    }

    func testLocalDraftEditDetectionProtectsUnsavedChanges() async throws {
        let store = MailStore(api: api(), cache: cache())
        let preview: DraftPreview = try await store.api.get("/api/draft-preview")
        var draft = LocalDraft(
            account: preview.accountId,
            to: preview.to.map(\.email).joined(separator: ", "),
            cc: preview.cc.map(\.email).joined(separator: ", "),
            subject: preview.subject,
            body: preview.editText ?? "",
            revision: DraftRevision(
                ref: preview.ref, digest: preview.digest, from: preview.from.email,
                attachments: preview.attachments, draftId: preview.draftId,
                baseline: DraftBaseline(preview: preview)
            ),
            bcc: preview.bcc.map(\.email).joined(separator: ", ")
        )
        XCTAssertFalse(draft.hasLocalTextEdits)
        XCTAssertTrue(draft.matches(preview))

        draft.body += "\nAdding a local note."
        XCTAssertTrue(draft.hasLocalTextEdits)
        XCTAssertFalse(draft.matches(preview))

        // Without a baseline (legacy recovered edit), conservatively treat as edited.
        draft.body = preview.editText ?? ""
        draft.revision?.baseline = nil
        XCTAssertTrue(draft.hasLocalTextEdits)
    }
}
