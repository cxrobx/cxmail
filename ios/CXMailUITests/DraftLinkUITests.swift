import XCTest

final class DraftLinkUITests: XCTestCase {
    let id = "0278e6ec-4dd4-4661-bd7e-b1cf34edb637"
    func testColdLaunchDraftLinkShowsExactReviewAndHTMLWithoutSending() {
        let app = XCUIApplication()
        app.launchArguments = ["--uitesting", "--reset", "--draft-link", "cxmail://draft/\(id)"]
        app.launch()
        XCTAssertTrue(app.staticTexts["Bcc · hidden recipients"].waitForExistence(timeout: 15))
        XCTAssertTrue(app.webViews.staticTexts["Hi Chris,"].waitForExistence(timeout: 15))
        XCTAssertTrue(app.buttons["sendReviewedDraft"].exists)
        XCTAssertFalse(app.buttons["confirmSend"].exists, "Navigation never starts send confirmation")
        let shot = XCTAttachment(screenshot: app.screenshot()); shot.name = "Linked draft review"; shot.lifetime = .keepAlways; add(shot)
    }
    func testOperatingSystemDispatchesHTTPSLinkIntoDraftReview() throws {
        guard let host = Bundle(for: Self.self).object(forInfoDictionaryKey: "CXMailLinkHost") as? String else {
            XCTFail("The UI test bundle must receive CXMailLinkHost from project.yml")
            return
        }
        if host == "links.invalid" { throw XCTSkip("Configure the deployed association host before testing OS dispatch") }
        let app = XCUIApplication()
        app.launchArguments = ["--uitesting", "--reset"]
        app.launch()
        XCUIDevice.shared.press(.home)
        XCUIDevice.shared.system.open(URL(string: "https://\(host)/draft/\(id)")!)
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 20), "iOS must dispatch the universal link directly to CXMail")
        XCTAssertTrue(app.staticTexts["Bcc · hidden recipients"].waitForExistence(timeout: 15))
        XCTAssertTrue(app.webViews.staticTexts["Hi Chris,"].waitForExistence(timeout: 15))
        XCTAssertFalse(app.buttons["confirmSend"].exists)
    }
    func testOfflineLinkOffersRetryAndDismissal() {
        let app = XCUIApplication()
        app.launchArguments = ["--uitesting", "--reset", "--draft-link-unavailable", "--draft-link", "cxmail://draft/\(id)"]
        app.launch()
        XCTAssertTrue(app.buttons["retryDraftLink"].waitForExistence(timeout: 15))
        XCTAssertFalse(app.buttons["sendReviewedDraft"].exists)
        app.buttons["dismissDraftLink"].tap()
        XCTAssertFalse(app.buttons["retryDraftLink"].exists)
    }

    private func campaignURL(_ character: String, universal: Bool) throws -> URL {
        let id = "cmp_" + String(repeating: character, count: 32)
        if !universal { return URL(string: "cxmail://campaigns/\(id)/plan")! }
        let host = try XCTUnwrap(Bundle(for: Self.self).object(forInfoDictionaryKey: "CXMailLinkHost") as? String)
        if host == "links.invalid" { throw XCTSkip("Configure the association host before OS dispatch") }
        return URL(string: "https://\(host)/campaigns/\(id)")!
    }

    func testColdCampaignHandoffAndWarmUniversalLink() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["--uitesting", "--reset", "-fixtureAppearance", "light",
                               "--open-url", try campaignURL("a", universal: false).absoluteString]
        app.launch()
        XCTAssertTrue(app.staticTexts["Studio weekend"].waitForExistence(timeout: 12))
        XCTAssertTrue(app.staticTexts["Open studio for alex"].exists)
        XCTAssertFalse(app.buttons["reviewCampaign"].exists)
        let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        shot.name = "Proposed copy"; shot.lifetime = .keepAlways; add(shot)
        app.buttons["planVariant"].tap()
        app.buttons["Tour (1)"].tap()
        XCTAssertTrue(app.staticTexts["Open studio for casey"].waitForExistence(timeout: 5))
        app.buttons["planVariant"].tap()
        app.buttons["Invitation (2)"].tap()
        app.buttons["planRecipient"].tap()
        app.buttons["sam@studio.example"].tap()
        XCTAssertTrue(app.staticTexts["Open studio for sam"].waitForExistence(timeout: 5))
        let followup = app.staticTexts["Would Saturday work better?"]
        for _ in 0..<4 where !followup.isHittable { app.swipeUp() }
        XCTAssertTrue(followup.isHittable)
        XCTAssertTrue(app.staticTexts["Re: Open studio for sam"].exists)
        XCUIDevice.shared.press(.home)
        XCUIDevice.shared.system.open(try campaignURL("b", universal: true))
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 20))
        XCTAssertTrue(app.staticTexts["Workshop weekend"].waitForExistence(timeout: 10))
        XCTAssertFalse(app.staticTexts["Studio weekend"].exists)
        XCTAssertFalse(app.buttons["reviewCampaign"].exists)
    }

    func testCampaignHTTPSColdRouteAndInvalidPlan() throws {
        let app = XCUIApplication()
        app.launchArguments = ["--uitesting", "--reset", "-fixtureAppearance", "dark",
                               "-UIPreferredContentSizeCategoryName", "UICTContentSizeCategoryXXXL",
                               "--open-url", try campaignURL("a", universal: true).absoluteString]
        app.launch()
        XCTAssertTrue(app.staticTexts["Studio weekend"].waitForExistence(timeout: 10))
        let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        shot.name = "Proposed copy dark XXXL"; shot.lifetime = .keepAlways; add(shot)
        XCUIDevice.shared.system.open(try campaignURL("f", universal: false))
        XCTAssertTrue(app.buttons["retryPlan"].waitForExistence(timeout: 10))
        XCTAssertFalse(app.staticTexts["Studio weekend"].exists)
        XCTAssertFalse(app.buttons["reviewCampaign"].exists)
    }

    func testCampaignLinkPreservesAnOpenComposer() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["--uitesting", "--reset"]
        app.launch()
        if !app.buttons["compose"].waitForExistence(timeout: 4), app.buttons["showInbox"].exists {
            app.buttons["showInbox"].tap()
        }
        app.buttons["compose"].tap()
        let body = app.textViews["composeBody"]
        XCTAssertTrue(body.waitForExistence(timeout: 5))
        body.tap()
        body.typeText("Keep my notes")
        XCUIDevice.shared.system.open(try campaignURL("a", universal: true))
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 10))
        XCTAssertEqual(body.value as? String, "Keep my notes")
        XCTAssertFalse(app.buttons["closePlan"].exists)
        app.buttons["cancelCompose"].tap()
        app.buttons["Keep on this iPhone"].tap()
        let pending = app.buttons["Review proposed copy"]
        XCTAssertTrue(pending.waitForExistence(timeout: 5))
        pending.tap()
        XCTAssertTrue(app.staticTexts["Studio weekend"].waitForExistence(timeout: 10))
    }
}
