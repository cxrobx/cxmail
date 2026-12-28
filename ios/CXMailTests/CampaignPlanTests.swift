import XCTest
@testable import CXMail

@MainActor
final class CampaignPlanTests: XCTestCase {
    func testOnlyCanonicalReadOnlyLinks() throws {
        let id = "cmp_" + String(repeating: "ab", count: 16)
        let host = "links.example"
        let https = "https://\(host)/campaigns/\(id)"
        let custom = "cxmail://campaigns/\(id)/plan"
        for link in [https, custom] {
            XCTAssertEqual(CampaignPlanLink.parse(try XCTUnwrap(URL(string: link)), host: host)?.campaignID, id)
            XCTAssertNil(CampaignRoute.path(from: URL(string: link)!))
            for suffix in ["/", "a", "/approve", "/resume", "#", "?id=x", "%2f"] {
                XCTAssertNil(CampaignPlanLink.parse(try XCTUnwrap(URL(string: link + suffix)), host: host))
            }
        }
        XCTAssertNil(CampaignPlanLink.parse(URL(string: https)!, host: nil))
        for bad in ["http://\(host)", "https://\(host).example", "https://user@\(host)", "https://\(host):443"] {
            XCTAssertNil(CampaignPlanLink.parse(URL(string: "\(bad)/campaigns/\(id)")!, host: host))
        }
        for bad in ["settings", id.uppercased(), String(id.dropLast()), "%63" + id.dropFirst(), "x/../" + id] {
            XCTAssertNil(CampaignPlanLink.parse(URL(string: "https://\(host)/campaigns/\(bad)")!, host: host))
        }
    }

    func testOnlyExplicitMissingPlanAllowsStandardNavigation() async throws {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [FailingProtocol.self]
        let api = APIClient(baseURL: URL(string: "https://mini.example.ts.net"), session: URLSession(configuration: config))
        let original = (FailingProtocol.responseCode, FailingProtocol.responseBody, FailingProtocol.calls)
        defer { (FailingProtocol.responseCode, FailingProtocol.responseBody, FailingProtocol.calls) = original }
        let missing = #"{"error":"No prepared plan is available for this campaign."}"#
        let path = "/api/campaign-change"
        for (endpoint, status, body, expected) in [
            (path, 404, missing, true),
            (path, 404, #"{"error":"Not found"}"#, false),
            (path, 409, missing, false),
            (path, 403, missing, false),
            ("/api/campaign-preview", 404, missing, false)
        ] {
            FailingProtocol.responseCode = status
            FailingProtocol.responseBody = body
            do {
                _ = try await api.data(endpoint)
                XCTFail("Expected an error")
            } catch MailError.noCampaignPlan {
                XCTAssertTrue(expected)
            } catch MailError.server {
                XCTAssertFalse(expected)
            }
        }
    }

    func testApprovalIsGuardedAndNeverRetries() async throws {
        let url = URL(string: "https://mini.example.ts.net")
        let fixture = APIClient(baseURL: url, fixture: true)
        let id = "cmp_" + String(repeating: "c", count: 32)
        let plan: CampaignChange = try await fixture.get("/api/campaign-change", query: [.init(name: "id", value: id)])
        XCTAssertTrue(plan.valid(for: id))
        XCTAssertFalse(plan.valid(for: id + "x"))
        XCTAssertTrue(plan.confirmation.contains("2 will finish the original sequence"))
        XCTAssertTrue(plan.confirmation.contains("19 already finished"))
        XCTAssertTrue(plan.confirmation.contains("Up to 8 emails"))
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [FailingProtocol.self]
        let store = CampaignsStore(api: APIClient(baseURL: url, session: URLSession(configuration: config)))
        let before = Fixtures.campaignApprovals
        FailingProtocol.calls = 0
        store.mutating = true
        do { _ = try await store.approveChanges(plan); XCTFail("Double tap") } catch { }
        XCTAssertEqual(FailingProtocol.calls, 0)
        store.mutating = false
        defer {
            FailingProtocol.responseCode = 502
            FailingProtocol.responseBody = #"{"error":"The mini is unavailable"}"#
        }
        FailingProtocol.responseCode = 409
        FailingProtocol.responseBody = #"{"code":"fingerprint_mismatch","error":"Reload"}"#
        do { _ = try await store.approveChanges(plan); XCTFail("Stale plan") } catch MailError.campaignChanged { }
        XCTAssertEqual(FailingProtocol.calls, 1)
        FailingProtocol.responseCode = 502
        do { _ = try await store.approveChanges(plan); XCTFail("Lost response") } catch MailError.server { }
        XCTAssertEqual(FailingProtocol.calls, 2)
        XCTAssertEqual(Fixtures.campaignApprovals, before)
        XCTAssertFalse(store.mutating)
    }

    func testReviewRequiresMatchingRenderedVersionAndAllVariants() async throws {
        let api = APIClient(baseURL: URL(string: "https://mini.example.ts.net"), fixture: true)
        let id = "cmp_" + String(repeating: "b", count: 32)
        let change: CampaignChange = try await api.get("/api/campaign-change", query: [.init(name: "id", value: id)])
        var preview = try XCTUnwrap(change.preview)
        func paired() -> CampaignChange {
            CampaignChange(campaignId: id, progress: nil, plan: change.plan, preview: preview)
        }
        XCTAssertTrue(paired().valid(for: id))
        XCTAssertNil(change.changes(since: change))
        preview.reviewSha256 = String(repeating: "0", count: 64)
        XCTAssertFalse(paired().valid(for: id))
        preview = try XCTUnwrap(change.preview)
        preview.samples?.removeLast()
        XCTAssertFalse(paired().valid(for: id))
        preview = try XCTUnwrap(change.preview)
        preview.senderEmail = "other@studio.example"
        XCTAssertFalse(paired().valid(for: id))
        preview = try XCTUnwrap(change.preview)
        preview.stepsSha256 = nil
        XCTAssertFalse(paired().valid(for: id))
        preview = try XCTUnwrap(change.preview)
        preview.termsSha256 = nil
        XCTAssertFalse(paired().valid(for: id))
    }

    func testReviewIsAReadOnlyRequestToConfiguredMini() async throws {
        let api = APIClient(baseURL: URL(string: "https://mini.example.ts.net"), fixture: true)
        let id = "cmp_" + String(repeating: "a", count: 32)
        let query = [URLQueryItem(name: "id", value: id)]
        let request = try api.request("/api/campaign-plan", query: query)
        XCTAssertEqual(request.httpMethod, "GET")
        XCTAssertNil(request.httpBody)
        XCTAssertEqual(request.url?.host, "mini.example.ts.net")
        let before = Fixtures.campaignApprovals
        let plan: CampaignPlan = try await api.get("/api/campaign-plan", query: query)
        XCTAssertEqual(plan.campaignId, id)
        XCTAssertEqual(plan.variants, ["Invitation", "Tour"])
        XCTAssertEqual(plan.delay, "After 4 days")
        XCTAssertEqual(plan.assignments.last?.followupSubject, "Re: Open studio for casey")
        XCTAssertEqual(Fixtures.campaignApprovals, before)
    }
}
