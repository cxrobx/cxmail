import XCTest
import UIKit
@testable import CXMail

@MainActor
final class QuickActionsTests: XCTestCase {
    private func row(_ uid: Int, lane: String?, subject: String? = nil, fromName: String? = nil) throws -> MailMessage {
        var json = Fixtures.message(uid)
        json["needs_lane"] = lane ?? NSNull()
        if let subject { json["subject"] = subject }
        if let fromName { json["from_name"] = fromName }
        return try APIClient.decoder.decode(MailMessage.self, from: JSONSerialization.data(withJSONObject: json))
    }

    func testTopThreeNeedsResponseThenAllWithCount() throws {
        let rows = try [row(10, lane: "needs_response"), row(11, lane: "waiting"), row(12, lane: nil),
                        row(13, lane: "needs_response"), row(14, lane: "needs_response"), row(15, lane: "needs_response")]
        let items = MailQuickActions.items(from: rows)
        XCTAssertEqual(items.count, 4)
        XCTAssertEqual(items.prefix(3).map(\.ref?.uid), [10, 12, 13], "waiting lane is skipped; no lane counts as needs response")
        XCTAssertEqual(items.prefix(3).map(\.type), Array(repeating: MailQuickActions.messageType, count: 3))
        XCTAssertEqual(items[0].title, "Jordan Lee")
        XCTAssertEqual(items[0].subtitle, "A good place to pick this up")
        XCTAssertEqual(items[3], .init(type: MailQuickActions.allType, title: "All Needs You (5)", subtitle: nil, symbol: "checklist", ref: nil))
    }

    func testFewerThanThreeAndDuplicates() throws {
        let rows = try [row(10, lane: "needs_response"), row(10, lane: "needs_response"), row(12, lane: "needs_response", subject: "  ")]
        let items = MailQuickActions.items(from: rows)
        XCTAssertEqual(items.map(\.ref?.uid), [10, 12, nil])
        XCTAssertEqual(items[1].subtitle, "(No subject)")
        XCTAssertEqual(items.last?.title, "All Needs You (2)")
    }

    func testEmptyQueueIsCaughtUp() throws {
        let items = MailQuickActions.items(from: [try row(11, lane: "waiting")])
        XCTAssertEqual(items.count, 1)
        XCTAssertEqual(items[0].title, "You’re caught up")
        XCTAssertEqual(MailQuickActions.route(type: items[0].type, userInfo: nil), .needsYou)
    }

    func testRouteRoundTripsThroughShortcutUserInfo() {
        let info: [String: NSSecureCoding] = ["account": "work" as NSString, "folder": "INBOX" as NSString, "uid": NSNumber(value: 10)]
        XCTAssertEqual(MailQuickActions.route(type: MailQuickActions.messageType, userInfo: info),
                       .message(MessageRef(account: "work", folder: "INBOX", uid: 10)))
        XCTAssertNil(MailQuickActions.route(type: MailQuickActions.messageType, userInfo: ["account": "work" as NSString]))
        XCTAssertNil(MailQuickActions.route(type: "something.else", userInfo: info))
        XCTAssertNil(MailQuickActions.route(type: MailQuickActions.messageType,
                                            userInfo: ["account": "" as NSString, "folder": "INBOX" as NSString, "uid": NSNumber(value: 10)]))
        XCTAssertNil(MailQuickActions.route(type: MailQuickActions.messageType,
                                            userInfo: ["account": "work" as NSString, "folder": "INBOX" as NSString, "uid": NSNumber(value: 0)]))
    }

    func testPublishSetsHomeScreenShortcuts() throws {
        MailQuickActions.publish([try row(10, lane: "needs_response")])
        let items = UIApplication.shared.shortcutItems ?? []
        XCTAssertEqual(items.map(\.localizedTitle), ["Jordan Lee", "All Needs You (1)"])
        XCTAssertEqual(MailQuickActions.route(type: items[0].type, userInfo: items[0].userInfo),
                       .message(MessageRef(account: "work", folder: "INBOX", uid: 10)))
        UIApplication.shared.shortcutItems = []
    }
}
