import XCTest
@testable import CXMail

/// Captures every request the real APIClient makes; nothing leaves the process.
final class ProposalStubProtocol: URLProtocol {
    nonisolated(unsafe) static var requests: [URLRequest] = []
    nonisolated(unsafe) static var bodies: [Data] = []
    nonisolated(unsafe) static var respond: (URLRequest) -> (Int, Data) = { _ in (200, Data("{}".utf8)) }
    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func startLoading() {
        Self.requests.append(request)
        if let stream = request.httpBodyStream {
            stream.open(); defer { stream.close() }
            var data = Data(); var buffer = [UInt8](repeating: 0, count: 4096)
            while stream.hasBytesAvailable { let n = stream.read(&buffer, maxLength: buffer.count); if n <= 0 { break }; data.append(buffer, count: n) }
            Self.bodies.append(data)
        } else { Self.bodies.append(request.httpBody ?? Data()) }
        let (status, data) = Self.respond(request)
        let response = HTTPURLResponse(url: request.url!, statusCode: status, httpVersion: nil, headerFields: ["Content-Type": "application/json"])!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: data)
        client?.urlProtocolDidFinishLoading(self)
    }
    override func stopLoading() {}
}

/// JSON in the exact serde shape of cxmail-db `send_proposals::Proposal`, nulls included.
@MainActor
final class SendProposalTests: XCTestCase {
    static let digest = String(repeating: "ab", count: 32)
    static let id = "5f0c2b9e-1a2b-4c3d-8e9f-0123456789ab"
    static func item(_ position: Int, status: String = "pending", note: String? = nil) -> String {
        """
        {"position":\(position),"folder":"Drafts","uid":\(40 + position),"draft_digest":"\(String(repeating: "d", count: 64))",
         "from_email":"me@example.com","from_name":null,
         "to":[{"name":"Jordan Avery","email":"jordan@example.org"},{"name":null,"email":"committee@example.com"}],
         "cc":[{"name":"Priya","email":"priya@example.org"}],
         "bcc":[{"name":null,"email":"records@example.com"}],
         "subject":"Item \(position)","body_preview":"Hello there","body_sha256":"\(String(repeating: "e", count: 64))",
         "status":"\(status)","scheduled_email_id":\(status == "scheduled" ? "12" : "null"),
         "note":\(note.map { "\"\($0)\"" } ?? "null")}
        """
    }
    static func proposal(status: String = "pending", items: [String]? = nil) -> String {
        """
        {"id":"\(id)","account_id":"acct-1","send_at":"2026-12-07T14:00:00.000Z","status":"\(status)",
         "proposal_sha256":"\(digest)","proposed_by":"mcp","note":null,
         "created_at":"2026-12-05T20:00:00.000Z","expires_at":"2026-12-07T14:00:00.000Z",
         "decided_at":null,"decided_by":null,"items":[\((items ?? [item(0), item(1), item(2)]).joined(separator: ","))]}
        """
    }

    override func setUp() {
        ProposalStubProtocol.requests = []; ProposalStubProtocol.bodies = []
        ProposalStubProtocol.respond = { _ in (200, Data("{}".utf8)) }
    }
    func client() -> APIClient {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [ProposalStubProtocol.self]
        return APIClient(baseURL: URL(string: "https://mini.example.ts.net"), session: URLSession(configuration: config))
    }
    func decode<T: Decodable>(_ type: T.Type, _ json: String) throws -> T {
        try APIClient.decoder.decode(T.self, from: Data(json.utf8))
    }

    func testProposalDecodesRustShapeWithEveryRecipient() throws {
        let list = try decode([SendProposal].self, "[\(Self.proposal())]")
        let p = try XCTUnwrap(list.first)
        XCTAssertEqual(p.proposalSha256, Self.digest)
        XCTAssertEqual(p.items.count, 3)
        let item = p.items[0]
        XCTAssertEqual(item.to.map(\.email), ["jordan@example.org", "committee@example.com"])
        XCTAssertNil(item.to[1].name)
        XCTAssertEqual(item.cc.map(\.email), ["priya@example.org"])
        XCTAssertEqual(item.bcc.map(\.email), ["records@example.com"], "Bcc must survive decoding: it is the safety checkpoint")
        XCTAssertEqual(item.recipientCount, 4)
        XCTAssertEqual(item.from.email, "me@example.com")
        XCTAssertNotNil(p.sendDate, "Milliseconds UTC from the mini must parse")
        XCTAssertNil(item.outcome)
    }

