import XCTest

/// Campaigns run against in-process fiction-only fixtures. Nothing reaches a mini.
final class CampaignsUITests: XCTestCase {
    var app: XCUIApplication!
    let stepsDigest = String(repeating: "3f", count: 32)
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
        // Form rows are lazy: scroll until the row exists, then until it is on screen.
        for _ in 0..<16 where !(element.waitForExistence(timeout: 1) && element.isHittable) { app.swipeUp() }
        XCTAssertTrue(element.exists, "\(element) never appeared", file: file, line: line)
        XCTAssertTrue(element.isHittable, "\(element) is not reachable", file: file, line: line)
    }
    func openCampaigns() {
        let button = app.buttons["campaigns"]
        if !button.waitForExistence(timeout: 10), app.buttons["showInbox"].exists { app.buttons["showInbox"].tap() }
        XCTAssertTrue(button.waitForExistence(timeout: 5))
        XCTAssertGreaterThanOrEqual(button.frame.width, 44); XCTAssertGreaterThanOrEqual(button.frame.height, 44)
        XCTAssertLessThan(button.frame.maxX, app.buttons["Settings"].frame.minX + 1, "Campaigns sits left of the Settings gear")
        button.tap()
        XCTAssertTrue(app.buttons["campaignSettings"].waitForExistence(timeout: 10))
    }
    func back() {
        let button = app.buttons["BackButton"]
        XCTAssertTrue(button.waitForExistence(timeout: 5)); button.tap()
        XCTAssertTrue(app.navigationBars["Campaigns"].waitForExistence(timeout: 5), "Back on the list")
    }
    func confirm(_ identifier: String) {
        let button = app.buttons.matching(identifier: identifier).firstMatch
        XCTAssertTrue(button.waitForExistence(timeout: 5)); button.tap()
    }

    func testOpenFromMailboxReviewSamplesAndApprove() {
        launch()
        let entry = app.buttons["campaigns"]
        XCTAssertTrue(entry.waitForExistence(timeout: 10) || app.buttons["showInbox"].exists)
        openCampaigns()
        XCTAssertFalse(app.buttons["openChat"].exists, "Mailbox actions must not leak through the Campaigns sheet")
        XCTAssertFalse(app.buttons["compose"].exists)
        XCTAssertTrue(app.staticTexts["Needs review"].exists)
        XCTAssertTrue(app.staticTexts["1 sending account · postal address set"].exists)
        capture("Campaigns list")
        app.buttons["campaign-cmp_open_house"].tap()
        let review = app.buttons["reviewCampaign"]
        XCTAssertTrue(review.waitForExistence(timeout: 10))
        XCTAssertTrue(app.staticTexts["Needs approval"].exists)
        capture("Campaign detail needing approval")
        review.tap()
        let approve = app.buttons["approveCampaign"]
        XCTAssertTrue(approve.waitForExistence(timeout: 10))
        let enabled = XCTNSPredicateExpectation(predicate: NSPredicate(format: "enabled == true"), object: approve)
        XCTAssertEqual(XCTWaiter.wait(for: [enabled], timeout: 10), .completed, "A blocker-free preview can be approved")
        XCTAssertFalse(app.staticTexts.matching(identifier: "campaignBlocker").firstMatch.exists)
        capture("Approval summary")
        reveal(app.staticTexts["A quick invitation for Northwind Studio"])
        let recipient = NSPredicate(format: "label CONTAINS %@ OR value CONTAINS %@", "avery@northwind.example", "avery@northwind.example")
        XCTAssertGreaterThan(app.descendants(matching: .any).matching(recipient).count, 0, "Samples name their recipient")
        capture("Rendered sample")
        let fingerprint = app.staticTexts["fingerprint-steps"]
        reveal(fingerprint)
        XCTAssertEqual(fingerprint.label, stepsDigest, "The exact bound digest is shown")
        XCTAssertTrue(app.staticTexts["fingerprint-list"].exists)
        capture("Approval fingerprints")
        approve.tap()
        XCTAssertTrue(app.staticTexts["Approve and start sending?"].waitForExistence(timeout: 5))
        capture("Approval confirmation")
        confirm("confirmApproveCampaign")
        let status = app.staticTexts["Approved"]
        XCTAssertTrue(status.waitForExistence(timeout: 10), "Approval returns to the refreshed detail")
        XCTAssertFalse(app.buttons["reviewCampaign"].exists, "An approved campaign has nothing left to approve")
        capture("Approved campaign detail")
    }

    func testStartDateHoldsAnApprovedCampaignUntilCleared() {
        launch()
        openCampaigns()
        app.buttons["campaign-cmp_open_house"].tap()
        let row = app.buttons["campaignStartDate"]
        reveal(row)
        XCTAssertTrue(row.label.contains("As soon as approved"), row.label)
        row.tap()
        XCTAssertTrue(app.datePickers["campaignStartDatePicker"].waitForExistence(timeout: 5))
        capture("Start date picker")
        let save = app.buttons["saveCampaignStartDate"]
        XCTAssertTrue(save.isEnabled, "Tomorrow is preselected for a campaign without a date")
        save.tap()

        let tomorrow = Calendar.current.date(byAdding: .day, value: 1, to: Calendar.current.startOfDay(for: .now))!
        let dayText = tomorrow.formatted(.dateTime.weekday(.abbreviated).month(.abbreviated).day())
        let planned = NSPredicate(format: "label CONTAINS %@", dayText)
        XCTAssertEqual(XCTWaiter.wait(for: [XCTNSPredicateExpectation(predicate: planned, object: row)], timeout: 10), .completed,
                       "The row shows the saved day")
        capture("Draft with a start date")

        // The list row names the planned day while the draft still needs approval.
        back()
        let listRow = app.buttons["campaign-cmp_open_house"]
        let listDay = tomorrow.formatted(.dateTime.month(.abbreviated).day())
        let startsInList = NSPredicate(format: "label CONTAINS %@", "Starts \(listDay)")
        XCTAssertEqual(XCTWaiter.wait(for: [XCTNSPredicateExpectation(predicate: startsInList, object: listRow)], timeout: 10), .completed,
                       "The list row shows the start date: \(listRow.label)")
        capture("List row with a start date")
        listRow.tap()

        let review = app.buttons["reviewCampaign"]
        reveal(review); review.tap()
        let starts = app.descendants(matching: .any)["reviewStartDate"]
        XCTAssertTrue(starts.waitForExistence(timeout: 10))
        XCTAssertTrue(app.staticTexts.containing(planned).firstMatch.exists, "The approval screen names the start date")
        let approve = app.buttons["approveCampaign"]
        let enabled = XCTNSPredicateExpectation(predicate: NSPredicate(format: "enabled == true"), object: approve)
        XCTAssertEqual(XCTWaiter.wait(for: [enabled], timeout: 10), .completed)
        approve.tap(); confirm("confirmApproveCampaign")

        let shortDay = tomorrow.formatted(.dateTime.month(.abbreviated).day())
        let status = app.staticTexts["Scheduled · \(shortDay)"]
        XCTAssertTrue(status.waitForExistence(timeout: 10), "Approved with a future start reads as Scheduled")
        capture("Scheduled campaign")

        reveal(row); row.tap()
        confirm("clearCampaignStartDate")
        XCTAssertTrue(app.staticTexts["Approved"].waitForExistence(timeout: 10), "Clearing lets it send as soon as approved")
    }

    func testCampaignStepOpensItsFullMessage() {
        launch()
        openCampaigns()
        app.buttons["campaign-cmp_open_house"].tap()
        XCTAssertTrue(app.buttons["reviewCampaign"].waitForExistence(timeout: 10))
        let step = app.buttons["campaignStep-1"]
        reveal(step)
        step.tap()
        let body = app.staticTexts["campaignStepBody"]
        XCTAssertTrue(body.waitForExistence(timeout: 5))
        XCTAssertTrue(body.label.hasSuffix("Would a visit next Thursday work?\n\nMorgan"), "The whole message is shown, not the four-line preview")
        XCTAssertEqual(app.staticTexts["campaignStepSubject"].label, "A quick invitation for {{company}}")
        capture("Campaign step full message")
        let backButton = app.buttons["BackButton"]
        XCTAssertTrue(backButton.waitForExistence(timeout: 5)); backButton.tap()
        let next = app.buttons["campaignStep-2"]
        reveal(next)
    }
    func testChangedCampaignReloadsInsteadOfResendingStaleFingerprints() {
        launch(["--campaign-changed", "--open-url", "cxmail://campaigns/cmp_open_house/approve"])
        let approve = app.buttons["approveCampaign"]
        XCTAssertTrue(approve.waitForExistence(timeout: 10))
        let enabled = NSPredicate(format: "enabled == true")
        XCTAssertEqual(XCTWaiter.wait(for: [XCTNSPredicateExpectation(predicate: enabled, object: approve)], timeout: 10), .completed)
        approve.tap(); confirm("confirmApproveCampaign")
        XCTAssertTrue(app.staticTexts["campaignChanged"].waitForExistence(timeout: 10))
        capture("Changed after opening")
        XCTAssertEqual(XCTWaiter.wait(for: [XCTNSPredicateExpectation(predicate: enabled, object: approve)], timeout: 10), .completed,
                       "The new version can be reviewed and approved")
        approve.tap(); confirm("confirmApproveCampaign")
        XCTAssertTrue(app.staticTexts["Approved"].waitForExistence(timeout: 10))
    }

    func testSettingsSwitchesAndPostalAddress() {
        launch()
        openCampaigns()
        app.buttons["campaignSettings"].tap()
        let work = app.switches["campaignSender-work"]
        XCTAssertTrue(work.waitForExistence(timeout: 10))
        XCTAssertEqual(work.value as? String, "0")
        // SwiftUI exposes the whole labeled row as the switch. Tap its trailing control.
        work.coordinate(withNormalizedOffset: CGVector(dx: 0.92, dy: 0.5)).tap()
        let on = XCTNSPredicateExpectation(predicate: NSPredicate(format: "value == '1'"), object: work)
        XCTAssertEqual(XCTWaiter.wait(for: [on], timeout: 5), .completed)
        let outreach = app.switches["campaignSender-outreach"]
        outreach.coordinate(withNormalizedOffset: CGVector(dx: 0.92, dy: 0.5)).tap()
        let notice = app.staticTexts["campaignSenderNotice"]
        XCTAssertTrue(notice.waitForExistence(timeout: 5), "Switching a sender off reports paused campaigns")
        XCTAssertTrue(notice.label.contains("1 active campaign was paused"))
        XCTAssertEqual(outreach.value as? String, "0")
        capture("Campaign settings after switching")
        let save = app.buttons["savePostalAddress"]
        XCTAssertFalse(save.isEnabled, "Nothing to save yet")
        let field = app.textViews["postalAddress"].exists ? app.textViews["postalAddress"] : app.textFields["postalAddress"]
        reveal(field)
        field.tap(); field.typeText("\nAttn: Studio desk")
        XCTAssertTrue(save.isEnabled)
        capture("Editing postal address")
        save.tap()
        let saved = XCTNSPredicateExpectation(predicate: NSPredicate(format: "enabled == false"), object: save)
        XCTAssertEqual(XCTWaiter.wait(for: [saved], timeout: 5), .completed)
    }

    func testStopNeedsDestructiveConfirmation() {
        launch(["--open-url", "cxmail://campaigns/cmp_partners"])
        let actions = app.buttons["campaignActions"]
        XCTAssertTrue(actions.waitForExistence(timeout: 10))
        XCTAssertTrue(app.staticTexts["Sending"].waitForExistence(timeout: 10))
        actions.tap()
        let stop = app.buttons["Stop campaign…"]
        XCTAssertTrue(stop.waitForExistence(timeout: 5)); stop.tap()
        XCTAssertTrue(app.staticTexts["Stop this campaign?"].waitForExistence(timeout: 5))
        capture("Stop confirmation")
        XCTAssertTrue(app.staticTexts["Sending"].exists, "Nothing stops before the destructive confirmation")
        confirm("confirmStopCampaign")
        XCTAssertTrue(app.staticTexts["Stopped"].waitForExistence(timeout: 10))
    }

    /// Stopped and Completed are separate sections; a stop that never sent says so.
    /// Captures the list in both appearances for the visual check.
    func testStoppedAndCompletedAreSeparateSections() {
        for appearance in ["light", "dark"] {
            launch(["-fixtureAppearance", appearance])
            openCampaigns()
            let retired = app.buttons["campaign-cmp_retired"]
            reveal(retired)
            XCTAssertTrue(retired.label.contains("Stopped · never sent"), retired.label)
            XCTAssertTrue(app.staticTexts["Stopped"].exists, "A Stopped section")
            reveal(app.buttons["campaign-cmp_workshop"])
            XCTAssertTrue(app.staticTexts["Completed"].exists, "A separate Completed section")
            XCTAssertFalse(app.staticTexts["Finished"].exists, "Nothing reads Finished any more")
            capture("Campaign sections \(appearance)")
            app.terminate()
        }
    }

    func testDeleteNeverSentDraftReturnsToList() {
        launch()
        openCampaigns()
        // A sending campaign can be stopped but never deleted.
        app.buttons["campaign-cmp_partners"].tap()
        let actions = app.buttons["campaignActions"]
        XCTAssertTrue(actions.waitForExistence(timeout: 10)); actions.tap()
        XCTAssertTrue(app.buttons["Stop campaign…"].waitForExistence(timeout: 5))
        XCTAssertFalse(app.buttons["Delete campaign…"].exists, "A campaign with sends keeps its history")
        // A tap outside a menu only dismisses it.
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap()
        let closed = XCTNSPredicateExpectation(predicate: NSPredicate(format: "exists == false"), object: app.buttons["Stop campaign…"])
        XCTAssertEqual(XCTWaiter.wait(for: [closed], timeout: 5), .completed)
        back()

        // The never-approved draft can be deleted, only after the destructive confirmation.
        let draft = app.buttons["campaign-cmp_open_house"]
        XCTAssertTrue(draft.waitForExistence(timeout: 10)); draft.tap()
        XCTAssertTrue(actions.waitForExistence(timeout: 10)); actions.tap()
        let delete = app.buttons["Delete campaign…"]
        XCTAssertTrue(delete.waitForExistence(timeout: 5)); delete.tap()
        XCTAssertTrue(app.staticTexts["Delete this campaign?"].waitForExistence(timeout: 5))
        XCTAssertTrue(app.staticTexts["It never sent anything, so nothing is lost but the draft."].exists)
        capture("Delete confirmation")
        XCTAssertTrue(app.buttons["reviewCampaign"].exists, "Nothing is deleted before the confirmation")
        confirm("confirmDeleteCampaign")
        XCTAssertTrue(app.buttons["campaignSettings"].waitForExistence(timeout: 10), "Back on the list")
        let gone = XCTNSPredicateExpectation(predicate: NSPredicate(format: "exists == false"), object: draft)
        XCTAssertEqual(XCTWaiter.wait(for: [gone], timeout: 10), .completed, "The deleted draft left the list")
        XCTAssertTrue(app.buttons["campaign-cmp_partners"].exists, "Other campaigns stay")
        capture("List after delete")

        // A completed campaign that sent mail offers no actions at all, so no Delete.
        reveal(app.buttons["campaign-cmp_workshop"])
        app.buttons["campaign-cmp_workshop"].tap()
        XCTAssertTrue(app.staticTexts["Completed"].waitForExistence(timeout: 10))
        XCTAssertFalse(app.buttons["campaignActions"].exists, "Nothing to stop or delete once mail went out")
    }

    func testEmptyCampaigns() {
        launch(["--no-campaigns", "--open-url", "cxmail://campaigns"])
        XCTAssertTrue(app.staticTexts["No campaigns"].waitForExistence(timeout: 10))
        capture("No campaigns")
    }

    /// Open Duo geometry: deleting the selected campaign clears the detail column.
    func testDeleteInOpenDuoWindowClearsDetail() throws {
        XCUIDevice.shared.orientation = .landscapeLeft
        launch(["--duo-wide"])
        guard app.frame.width > 867 else { throw XCTSkip("Run the open-width profile on the iPad simulator.") }
        openCampaigns()
        app.buttons["campaign-cmp_retired"].tap()
        let actions = app.buttons["campaignActions"]
        XCTAssertTrue(actions.waitForExistence(timeout: 10)); actions.tap()
        let delete = app.buttons["Delete campaign…"]
        XCTAssertTrue(delete.waitForExistence(timeout: 5)); delete.tap()
        XCTAssertTrue(app.staticTexts["Delete this campaign?"].waitForExistence(timeout: 5))
        capture("Wide delete confirmation")
        confirm("confirmDeleteCampaign")
        XCTAssertTrue(app.staticTexts["Choose a campaign"].waitForExistence(timeout: 10), "The detail column empties")
        XCTAssertFalse(app.buttons["campaign-cmp_retired"].exists)
        XCTAssertTrue(app.buttons["campaign-cmp_partners"].isHittable, "The list stays")
    }

    /// Open Duo geometry on the iPad host: list and detail side by side.
    func testCampaignsSplitInOpenDuoWindow() throws {
        XCUIDevice.shared.orientation = .landscapeLeft
        launch()
        guard app.frame.width > 867 else { throw XCTSkip("Run the open-width profile on the iPad simulator.") }
        for appearance in ["light", "dark"] {
            app.terminate()
            launch(["--duo-wide", "-fixtureAppearance", appearance])
            openCampaigns()
            capture("Wide campaigns \(appearance)")
            app.buttons["campaign-cmp_open_house"].tap()
            let review = app.buttons["reviewCampaign"]
            XCTAssertTrue(review.waitForExistence(timeout: 10))
            XCTAssertTrue(app.buttons["campaign-cmp_partners"].isHittable, "The list stays beside the detail")
            XCTAssertGreaterThan(review.frame.minX, app.buttons["campaign-cmp_partners"].frame.maxX, "Detail sits right of the list")
            capture("Wide campaign detail \(appearance)")
            review.tap()
            XCTAssertTrue(app.buttons["approveCampaign"].waitForExistence(timeout: 10))
            XCTAssertTrue(app.buttons["campaign-cmp_partners"].isHittable)
            capture("Wide approval \(appearance)")
            app.buttons["campaignSettings"].tap()
            XCTAssertTrue(app.switches["campaignSender-outreach"].waitForExistence(timeout: 10))
            capture("Wide campaign settings \(appearance)")
        }
    }
}
