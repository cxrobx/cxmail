import XCTest

final class DraftLinkUITests: XCTestCase {
    let id = "0278e6ec-4dd4-4661-bd7e-b1cf34edb637"
    override func setUpWithError() throws { try closeDuo() }
    func testReplySentElsewhereClosesOpenReview() {
        let app = XCUIApplication()
        // Use the production interval. The accelerated fixture can finish five
        // polls before XCTest attaches to the first rendered WebView.
        app.launchArguments = ["--uitesting", "--reset", "--draft-link", "cxmail://draft/\(id)",
                               "--reply-sent-elsewhere"]
        app.start()
        XCTAssertTrue(app.webViews.staticTexts["Hi Chris,"].appears(within: 15))
        let send = app.buttons["sendReviewedDraft"]
        XCTAssertTrue(send.exists)
        XCTAssertTrue(send.waitForNonExistence(timeout: 25))
        XCTAssertFalse(app.buttons["confirmSend"].exists)
        let ok = app.alerts.buttons["OK"]
        if ok.appears(within: 3) { ok.tap() }
        let tabs = app.buttons.matching(identifier: "Drafts")
        XCTAssertTrue(tabs.firstMatch.appears(within: 5))
        if tabs.count == 2 { tabs.firstMatch.buttons["Drafts"].tap() }
        else { tabs.firstMatch.tap() }
        XCTAssertTrue(app.descendants(matching: .any)["draftUpdated"].appears(within: 10))
        XCTAssertFalse(app.buttons["message-20"].exists)
    }
    func testColdLaunchDraftLinkShowsExactReviewAndHTMLWithoutSending() {
        let app = XCUIApplication()
        app.launchArguments = ["--uitesting", "--reset", "--draft-link", "cxmail://draft/\(id)"]
        app.start()
        XCTAssertTrue(app.staticTexts["Bcc · hidden recipients"].appears(within: 15))
        XCTAssertTrue(app.webViews.staticTexts["Hi Chris,"].appears(within: 15))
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
        app.start()
        XCUIDevice.shared.press(.home)
        XCUIDevice.shared.system.open(URL(string: "https://\(host)/draft/\(id)")!)
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 20), "iOS must dispatch the universal link directly to CXMail")
        XCTAssertTrue(app.staticTexts["Bcc · hidden recipients"].appears(within: 15))
        XCTAssertTrue(app.webViews.staticTexts["Hi Chris,"].appears(within: 15))
        XCTAssertFalse(app.buttons["confirmSend"].exists)
    }
    func testDraftLinkReplacesAnOpenComposerAndIgnoresARepeat() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["--uitesting", "--reset"]
        app.start()
        if !app.buttons["compose"].appears(within: 4), app.buttons["showInbox"].exists {
            app.buttons["showInbox"].tap()
        }
        app.buttons["compose"].tap()
        let body = app.textViews["composeBody"]
        XCTAssertTrue(body.appears(within: 5))
        body.enter("Older draft")
        let link = URL(string: "cxmail://draft/\(id)")!
        XCUIDevice.shared.system.open(link)
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 10))
        XCTAssertTrue(app.webViews.staticTexts["Hi Chris,"].appears(within: 15))
        XCTAssertFalse(body.exists, "The linked draft replaces the composer")
        XCTAssertFalse(app.buttons["confirmSend"].exists)
        let shot = XCTAttachment(screenshot: app.screenshot()); shot.name = "Link over composer"; shot.lifetime = .keepAlways; add(shot)
        // The same link again while its review is open leaves no banner behind.
        XCUIDevice.shared.system.open(link)
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 10))
        XCTAssertTrue(app.buttons["sendReviewedDraft"].appears(within: 10))
        XCTAssertFalse(app.buttons["retryDraftLink"].waitForExistence(timeout: 3))
    }
    private let messageLink = "cxmail://message/plan%40mail.example.org?account=me%40example.com&folder=INBOX&uid=10"
    func testColdLaunchMessageLinkOpensTheEmail() {
        let app = XCUIApplication()
        app.launchArguments = ["--uitesting", "--reset", "--open-url", messageLink]
        app.start()
        XCTAssertTrue(app.webViews.staticTexts["Hi Chris,"].appears(within: 15))
        XCTAssertFalse(app.buttons["sendReviewedDraft"].exists, "An email opens in the reader, never in send review")
        XCTAssertFalse(app.buttons["retryMessageLink"].exists)
        let shot = XCTAttachment(screenshot: app.screenshot()); shot.name = "Linked email"; shot.lifetime = .keepAlways; add(shot)
    }
    // A link opens beside the inbox on the open phone.
    func testDraftLinkOnOpenDuo() throws { try openDuo(.flat); testColdLaunchDraftLinkShowsExactReviewAndHTMLWithoutSending() }
    func testMessageLinkOnOpenDuo() throws { try openDuo(.flat); testColdLaunchMessageLinkOpensTheEmail() }
    func testOperatingSystemOpensMessageLinkOverAComposerFromTheDraftsTab() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["--uitesting", "--reset"]
        app.start()
        let tabs = app.buttons.matching(identifier: "Drafts")
        XCTAssertTrue(tabs.firstMatch.appears(within: 10))
        if tabs.count == 2 { tabs.firstMatch.buttons["Drafts"].tap() } else { tabs.firstMatch.tap() }
        if !app.buttons["compose"].appears(within: 4), app.buttons["showInbox"].exists { app.buttons["showInbox"].tap() }
        app.buttons["compose"].tap()
        let body = app.textViews["composeBody"]
        XCTAssertTrue(body.appears(within: 5))
        body.enter("Half written")
        XCUIDevice.shared.system.open(URL(string: messageLink)!)
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 10))
        XCTAssertTrue(app.webViews.staticTexts["Hi Chris,"].appears(within: 15))
        XCTAssertFalse(body.exists, "The linked email replaces the composer")
        XCTAssertFalse(app.buttons["sendReviewedDraft"].exists, "The Drafts tab must not open the email for sending")
        let shot = XCTAttachment(screenshot: app.screenshot()); shot.name = "Linked email over composer"; shot.lifetime = .keepAlways; add(shot)
    }
    func testOfflineMessageLinkOffersRetryAndDismissal() {
        let app = XCUIApplication()
        app.launchArguments = ["--uitesting", "--reset", "--message-link-unavailable", "--open-url", messageLink]
        app.start()
        XCTAssertTrue(app.buttons["retryMessageLink"].appears(within: 15))
        app.buttons["dismissMessageLink"].tap()
        XCTAssertTrue(app.buttons["retryMessageLink"].waitForNonExistence(timeout: 5))
    }
    func testASlowDraftLinkSaysItIsFetchingAndCanBeCancelled() {
        let app = XCUIApplication()
        app.launchArguments = ["--uitesting", "--reset", "--slow-draft-link", "--draft-link", "cxmail://draft/\(id)"]
        app.start()
        XCTAssertTrue(app.staticTexts["Fetching draft…"].appears(within: 15))
        let shot = XCTAttachment(screenshot: app.screenshot()); shot.name = "Fetching a linked draft"; shot.lifetime = .keepAlways; add(shot)
        app.buttons["cancelLink"].tap()
        XCTAssertTrue(app.staticTexts["Fetching draft…"].waitForNonExistence(timeout: 5))
        XCTAssertFalse(app.buttons["sendReviewedDraft"].waitForExistence(timeout: 8), "A cancelled link must not open later")
        XCTAssertFalse(app.buttons["retryDraftLink"].exists)
    }
    func testOfflineLinkOffersRetryAndDismissal() {
        let app = XCUIApplication()
        app.launchArguments = ["--uitesting", "--reset", "--draft-link-unavailable", "--draft-link", "cxmail://draft/\(id)"]
        app.start()
        XCTAssertTrue(app.buttons["retryDraftLink"].appears(within: 15))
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

    func testStandardCampaignUniversalLinkOpensReviewWithoutApproving() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["--uitesting", "--reset"]
        app.start()
        XCUIDevice.shared.press(.home)
        XCUIDevice.shared.system.open(try campaignURL("7", universal: true))
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 20))
        XCTAssertTrue(app.buttons["approveCampaign"].appears(within: 15))
        XCTAssertEqual(app.staticTexts["campaignStatus"].label, "Waiting for your approval")
        XCTAssertFalse(app.buttons["confirmApproveCampaign"].exists)
        XCTAssertFalse(app.buttons["approveChanges"].exists)
        XCUIDevice.shared.system.open(try campaignURL("a", universal: true))
        XCTAssertTrue(app.staticTexts["Studio weekend"].appears(within: 12))
        XCTAssertFalse(app.buttons["approveCampaign"].exists)
    }

    /// Tapping the expiry alert lands on approval, never a Resume the mini refuses.
    func testExpiredCampaignAlertOpensReapproval() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["--uitesting", "--reset", "--notification-campaign"]
        app.start()
        let approve = app.buttons["approveCampaign"]
        XCTAssertTrue(approve.appears(within: 15))
        XCTAssertEqual(app.staticTexts["campaignStatus"].label, "Your approval ran out")
        XCTAssertTrue(app.staticTexts["Winter workshop invites"].appears(within: 10))
        let enabled = XCTNSPredicateExpectation(predicate: NSPredicate(format: "enabled == true"), object: approve)
        XCTAssertEqual(XCTWaiter.wait(for: [enabled], timeout: 10), .completed)
        let shot = XCTAttachment(screenshot: duoScreen.screenshot())
        shot.name = "Expired campaign review"; shot.lifetime = .keepAlways; add(shot)
        XCTAssertFalse(app.buttons["confirmApproveCampaign"].exists, "Opening it approves nothing")
        XCTAssertEqual(approve.label, "Approve the rest", "Some people already had their email")
        approve.tap()
        let confirm = app.buttons.matching(identifier: "confirmApproveCampaign").firstMatch
        XCTAssertTrue(confirm.appears(within: 5)); confirm.tap()
        let status = app.staticTexts["campaignStatus"]
        XCTAssertEqual(XCTWaiter.wait(for: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "label == %@", "Sending"), object: status)], timeout: 10), .completed)
        let done = XCTAttachment(screenshot: duoScreen.screenshot())
        done.name = "Expired campaign approved"; done.lifetime = .keepAlways; add(done)
    }

    func testColdCampaignHandoffAndWarmUniversalLink() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["--uitesting", "--reset", "-fixtureAppearance", "light",
                               "--open-url", try campaignURL("a", universal: false).absoluteString]
        app.start()
        XCTAssertTrue(app.staticTexts["Studio weekend"].appears(within: 12))
        XCTAssertTrue(app.staticTexts["Open studio for alex"].exists)
        XCTAssertFalse(app.buttons["reviewCampaign"].exists)
        let shot = XCTAttachment(screenshot: duoScreen.screenshot())
        shot.name = "Proposed copy"; shot.lifetime = .keepAlways; add(shot)
        app.buttons["planVariant"].tap()
        app.buttons["Tour (1)"].tap()
        XCTAssertTrue(app.staticTexts["Open studio for casey"].appears(within: 5))
        app.buttons["planVariant"].tap()
        app.buttons["Invitation (2)"].tap()
        app.buttons["planRecipient"].tap()
        app.buttons["sam@studio.example"].tap()
        XCTAssertTrue(app.staticTexts["Open studio for sam"].appears(within: 5))
        let followup = app.staticTexts["Would Saturday work better?"]
        for _ in 0..<4 where !followup.isHittable { app.swipeUp() }
        XCTAssertTrue(followup.isHittable)
        XCTAssertTrue(app.staticTexts["Re: Open studio for sam"].exists)
        XCUIDevice.shared.press(.home)
        XCUIDevice.shared.system.open(try campaignURL("b", universal: true))
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 20))
        XCTAssertTrue(app.staticTexts["Workshop weekend"].appears(within: 10))
        XCTAssertFalse(app.staticTexts["Studio weekend"].exists)
        XCTAssertFalse(app.buttons["reviewCampaign"].exists)
    }

    func testConfirmChangesOnceThenReopenProgress() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        let url = try campaignURL("a", universal: true)
        app.launchArguments = ["--uitesting", "--reset", "--open-url", url.absoluteString]
        app.start()
        let approve = app.buttons["approveChanges"]
        let confirm = app.buttons["confirmChanges"].firstMatch
        XCTAssertTrue(approve.appears(within: 12))
        XCTAssertFalse(confirm.exists)
        approve.tap()
        XCTAssertTrue(confirm.appears(within: 5))
        let shot = XCTAttachment(screenshot: app.screenshot())
        shot.name = "Approval summary"; shot.lifetime = .keepAlways; add(shot)
        if app.buttons["Cancel"].firstMatch.exists && app.buttons["Cancel"].firstMatch.isHittable { app.buttons["Cancel"].firstMatch.tap() }
        else { app.coordinate(withNormalizedOffset: CGVector(dx: 0.25, dy: 0.2)).tap() }
        XCTAssertTrue(confirm.waitForNonExistence(timeout: 5))
        XCTAssertTrue(approve.exists)
        approve.tap()
        XCTAssertTrue(confirm.appears(within: 5))
        confirm.tap()
        XCTAssertTrue(app.staticTexts["Emails sent"].appears(within: 10))
        XCTAssertFalse(approve.exists)
        app.buttons["closePlan"].tap()
        XCTAssertTrue(app.buttons["closePlan"].waitForNonExistence(timeout: 5))
        XCUIDevice.shared.press(.home)
        XCUIDevice.shared.system.open(url)
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 20), "Reopen the approved campaign from outside CXMail")
        XCTAssertTrue(app.staticTexts["Replies"].appears(within: 10))
        // The compact list creates variant rows only when scrolled into view.
        let invitation = app.staticTexts.matching(NSPredicate(format: "label == %@", "Invitation")).firstMatch
        for _ in 0..<3 where !invitation.exists || !invitation.isHittable { app.swipeUp() }
        XCTAssertTrue(invitation.appears(within: 5))
        XCTAssertTrue(invitation.isHittable)
        XCTAssertFalse(approve.exists)
        let progress = XCTAttachment(screenshot: app.screenshot())
        progress.name = "Campaign progress"; progress.lifetime = .keepAlways; add(progress)
        XCTAssertFalse(confirm.exists)
    }

    func testStaleChangeRequiresFreshReview() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["--uitesting", "--reset", "--stale-plan", "--open-url", try campaignURL("b", universal: false).absoluteString]
        app.start()
        let approve = app.buttons["approveChanges"]
        XCTAssertTrue(approve.appears(within: 12))
        approve.tap()
        app.buttons["confirmChanges"].firstMatch.tap()
        XCTAssertTrue(app.buttons["retryPlan"].appears(within: 5))
        XCTAssertFalse(approve.exists)
        app.buttons["retryPlan"].tap()
        XCTAssertTrue(approve.appears(within: 5))
        XCTAssertFalse(app.buttons["confirmChanges"].exists)
    }

    func testLostApprovalResponseRequiresReadOnlyRecovery() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["--uitesting", "--reset", "--approval-response-lost", "--open-url", try campaignURL("a", universal: true).absoluteString]
        app.start()
        let approve = app.buttons["approveChanges"]
        XCTAssertTrue(approve.appears(within: 12))
        approve.tap()
        app.buttons["confirmChanges"].firstMatch.tap()
        XCTAssertTrue(app.buttons["retryPlan"].appears(within: 5))
        XCTAssertFalse(approve.exists)
        app.buttons["retryPlan"].tap()
        XCTAssertTrue(app.staticTexts["Emails sent"].appears(within: 8))
        XCTAssertFalse(approve.exists)
    }

    /// A draft with a prepared plan leads to that plan, never to approving the old words
    /// or a refusal that sends the person somewhere else.
    func testReviewAndApproveOpensThePreparedWording() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        let id = "cmp_" + String(repeating: "a", count: 32)
        app.launchArguments = ["--uitesting", "--reset", "--open-url", "cxmail://campaigns/\(id)/approve"]
        app.start()
        let review = app.buttons["reviewCampaign"]
        XCTAssertTrue(review.appears(within: 12))
        XCTAssertFalse(app.staticTexts["campaignBlocker"].exists)
        XCTAssertFalse(app.buttons["approveCampaign"].exists)
        review.tap()
        let approve = app.buttons["approveChanges"]
        XCTAssertTrue(approve.appears(within: 12))
        XCTAssertTrue(app.staticTexts["Open studio for alex"].exists)
        XCTAssertFalse(app.buttons["approveCampaign"].exists)
        XCTAssertFalse(app.buttons["confirmChanges"].exists, "Opening it approves nothing")
        let shot = XCTAttachment(screenshot: duoScreen.screenshot())
        shot.name = "Review and approve prepared wording"; shot.lifetime = .keepAlways; add(shot)
        approve.tap()
        let confirm = app.buttons["confirmChanges"].firstMatch
        XCTAssertTrue(confirm.appears(within: 5)); confirm.tap()
        XCTAssertTrue(app.staticTexts["Emails sent"].appears(within: 10))
    }

    func testBlockedApprovalIsDisabled() throws {
        let app = XCUIApplication()
        app.launchArguments = ["--uitesting", "--reset", "--blocked-change", "--open-url", try campaignURL("a", universal: false).absoluteString]
        app.start()
        XCTAssertTrue(app.staticTexts["Postal address required"].appears(within: 12))
        XCTAssertFalse(app.buttons["approveChanges"].isEnabled)
    }

    func testCampaignHTTPSColdRouteAndInvalidPlan() throws {
        let app = XCUIApplication()
        app.launchArguments = ["--uitesting", "--reset", "-fixtureAppearance", "dark",
                               "-UIPreferredContentSizeCategoryName", "UICTContentSizeCategoryXXXL",
                               "--open-url", try campaignURL("a", universal: true).absoluteString]
        app.start()
        XCTAssertTrue(app.staticTexts["Studio weekend"].appears(within: 10))
        let shot = XCTAttachment(screenshot: duoScreen.screenshot())
        shot.name = "Proposed copy dark XXXL"; shot.lifetime = .keepAlways; add(shot)
        XCUIDevice.shared.system.open(try campaignURL("f", universal: false))
        XCTAssertTrue(app.buttons["retryPlan"].appears(within: 10))
        XCTAssertFalse(app.staticTexts["Studio weekend"].exists)
        XCTAssertFalse(app.buttons["reviewCampaign"].exists)
    }

    func testCampaignLinkPreservesAnOpenComposer() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchArguments = ["--uitesting", "--reset"]
        app.start()
        if !app.buttons["compose"].appears(within: 4), app.buttons["showInbox"].exists {
            app.buttons["showInbox"].tap()
        }
        app.buttons["compose"].tap()
        let body = app.textViews["composeBody"]
        XCTAssertTrue(body.appears(within: 5))
        body.enter("Keep my notes")
        XCUIDevice.shared.system.open(try campaignURL("a", universal: true))
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 10))
        XCTAssertEqual(body.value as? String, "Keep my notes")
        XCTAssertFalse(app.buttons["closePlan"].exists)
        // Returning from the system URL handoff can expose the controls
        // before the composer sheet has an interactive window again.
        let cancel = app.buttons["cancelCompose"]
        XCTAssertTrue(cancel.wait(for: \.isHittable, toEqual: true, timeout: 10))
        cancel.tap()
        let keep = app.buttons["Keep on this iPhone"]
        XCTAssertTrue(keep.appears(within: 5))
        keep.tap()
        let pending = app.buttons["Review proposed copy"]
        XCTAssertTrue(pending.appears(within: 5))
        pending.tap()
        XCTAssertTrue(app.staticTexts["Studio weekend"].appears(within: 10))
    }
}