    func testLiveReviewFlagDecodesAndIsAbsentFromLists() throws {
        let listed = try decode(SendProposal.self, Self.proposal())
        XCTAssertNil(listed.items[0].draftChanged)
        let changed = Self.item(0).replacingOccurrences(of: "\"note\":null}", with: "\"note\":null,\"draft_changed\":true}")
        let live = try decode(SendProposal.self, Self.proposal(items: [changed]))
        XCTAssertEqual(live.items[0].draftChanged, true)
    }

    func testOutcomeDecodesAndSummarisesStaleItems() throws {
        let items = [Self.item(0, status: "scheduled"),
                     Self.item(1, status: "stale", note: "The draft changed after it was proposed. Not scheduled: propose it again."),
                     Self.item(2, status: "rejected")]
        let json = #"{"proposal":\#(Self.proposal(status: "approved", items: items)),"scheduled":1,"stale":1,"rejected":1,"failed":0,"ok":true}"#
        let outcome = try decode(SendProposalOutcome.self, json)
        XCTAssertTrue(outcome.hasProblems)
        XCTAssertTrue(outcome.summary.hasPrefix("1 scheduled for "))
        XCTAssertTrue(outcome.summary.contains("1 changed since proposed — not scheduled"))
        XCTAssertTrue(outcome.summary.contains("1 skipped"))
        XCTAssertEqual(outcome.proposal.items[1].outcome, .stale)
        XCTAssertEqual(outcome.proposal.items[1].note?.hasPrefix("The draft changed"), true)
        XCTAssertFalse(outcome.proposal.isApprovable())
    }

    func testDecidedAndExpiredProposalsAreNotApprovable() throws {
        let p = try decode(SendProposal.self, Self.proposal())
        let before = try XCTUnwrap(p.expiryDate).addingTimeInterval(-60)
        XCTAssertTrue(p.isApprovable(now: before))
        XCTAssertFalse(p.isApprovable(now: before.addingTimeInterval(120)), "Past expiry the phone stops offering approval")
        XCTAssertFalse(try decode(SendProposal.self, Self.proposal(status: "rejected")).isApprovable(now: before))
    }

    func testApproveSendsTheShownDigestAndUntickedPositions() async throws {
        let shown = try decode(SendProposal.self, Self.proposal())
        let outcomeJSON = #"{"proposal":\#(Self.proposal(status: "approved")),"scheduled":1,"stale":0,"rejected":2,"failed":0,"ok":true}"#
        ProposalStubProtocol.respond = { request in
            request.url?.path == "/api/send-proposals/approve" ? (200, Data(outcomeJSON.utf8)) : (200, Data("[]".utf8))
        }
        let store = SendProposalsStore(api: client())
        let outcome = try await store.approve(shown, skipped: [2, 0])
        XCTAssertEqual(outcome.scheduled, 1)

        let index = try XCTUnwrap(ProposalStubProtocol.requests.firstIndex { $0.url?.path == "/api/send-proposals/approve" })
        let request = ProposalStubProtocol.requests[index]
        XCTAssertEqual(request.httpMethod, "POST")
        XCTAssertEqual(request.value(forHTTPHeaderField: "X-CXMail-Remote"), "1", "Uses the existing CSRF-headed client")
        let body = try XCTUnwrap(JSONSerialization.jsonObject(with: ProposalStubProtocol.bodies[index]) as? [String: Any])
        XCTAssertEqual(body["proposal_id"] as? String, Self.id)
        XCTAssertEqual(body["proposal_sha256"] as? String, Self.digest, "Echoes the digest it was shown, never one it computed")
        XCTAssertEqual(body["reject_positions"] as? [Int], [0, 2])
        XCTAssertEqual(Set(body.keys), ["proposal_id", "proposal_sha256", "reject_positions"])
        XCTAssertEqual(ProposalStubProtocol.requests.filter { $0.url?.path == "/api/send-proposals/approve" }.count, 1)
        XCTAssertTrue(store.pending.isEmpty)
        XCTAssertEqual(store.outcomes[Self.id]?.scheduled, 1)
    }

