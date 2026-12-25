import XCTest

/// Campaigns run against in-process fiction-only fixtures. Nothing reaches a mini.
final class CampaignsUITests: XCTestCase {
    var app: XCUIApplication!
    let stepsDigest = String(repeating: "3f", count: 32)
    override func setUpWithError() throws { continueAfterFailure = false; try closeDuo() }
    func launch(_ extra: [String] = []) {
        app = XCUIApplication()
        app.launchArguments = ["--uitesting", "--reset"] + extra
        app.start()
    }
    func capture(_ name: String) {
        let shot = XCTAttachment(screenshot: duoScreen.screenshot()); shot.name = name; shot.lifetime = .keepAlways; add(shot)
    }
    func reveal(_ element: XCUIElement, file: StaticString = #filePath, line: UInt = #line) {
        // Form rows are lazy: scroll until the row exists, then until it is on screen.
        _ = element.appears(within: 1)
        for _ in 0..<16 where !element.isOnScreen { app.window.swipeUp() }
        XCTAssertTrue(element.exists, "\(element) never appeared", file: file, line: line)
        XCTAssertTrue(element.isHittable, "\(element) is not reachable", file: file, line: line)
    }
    func openCampaigns() {
        let button = app.buttons["campaigns"]
        if !button.appears(within: 10), app.buttons["showInbox"].exists { app.buttons["showInbox"].tap() }
        XCTAssertTrue(button.appears(within: 5))
        XCTAssertGreaterThanOrEqual(button.frame.width, 44); XCTAssertGreaterThanOrEqual(button.frame.height, 44)
        XCTAssertLessThan(button.frame.maxX, app.buttons["Settings"].frame.minX + 1, "Campaigns sits left of the Settings gear")
        button.tap()
        XCTAssertTrue(app.buttons["campaignSettings"].appears(within: 10))
    }
    func back() {
        let button = app.buttons["BackButton"]
        XCTAssertTrue(button.appears(within: 5)); button.tap()
        XCTAssertTrue(app.navigationBars["Campaigns"].appears(within: 5), "Back on the list")
    }
    func confirm(_ identifier: String) {
        let button = app.buttons.matching(identifier: identifier).firstMatch
        XCTAssertTrue(button.appears(within: 5)); button.tap()
    }

    func testOpenFromMailboxReviewSamplesAndApprove() {
        launch()
        let entry = app.buttons["campaigns"]
        XCTAssertTrue(entry.appears(within: 10) || app.buttons["showInbox"].exists)
        openCampaigns()
        XCTAssertFalse(app.buttons["openChat"].exists, "Mailbox actions must not leak through the Campaigns sheet")
        XCTAssertFalse(app.buttons["compose"].exists)
        XCTAssertTrue(app.staticTexts["Needs review"].exists)
        XCTAssertTrue(app.staticTexts["1 sending account · postal address set"].exists)
        capture("Campaigns list")
        app.buttons["campaign-cmp_open_house"].tap()
        let review = app.buttons["reviewCampaign"]
        XCTAssertTrue(review.appears(within: 10))
        XCTAssertTrue(app.staticTexts["Needs approval"].exists)
        capture("Campaign detail needing approval")
        review.tap()
        let approve = app.buttons["approveCampaign"]
        XCTAssertTrue(approve.appears(within: 10))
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
        reveal(app.staticTexts["fingerprint-list"])
        capture("Approval fingerprints")
        approve.tap()
        XCTAssertTrue(app.staticTexts["Approve and start sending?"].appears(within: 5))
        capture("Approval confirmation")
        confirm("confirmApproveCampaign")
        let status = app.staticTexts["Approved"]
        XCTAssertTrue(status.appears(within: 10), "Approval returns to the refreshed detail")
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
        XCTAssertTrue(app.datePickers["campaignStartDatePicker"].appears(within: 5))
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
        XCTAssertTrue(starts.appears(within: 10))
        XCTAssertTrue(app.staticTexts.containing(planned).firstMatch.exists, "The approval screen names the start date")
        let approve = app.buttons["approveCampaign"]
        let enabled = XCTNSPredicateExpectation(predicate: NSPredicate(format: "enabled == true"), object: approve)
        XCTAssertEqual(XCTWaiter.wait(for: [enabled], timeout: 10), .completed)
        approve.tap(); confirm("confirmApproveCampaign")

        let shortDay = tomorrow.formatted(.dateTime.month(.abbreviated).day())
        let status = app.staticTexts["Scheduled · \(shortDay)"]
        XCTAssertTrue(status.appears(within: 10), "Approved with a future start reads as Scheduled")
        capture("Scheduled campaign")

        reveal(row); row.tap()
        confirm("clearCampaignStartDate")
        XCTAssertTrue(app.staticTexts["Approved"].appears(within: 10), "Clearing lets it send as soon as approved")
    }

