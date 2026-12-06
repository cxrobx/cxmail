import XCTest

/// Scheduled-send proposals against in-process fiction-only fixtures. Nothing reaches a mini.
final class SendProposalsUITests: XCTestCase {
    var app: XCUIApplication!
    let proposalID = "5f0c2b9e-1a2b-4c3d-8e9f-0123456789ab"
    /// Every address in the fixture proposal (SendProposalFixtures.swift).
    let allRecipients = [
        "Jordan Avery <jordan.avery@example.org>",
        "planning-committee-long-address@riverside-community.example.com",
        "Sam Ortiz <sam@example.net>",
        "Priya Raman <priya@example.org>",
        "office@example.com",
        "Records <records-archive@example.com>",
        "Morgan Lee <morgan.lee@example.com>",
        "Taylor Brooks <taylor@example.net>",
        "notes@example.com",
    ]
    override func setUpWithError() throws { continueAfterFailure = false }
    func launch(_ extra: [String] = []) {
        app = XCUIApplication()
        app.launchArguments = ["--uitesting", "--reset"] + extra
        app.launch()
    }
    func capture(_ name: String) {
        let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot()); shot.name = name; shot.lifetime = .keepAlways; add(shot)
    }
    func reveal(_ element: XCUIElement, file: StaticString = #filePath, line: UInt = #line) {
        // Form rows are lazy: an off-screen row is absent, not just unhittable, so search both ways.
        for _ in 0..<10 where !(element.waitForExistence(timeout: 1) && element.isHittable) { app.swipeUp() }
        for _ in 0..<12 where !(element.waitForExistence(timeout: 1) && element.isHittable) { app.swipeDown() }
        XCTAssertTrue(element.exists, "\(element) never appeared", file: file, line: line)
        XCTAssertTrue(element.isHittable, "\(element) is not reachable", file: file, line: line)
    }
    func confirm(_ identifier: String) {
        let query = app.buttons.matching(identifier: identifier)
        XCTAssertTrue(query.element(boundBy: 0).waitForExistence(timeout: 5))
        // iOS 27 exposes a confirmation action and its nested button with the same AX id.
        let matches = query.allElementsBoundByIndex
        XCTAssertTrue((1...2).contains(matches.count))
        matches[matches.count - 1].tap()
    }
    func tapDraftsTab() {
        let query = app.buttons.matching(identifier: "Drafts")
        XCTAssertTrue(query.element(boundBy: 0).waitForExistence(timeout: 10))
        if query.count == 2 {
            let nested = query.element(boundBy: 0).buttons.matching(identifier: "Drafts")
            XCTAssertEqual(nested.count, 1); nested.element.tap()
        } else { query.element.tap() }
    }
    func openProposal(expectApprove: Bool = true) {
        tapDraftsTab()
        let clock = app.buttons["scheduledSends"]
        XCTAssertTrue(clock.waitForExistence(timeout: 10))
        let pending = XCTNSPredicateExpectation(predicate: NSPredicate(format: "label CONTAINS '1 awaiting your approval'"), object: clock)
        XCTAssertEqual(XCTWaiter.wait(for: [pending], timeout: 10), .completed, "The clock announces pending proposals")
        clock.tap()
        let row = app.buttons["sendProposal-\(proposalID)"]
        XCTAssertTrue(row.waitForExistence(timeout: 10))
        XCTAssertTrue(app.staticTexts["Awaiting your approval"].exists || app.staticTexts["AWAITING YOUR APPROVAL"].exists)
        capture("Scheduled sends with a proposal awaiting approval")
        row.tap()
        // A proposal that can send nothing offers only Reject.
        XCTAssertTrue(app.buttons[expectApprove ? "approveProposal" : "rejectProposal"].waitForExistence(timeout: 10))
    }

    func testDetailShowsEveryRecipientAndApprovesTheTickedItems() {
        launch()
        openProposal()
        XCTAssertEqual(app.buttons["approveProposal"].label, "Approve all")
        XCTAssertTrue(app.staticTexts["proposalSendAt"].exists)
        capture("Proposal detail")
        for address in allRecipients {
            let text = app.staticTexts[address]
            reveal(text)
            XCTAssertEqual(text.label, address, "Recipients are never truncated")
        }
        XCTAssertGreaterThanOrEqual(app.staticTexts.matching(identifier: "Bcc · hidden recipients").count, 1)
        // The whole email is readable before approving, down to the sign-off.
        let body = app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'Riverside planning team'")).firstMatch
        reveal(body)
        XCTAssertTrue(body.exists, "The full email body, not a preview, is shown")
        XCTAssertTrue(body.label.contains("music room now opens at eight"))
        // The keep/skip row carries the toggle trait, so it is not exposed as a plain button.
        let item = app.descendants(matching: .any)["proposalItem-1"]
        reveal(item)
        item.tap()
        XCTAssertEqual(item.value as? String, "Skipped")
        XCTAssertEqual(app.buttons["approveProposal"].label, "Approve 2")
        capture("Proposal with one item unticked")
        app.buttons["approveProposal"].tap()
        confirm("confirmApproveProposal")
        let outcome = app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH '2 scheduled for'")).firstMatch
        XCTAssertTrue(outcome.waitForExistence(timeout: 10))
        XCTAssertTrue(outcome.label.contains("1 skipped"))
        XCTAssertFalse(app.buttons["approveProposal"].exists, "A decided proposal offers no second approval")
        capture("Proposal approved")
        app.buttons["BackButton"].firstMatch.tap()
        XCTAssertTrue(app.buttons["closeScheduled"].waitForExistence(timeout: 5))
        XCTAssertFalse(app.buttons["sendProposal-\(proposalID)"].waitForExistence(timeout: 2), "The approved proposal leaves the pending list")
    }

    func testStaleItemOutcomeIsShown() {
        launch(["--proposal-stale"])
        openProposal()
        app.buttons["approveProposal"].tap()
        confirm("confirmApproveProposal")
        let outcome = app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'changed since proposed — not scheduled'")).firstMatch
        XCTAssertTrue(outcome.waitForExistence(timeout: 10))
        let itemOutcome = app.descendants(matching: .any)["proposalItemOutcome-1"]
        reveal(itemOutcome)
        XCTAssertTrue(itemOutcome.label.contains("propose it again"))
        capture("Proposal approved with a stale item")
    }

    func testProposalWhoseDraftsAllChangedOffersOnlyReject() {
        launch(["--proposal-all-changed"])
        openProposal(expectApprove: false)
        XCTAssertTrue(app.staticTexts["proposalNothingSendable"].waitForExistence(timeout: 10)
                      || app.descendants(matching: .any)["proposalNothingSendable"].waitForExistence(timeout: 2))
        XCTAssertFalse(app.buttons["approveProposal"].exists, "A proposal that can send nothing offers no Approve")
        XCTAssertTrue(app.buttons["rejectProposal"].exists)
        capture("Proposal whose drafts all changed")
    }

    func testRejectAllNeedsConfirmation() {
        launch()
        openProposal()
        app.buttons["rejectProposal"].tap()
        // iOS 27 anchors the dialog to the button and drops its cancel row (tap outside to keep).
        XCTAssertTrue(app.sheets["Reject this proposal?"].waitForExistence(timeout: 5))
        XCTAssertTrue(app.staticTexts["Nothing will be scheduled. The drafts stay in Drafts."].exists)
        XCTAssertFalse(app.staticTexts["Rejected · nothing was scheduled"].exists, "Nothing is decided before the confirmation")
        capture("Reject confirmation")
        confirm("confirmRejectProposal")
        let status = app.staticTexts["Rejected · nothing was scheduled"]
        XCTAssertTrue(status.waitForExistence(timeout: 10))
        XCTAssertFalse(app.buttons["approveProposal"].exists)
    }

    func testDeepLinkOpensTheProposal() {
        launch(["--open-url", "cxmail://send-proposal/\(proposalID)"])
        XCTAssertTrue(app.buttons["approveProposal"].waitForExistence(timeout: 15))
        XCTAssertTrue(app.descendants(matching: .any)["proposalItem-0"].exists)
    }
}