    func testApproveAllSendsAnEmptyRejectList() throws {
        let shown = try decode(SendProposal.self, Self.proposal())
        let body = SendProposalsStore.approvalBody(for: shown, skipped: [])
        XCTAssertEqual(body["reject_positions"] as? [Int], [])
        XCTAssertEqual(body["proposal_sha256"] as? String, Self.digest)
    }

    func testRefusedApprovalIsNotRetried() async throws {
        let shown = try decode(SendProposal.self, Self.proposal())
        ProposalStubProtocol.respond = { _ in
            (409, Data(#"{"error":"The proposal you approved does not match the stored one. Reopen it and review again.","code":"proposal_not_approvable"}"#.utf8))
        }
        let store = SendProposalsStore(api: client())
        do {
            try await store.approve(shown, skipped: [])
            XCTFail("A 409 must throw")
        } catch {
            XCTAssertTrue(error.localizedDescription.contains("does not match"))
        }
        XCTAssertEqual(ProposalStubProtocol.requests.count, 1, "No automatic retry of a mutation")
        XCTAssertFalse(store.mutating)
    }

    func testRejectPostsOnlyTheID() async throws {
        let shown = try decode(SendProposal.self, Self.proposal())
        let rejected = String(Self.proposal(status: "rejected").dropLast()) + #","ok":true}"#
        ProposalStubProtocol.respond = { request in
            request.url?.path == "/api/send-proposals/reject" ? (200, Data(rejected.utf8)) : (200, Data("[]".utf8))
        }
        let store = SendProposalsStore(api: client())
        try await store.reject(shown)
        let index = try XCTUnwrap(ProposalStubProtocol.requests.firstIndex { $0.url?.path == "/api/send-proposals/reject" })
        let body = try XCTUnwrap(JSONSerialization.jsonObject(with: ProposalStubProtocol.bodies[index]) as? [String: Any])
        XCTAssertEqual(body as? [String: String], ["proposal_id": Self.id])
        XCTAssertEqual(store.details[Self.id]?.status, "rejected")
    }

    func testListRequestsPendingOnly() async throws {
        ProposalStubProtocol.respond = { _ in (200, Data("[\(Self.proposal())]".utf8)) }
        let store = SendProposalsStore(api: client())
        await store.load()
        XCTAssertEqual(store.pendingCount, 1)
        let url = try XCTUnwrap(ProposalStubProtocol.requests.first?.url)
        XCTAssertEqual(url.path, "/api/send-proposals")
        XCTAssertEqual(URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems?.first { $0.name == "status" }?.value, "pending")
    }

    func testDeepLinkAcceptsOnlyAProposalUUID() {
        XCTAssertEqual(SendProposalLink.id(from: URL(string: "cxmail://send-proposal/\(Self.id)")!), Self.id)
        XCTAssertNil(SendProposalLink.id(from: URL(string: "cxmail://send-proposal/../x")!))
        XCTAssertNil(SendProposalLink.id(from: URL(string: "cxmail://campaigns/\(Self.id)")!))
        XCTAssertNil(SendProposalLink.id(from: URL(string: "https://send-proposal/\(Self.id)")!))
    }

    func testSendTimeShowsLocalZone() throws {
        let p = try decode(SendProposal.self, Self.proposal())
        let text = SendProposalFormat.when(p.sendDate, raw: p.sendAt, timeZone: TimeZone(identifier: "America/New_York")!)
        XCTAssertTrue(text.contains("9:00"), text)
        XCTAssertTrue(text.contains("EST"), text)
    }
}