    func testHeldEmailSendsOnlyAfterConfirmation() {
        launch(["--email-check"])
        openCampaigns()
        app.buttons["campaign-cmp_open_house"].tap()
        let counts = app.staticTexts["emailCheckCounts"]
        reveal(counts)
        XCTAssertEqual(counts.label, "38 passed · 2 held · 4 not checked yet")
        XCTAssertTrue(app.staticTexts["Held emails don’t send. Emails not checked yet wait for the next check."].exists)
        capture("Email check on a campaign")

        // The approval screen shows the same thing, and releasing one there keeps you there.
        let review = app.buttons["reviewCampaign"]
        if !review.isOnScreen { app.window.swipeDown() }
        review.tap()
        XCTAssertTrue(app.buttons["approveCampaign"].appears(within: 10))
        reveal(counts)
        let send = app.buttons["sendAnyway-1"]
        reveal(send)
        XCTAssertGreaterThanOrEqual(send.frame.height, 43.99, "44 points, give or take rounding")
        capture("Email check before approval")
        send.tap()
        XCTAssertTrue(app.staticTexts["Send this email anyway?"].appears(within: 5))
        capture("Send anyway confirmation")
        XCTAssertTrue(app.staticTexts["checkedEmailReason-1"].label.hasPrefix("The subject"), "Nothing changes before the confirmation")
        confirm("confirmSendAnyway")
        let released = XCTNSPredicateExpectation(predicate: NSPredicate(format: "label BEGINSWITH %@", "You chose to send this anyway."),
                                                 object: app.staticTexts["checkedEmailReason-1"])
        XCTAssertEqual(XCTWaiter.wait(for: [released], timeout: 10), .completed)
        XCTAssertFalse(send.exists, "It is already released")
        XCTAssertEqual(counts.label, "38 passed · 1 held · 4 not checked yet · 1 sending anyway")
        XCTAssertTrue(app.buttons["approveCampaign"].exists, "The campaign itself still needs approval")
        capture("Released email")
    }

