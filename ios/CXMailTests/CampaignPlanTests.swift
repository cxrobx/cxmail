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