    func testEditingOneHeldEmail() {
        launch(["--email-check"])
        openCampaigns()
        app.buttons["campaign-cmp_open_house"].tap()
        let edit = app.buttons["editEmail-1"]
        reveal(edit)
        XCTAssertGreaterThanOrEqual(edit.frame.height, 43.99, "44 points, give or take rounding")
        edit.tap()
        let subject = app.descendants(matching: .any)["emailPart-company"]
        XCTAssertTrue(subject.appears(within: 10))
        let save = app.buttons["saveCampaignEmail"]
        XCTAssertFalse(save.isEnabled, "Nothing changed yet")
        capture("Edit one email")
        subject.enter(" and everyone who works there")
        XCTAssertTrue(save.isEnabled)
        // Leaving with typed text asks first.
        app.buttons["closeCampaignEmail"].tap()
        let question = app.staticTexts["Discard your changes?"]
        XCTAssertTrue(question.appears(within: 5))
        // As a popover it has no Keep editing button: a tap beside it, above the keyboard, closes it.
        let keep = app.buttons["Keep editing"]
        if keep.exists { keep.tap() }
        else { app.window.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.4)).tap() }
        XCTAssertTrue(question.waitForNonExistence(timeout: 5))
        save.tap()
        let stopped = app.descendants(matching: .any)["savedButStopped"]
        XCTAssertTrue(stopped.appears(within: 10), "A held email stays open, with the reason")
        capture("Saved but held")
        app.buttons["closeCampaignEmail"].tap()
        XCTAssertTrue(edit.appears(within: 10), "Back on the campaign, with nothing left to discard")
    }

    func testSuggestedEditWaitsForADecision() {
        launch(["--suggested-edit"])
        openCampaigns()
        capture("Campaign with a suggested edit in the list")
        app.buttons["campaign-cmp_open_house"].tap()
        let row = app.buttons["suggestedEdit-2"]
        reveal(row)
        capture("Suggested edits on a campaign")
        row.tap()
        let use = app.buttons["useSuggestion"]
        XCTAssertTrue(app.navigationBars["Suggested edit"].appears(within: 10))
        capture("Suggested edit, now and suggested")
        reveal(use)
        XCTAssertTrue(app.buttons["changeSuggestion"].exists && app.buttons["discardSuggestion"].exists)
        app.buttons["changeSuggestion"].tap()
        let back = app.buttons["backToSuggestion"]
        XCTAssertTrue(back.waitForExistence(timeout: 5), "Changing it is never a dead end")
        capture("Changing a suggested edit")
        back.tap()
        XCTAssertTrue(use.waitForExistence(timeout: 5))
        reveal(use)
        use.tap()
        XCTAssertTrue(app.navigationBars["Suggested edit"].waitForNonExistence(timeout: 10), "Decided, so the sheet closes")
        XCTAssertTrue(row.waitForNonExistence(timeout: 10), "Nothing waits any more")
    }

    func testCampaignStepOpensItsFullMessage() {
        launch()
        openCampaigns()
        app.buttons["campaign-cmp_open_house"].tap()
        XCTAssertTrue(app.buttons["reviewCampaign"].appears(within: 10))
        let step = app.buttons["campaignStep-1"]
        reveal(step)
        step.tap()
        let body = app.staticTexts["campaignStepBody"]
        XCTAssertTrue(body.appears(within: 5))
        XCTAssertTrue(body.label.hasSuffix("Would a visit next Thursday work?\n\nMorgan"), "The whole message is shown, not the four-line preview")
        XCTAssertEqual(app.staticTexts["campaignStepSubject"].label, "A quick invitation for {{company}}")
        capture("Campaign step full message")
        let backButton = app.buttons["BackButton"]
        XCTAssertTrue(backButton.appears(within: 5)); backButton.tap()
        let next = app.buttons["campaignStep-2"]
        reveal(next)
    }
    func testChangedCampaignReloadsInsteadOfResendingStaleFingerprints() {
        launch(["--campaign-changed", "--open-url", "cxmail://campaigns/cmp_open_house/approve"])
        let approve = app.buttons["approveCampaign"]
        XCTAssertTrue(approve.appears(within: 10))
        let enabled = NSPredicate(format: "enabled == true")
        XCTAssertEqual(XCTWaiter.wait(for: [XCTNSPredicateExpectation(predicate: enabled, object: approve)], timeout: 10), .completed)
        approve.tap(); confirm("confirmApproveCampaign")
        XCTAssertTrue(app.staticTexts["campaignChanged"].appears(within: 10))
        capture("Changed after opening")
        XCTAssertEqual(XCTWaiter.wait(for: [XCTNSPredicateExpectation(predicate: enabled, object: approve)], timeout: 10), .completed,
                       "The new version can be reviewed and approved")
        approve.tap(); confirm("confirmApproveCampaign")
        XCTAssertTrue(app.staticTexts["Approved"].appears(within: 10))
    }

    func testSettingsSwitchesAndPostalAddress() {
        launch()
        openCampaigns()
        app.buttons["campaignSettings"].tap()
        let work = app.switches["campaignSender-work"]
        XCTAssertTrue(work.appears(within: 10))
        XCTAssertEqual(work.value as? String, "0")
        // SwiftUI exposes the whole labeled row as the switch. Tap its trailing control.
        work.coordinate(withNormalizedOffset: CGVector(dx: 0.92, dy: 0.5)).tap()
        let on = XCTNSPredicateExpectation(predicate: NSPredicate(format: "value == '1'"), object: work)
        XCTAssertEqual(XCTWaiter.wait(for: [on], timeout: 5), .completed)
        let outreach = app.switches["campaignSender-outreach"]
        outreach.coordinate(withNormalizedOffset: CGVector(dx: 0.92, dy: 0.5)).tap()
        let notice = app.staticTexts["campaignSenderNotice"]
        XCTAssertTrue(notice.appears(within: 5), "Switching a sender off reports paused campaigns")
        XCTAssertTrue(notice.label.contains("1 active campaign was paused"))
        XCTAssertEqual(outreach.value as? String, "0")
        capture("Campaign settings after switching")
        let save = app.buttons["savePostalAddress"]
        XCTAssertFalse(save.isEnabled, "Nothing to save yet")
        let field = app.textViews["postalAddress"].exists ? app.textViews["postalAddress"] : app.textFields["postalAddress"]
        reveal(field)
        field.enter("\nAttn: Studio desk")
        XCTAssertTrue(save.isEnabled)
        capture("Editing postal address")
        save.tap()
        let saved = XCTNSPredicateExpectation(predicate: NSPredicate(format: "enabled == false"), object: save)
        XCTAssertEqual(XCTWaiter.wait(for: [saved], timeout: 5), .completed)
    }

    func testStopNeedsDestructiveConfirmation() {
        launch(["--open-url", "cxmail://campaigns/cmp_partners"])
        let actions = app.buttons["campaignActions"]
        XCTAssertTrue(actions.appears(within: 10))
        XCTAssertTrue(app.staticTexts["Sending"].appears(within: 10))
        actions.tap()
        let stop = app.buttons["Stop campaign…"]
        XCTAssertTrue(stop.appears(within: 5)); stop.tap()
        XCTAssertTrue(app.staticTexts["Stop this campaign?"].appears(within: 5))
        capture("Stop confirmation")
        XCTAssertTrue(app.staticTexts["Sending"].exists, "Nothing stops before the destructive confirmation")
        confirm("confirmStopCampaign")
        XCTAssertTrue(app.staticTexts["Stopped"].appears(within: 10))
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
        XCTAssertTrue(actions.appears(within: 10)); actions.tap()
        XCTAssertTrue(app.buttons["Stop campaign…"].appears(within: 5))
        XCTAssertFalse(app.buttons["Delete campaign…"].exists, "A campaign with sends keeps its history")
        // A tap outside a menu only dismisses it.
        app.window.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap()
        let closed = XCTNSPredicateExpectation(predicate: NSPredicate(format: "exists == false"), object: app.buttons["Stop campaign…"])
        XCTAssertEqual(XCTWaiter.wait(for: [closed], timeout: 5), .completed)
        back()

        // The never-approved draft can be deleted, only after the destructive confirmation.
        let draft = app.buttons["campaign-cmp_open_house"]
        XCTAssertTrue(draft.appears(within: 10)); draft.tap()
        XCTAssertTrue(actions.appears(within: 10)); actions.tap()
        let delete = app.buttons["Delete campaign…"]
        XCTAssertTrue(delete.appears(within: 5)); delete.tap()
        XCTAssertTrue(app.staticTexts["Delete this campaign?"].appears(within: 5))
        XCTAssertTrue(app.staticTexts["It never sent anything, so nothing is lost but the draft."].exists)
        capture("Delete confirmation")
        XCTAssertTrue(app.buttons["reviewCampaign"].exists, "Nothing is deleted before the confirmation")
        confirm("confirmDeleteCampaign")
        XCTAssertTrue(app.buttons["campaignSettings"].appears(within: 10), "Back on the list")
        let gone = XCTNSPredicateExpectation(predicate: NSPredicate(format: "exists == false"), object: draft)
        XCTAssertEqual(XCTWaiter.wait(for: [gone], timeout: 10), .completed, "The deleted draft left the list")
        XCTAssertTrue(app.buttons["campaign-cmp_partners"].exists, "Other campaigns stay")
        capture("List after delete")

        // A completed campaign that sent mail offers no actions at all, so no Delete.
        reveal(app.buttons["campaign-cmp_workshop"])
        app.buttons["campaign-cmp_workshop"].tap()
        XCTAssertTrue(app.staticTexts["Completed"].appears(within: 10))
        XCTAssertFalse(app.buttons["campaignActions"].exists, "Nothing to stop or delete once mail went out")
    }

    func testEmptyCampaigns() {
        launch(["--no-campaigns", "--open-url", "cxmail://campaigns"])
        XCTAssertTrue(app.staticTexts["No campaigns"].appears(within: 10))
        capture("No campaigns")
    }

    // The open phone shows Campaigns in a sheet, 653pt wide. The Actions menu works there too, but each
    // time it opens or closes XCTest waits a minute for an animation, so the closed tests cover it.
    func testApproveCampaignOnOpenDuo() throws { try openDuo(.flat); testOpenFromMailboxReviewSamplesAndApprove() }
}
