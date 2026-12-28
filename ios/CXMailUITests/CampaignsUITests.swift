import XCTest

/// Campaigns run against in-process fiction-only fixtures. Nothing reaches a mini.
final class CampaignsUITests: XCTestCase {
    var app: XCUIApplication!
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
        XCTAssertGreaterThanOrEqual(button.frame.width, 43.99); XCTAssertGreaterThanOrEqual(button.frame.height, 43.99)
        XCTAssertLessThan(button.frame.maxX, app.buttons["Settings"].frame.minX + 1, "Campaigns sits left of the Settings gear")
        button.tap()
        XCTAssertTrue(app.buttons["campaignSettings"].appears(within: 10))
    }
    func back() {
        let button = app.buttons["BackButton"]
        XCTAssertTrue(button.appears(within: 5)); button.tap()
        XCTAssertTrue(app.navigationBars["Campaigns"].appears(within: 5), "Back on the list")
    }
    func enabled(_ element: XCUIElement, _ why: String = "", file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertTrue(element.appears(within: 10), file: file, line: line)
        let ready = XCTNSPredicateExpectation(predicate: NSPredicate(format: "enabled == true"), object: element)
        XCTAssertEqual(XCTWaiter.wait(for: [ready], timeout: 10), .completed, why, file: file, line: line)
    }
    func reads(_ identifier: String, _ text: String, file: StaticString = #filePath, line: UInt = #line) {
        let element = app.staticTexts[identifier].firstMatch
        _ = element.appears(within: 10)
        let done = XCTNSPredicateExpectation(predicate: NSPredicate(format: "label CONTAINS %@", text), object: element)
        XCTAssertEqual(XCTWaiter.wait(for: [done], timeout: 10), .completed, element.exists ? element.label : "missing", file: file, line: line)
    }
    func pop() {
        let button = app.buttons["BackButton"]
        XCTAssertTrue(button.appears(within: 5)); button.tap()
    }
    func confirm(_ identifier: String) {
        let button = app.buttons.matching(identifier: identifier).firstMatch
        XCTAssertTrue(button.appears(within: 5)); button.tap()
    }

    func testReadEveryEmailThenApprove() {
        launch(["--small-campaigns"])
        openCampaigns()
        XCTAssertFalse(app.buttons["openChat"].exists, "Mailbox actions must not leak through the Campaigns sheet")
        XCTAssertFalse(app.buttons["compose"].exists)
        XCTAssertTrue(app.buttons["campaignSection-review"].exists)
        capture("Campaigns list")
        app.buttons["campaign-cmp_gallery"].tap()
        reads("campaignStatus", "Waiting for your approval")
        reads("campaignHeadline", "4 emails would start")
        reads("campaignNote", "All 4 passed the email check.")
        let approve = app.buttons["approveCampaign"]
        enabled(approve, "Nothing stands in the way of approving")
        XCTAssertEqual(approve.label, "Approve 4 emails")
        XCTAssertGreaterThanOrEqual(approve.frame.height, 43.99)
        capture("Draft campaign")

        // Each email, finished, one after the other.
        reveal(app.buttons["campaignEmail-1"]); app.buttons["campaignEmail-1"].tap()
        reads("campaignTitle", "Northwind Studio")
        XCTAssertTrue(app.staticTexts["avery@northwind.example"].exists, "The address it goes to")
        reads("emailSubject-1", "A quick invitation for Northwind Studio")
        reads("emailEnding-1", "100 Example Avenue")
        reads("emailPosition", "Email 1 of 4")
        capture("Reading one email")
        for person in 2...4 { app.buttons["nextEmail"].tap(); reads("emailPosition", "Email \(person) of 4") }
        XCTAssertFalse(app.buttons["nextEmail"].exists)
        app.buttons["doneReading"].tap()
        XCTAssertTrue(approve.appears(within: 5), "Done goes back to the campaign, not to the email before")
        reveal(app.buttons["campaignEmail-4"])
        XCTAssertTrue(app.buttons["campaignEmail-4"].label.contains("Read"), app.buttons["campaignEmail-4"].label)
        reveal(app.staticTexts.containing(NSPredicate(format: "label CONTAINS %@", "Left out")).firstMatch)
        capture("Draft campaign after reading")

        approve.tap()
        XCTAssertTrue(app.staticTexts["Approve 4 emails?"].appears(within: 5))
        XCTAssertTrue(app.staticTexts["They go to Northwind Studio, Harbor & Pine, Lumen Works, and Fieldnote."].exists)
        capture("Approval question")
        app.buttons["cancelApproveCampaign"].tap()
        XCTAssertTrue(app.staticTexts["approveQuestion"].waitForNonExistence(timeout: 5))
        reads("campaignStatus", "Waiting for your approval")
        approve.tap(); confirm("confirmApproveCampaign")
        reads("campaignStatus", "Approved")
        reads("campaignHeadline", "4 emails go out")
        reads("campaignNote", "Nothing needs you.")
        XCTAssertTrue(approve.waitForNonExistence(timeout: 5), "Nothing left to approve")
        capture("Approved campaign")
    }

    func testStartDateHoldsAnApprovedCampaignUntilCleared() {
        launch()
        openCampaigns()
        app.buttons["campaign-cmp_open_house"].tap()
        reads("campaignHeadline", "as soon as you approve")
        reveal(app.buttons["campaignDetails"]); app.buttons["campaignDetails"].tap()
        let row = app.buttons["campaignStartDate"]
        reveal(row)
        XCTAssertTrue(row.label.contains("As soon as approved"), row.label)
        capture("Campaign details")
        row.tap()
        XCTAssertTrue(app.datePickers["campaignStartDatePicker"].appears(within: 5))
        capture("Start date picker")
        let save = app.buttons["saveCampaignStartDate"]
        XCTAssertTrue(save.isEnabled, "Tomorrow is preselected for a campaign without a date")
        save.tap()

        let tomorrow = Calendar.current.date(byAdding: .day, value: 1, to: Calendar.current.startOfDay(for: .now))!
        // The date itself, and the first weekday it can send on.
        var opens = tomorrow
        while Calendar.current.isDateInWeekend(opens) { opens = Calendar.current.date(byAdding: .day, value: 1, to: opens)! }
        let day = tomorrow.formatted(.dateTime.weekday(.wide).month(.wide).day())
        let sends = opens.formatted(.dateTime.weekday(.wide).month(.wide).day())
        let planned = NSPredicate(format: "label CONTAINS %@", day)
        XCTAssertEqual(XCTWaiter.wait(for: [XCTNSPredicateExpectation(predicate: planned, object: row)], timeout: 10), .completed,
                       "The row shows the saved day")
        pop()
        reads("campaignHeadline", sends)

        // The list row names the planned day while the draft still needs approval.
        back()
        let listRow = app.buttons["campaign-cmp_open_house"]
        let shortDay = opens.formatted(.dateTime.month(.abbreviated).day())
        let startsInList = NSPredicate(format: "label CONTAINS %@", "Starts \(shortDay)")
        XCTAssertEqual(XCTWaiter.wait(for: [XCTNSPredicateExpectation(predicate: startsInList, object: listRow)], timeout: 10), .completed,
                       "The list row shows the start date: \(listRow.label)")
        capture("List row with a start date")
        listRow.tap()

        let approve = app.buttons["approveCampaign"]
        enabled(approve)
        XCTAssertTrue(app.staticTexts.containing(NSPredicate(format: "label CONTAINS %@", "Nothing sends before \(sends)")).firstMatch.exists)
        approve.tap()
        XCTAssertTrue(app.staticTexts["approveQuestion"].appears(within: 5))
        XCTAssertGreaterThan(app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS %@", sends)).count, 0,
                             "The question names the day it starts")
        capture("Approval question with follow-ups")
        confirm("confirmApproveCampaign")
        reads("campaignStatus", "Approved")
        reads("campaignHeadline", sends)

        reveal(app.buttons["campaignDetails"]); app.buttons["campaignDetails"].tap()
        reveal(row); row.tap()
        confirm("clearCampaignStartDate")
        XCTAssertTrue(app.datePickers["campaignStartDatePicker"].waitForNonExistence(timeout: 10))
        pop()
        reads("campaignHeadline", "ready to go")
    }

    /// Away from the trailing edge, where the closed Duo's rail can overlap a row.
    private func hold(_ row: XCUIElement) {
        reveal(row)
        row.coordinate(withNormalizedOffset: CGVector(dx: 0.4, dy: 0.4)).press(forDuration: 1)
    }
    func testHoldingAnEmailPreviewsIt() {
        launch(["--small-campaigns", "--somebody-unnamed", "-fixtureAppearance", "dark"])
        openCampaigns()
        app.buttons["campaign-cmp_gallery"].tap()
        let row = app.buttons["campaignEmail-1"]
        hold(row)
        let open = app.buttons["Open email"].firstMatch
        XCTAssertTrue(open.appears(within: 5))
        reads("previewSubject", "A quick invitation for Northwind Studio")
        XCTAssertFalse(app.staticTexts["emailPosition"].exists, "Holding must not open the reader")
        capture("Holding an email")

        // Letting go without opening leaves it unread.
        app.window.coordinate(withNormalizedOffset: CGVector(dx: 0.03, dy: 0.03)).tap()
        XCTAssertTrue(open.waitForNonExistence(timeout: 5))
        XCTAssertTrue(row.appears(within: 5))
        XCTAssertFalse(row.label.contains("Read"), row.label)

        hold(row)
        XCTAssertTrue(open.appears(within: 5)); open.tap()
        reads("emailSubject-1", "A quick invitation for Northwind Studio")
        reads("emailPosition", "Email 1 of 4")
        pop()
        XCTAssertTrue(row.appears(within: 5))
        XCTAssertTrue(row.label.contains("Read"), row.label)

        // Nobody's name is known, so the address is the name and isn't said twice.
        hold(app.buttons["campaignEmail-3"])
        reads("previewSubject", "Lumen Works")
        XCTAssertFalse(app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS %@", "To: casey@")).firstMatch.exists)
        capture("Holding somebody unnamed")
    }
    func testHoldingAnEmailWithNewWordingShowsTheNewWords() {
        launch(["--small-campaigns", "--suggested-edit", "-fixtureAppearance", "dark"])
        openCampaigns()
        app.buttons["campaign-cmp_supper"].tap()
        hold(app.staticTexts["needWhy-2"])
        reads("previewBody", "the letterpress will be running")
        XCTAssertTrue(app.staticTexts["New wording, not used yet"].appears(within: 5))
        capture("Holding new wording")
    }
    func testHoldingAnEmailThatNeedsYouPreviewsItOpenDarkAndLarge() throws {
        try openDuo(.flat)
        launch(["--email-check", "-fixtureAppearance", "dark", "-UIPreferredContentSizeCategoryName", "UICTContentSizeCategoryXXXL"])
        openCampaigns()
        app.buttons["campaign-cmp_open_house"].tap()
        hold(app.staticTexts["needWhy-1"])
        XCTAssertTrue(app.buttons["Open email"].firstMatch.appears(within: 5))
        XCTAssertTrue(app.staticTexts["previewSubject"].appears(within: 5))
        XCTAssertTrue(app.staticTexts["On hold: the subject is too long"].exists)
        XCTAssertTrue(app.staticTexts["1 follow-up if no reply"].exists)
        capture("Holding an email that needs you")
    }

    func testHidingTheMailingAddress() {
        launch()
        openCampaigns()
        app.buttons["campaign-cmp_open_house"].tap()
        reveal(app.buttons["campaignDetails"]); app.buttons["campaignDetails"].tap()
        let row = app.switches["campaignMailingAddress"]
        reveal(row)
        XCTAssertEqual(row.value as? String, "1", "Shown unless someone hides it")
        capture("Mailing address shown")
        flip(row, to: "0")
        XCTAssertTrue(app.staticTexts.containing(NSPredicate(format: "label CONTAINS %@", "Your saved address isn’t deleted")).firstMatch.appears(within: 5))
        capture("Mailing address hidden")

        // A person's email reads as it will send.
        pop()
        reveal(app.buttons["campaignEmail-1"]); app.buttons["campaignEmail-1"].tap()
        reads("emailEnding-1", "won’t hear from us again")
        XCTAssertFalse(app.staticTexts.containing(NSPredicate(format: "label CONTAINS %@", "100 Example Avenue")).firstMatch.exists)
        capture("An email without the address")
    }

    func testAFailedMailingAddressChangeGoesBack() {
        launch(["--mailing-address-fails"])
        openCampaigns()
        app.buttons["campaign-cmp_open_house"].tap()
        reveal(app.buttons["campaignDetails"]); app.buttons["campaignDetails"].tap()
        let row = app.switches["campaignMailingAddress"]
        reveal(row)
        toggle(row)
        XCTAssertTrue(app.descendants(matching: .any)["campaignActionError"].firstMatch.appears(within: 10))
        reveal(row)
        XCTAssertEqual(row.value as? String, "1")
    }

    /// A Form row's switch: tap the control itself, not the middle of the label.
    private func toggle(_ row: XCUIElement) {
        let control = row.switches.firstMatch
        (control.exists ? control : row).tap()
    }
    private func flip(_ row: XCUIElement, to value: String) {
        toggle(row)
        let done = XCTNSPredicateExpectation(predicate: NSPredicate(format: "value == %@", value), object: row)
        XCTAssertEqual(XCTWaiter.wait(for: [done], timeout: 10), .completed)
    }

    func testHeldEmailSendsOnlyAfterConfirmation() {
        launch(["--email-check"])
        openCampaigns()
        app.buttons["campaign-cmp_open_house"].tap()
        reads("needWhy-1", "The subject is too long.")
        capture("Held emails on a campaign")
        let need = app.buttons["need-1"]
        reveal(need)
        XCTAssertGreaterThanOrEqual(need.frame.height, 43.99, "44 points, give or take rounding")
        need.tap()
        let choose = app.buttons["chooseForEmail"]
        XCTAssertTrue(choose.appears(within: 10))
        choose.tap()
        let send = app.buttons["sendAnyway"]
        XCTAssertTrue(send.appears(within: 5))
        capture("What should happen with a held email")
        send.tap()
        XCTAssertTrue(app.staticTexts["Send this email anyway?"].appears(within: 5))
        XCTAssertTrue(app.staticTexts["choiceQuestion"].exists, "Nothing is decided before the confirmation")
        capture("Send anyway confirmation")
        confirm("confirmSendAnyway")
        XCTAssertTrue(app.buttons["approveCampaign"].appears(within: 10), "Back on the campaign, which still needs its own approval")
        XCTAssertTrue(need.waitForNonExistence(timeout: 10), "Decided, so it stops asking")
        XCTAssertTrue(app.buttons["need-2"].exists, "The other one still waits")
        reveal(app.buttons["campaignDetails"]); app.buttons["campaignDetails"].tap()
        let counts = app.staticTexts["emailCheckCounts"]
        reveal(counts)
        XCTAssertTrue(counts.label.hasSuffix("38 passed · 1 held · 4 not checked yet · 1 sending anyway"), counts.label)
        // Released once, so there is nothing left to release.
        pop()
        reveal(app.buttons["campaignEmail-1"]); app.buttons["campaignEmail-1"].tap()
        reads("emailNote", "send this anyway")
        XCTAssertFalse(app.buttons["chooseForEmail"].exists)
    }

    /// Backing out of the confirmation leaves the email held.
    func testKeepHoldingChangesNothing() {
        launch(["--email-check"])
        openCampaigns()
        app.buttons["campaign-cmp_open_house"].tap()
        reveal(app.buttons["need-1"]); app.buttons["need-1"].tap()
        XCTAssertTrue(app.buttons["chooseForEmail"].appears(within: 10)); app.buttons["chooseForEmail"].tap()
        XCTAssertTrue(app.buttons["sendAnyway"].appears(within: 5)); app.buttons["sendAnyway"].tap()
        let question = app.staticTexts["Send this email anyway?"]
        XCTAssertTrue(question.appears(within: 5))
        // As a popover it has no cancel button: a tap beside it closes it.
        let keep = app.buttons["Keep holding"]
        if keep.exists { keep.tap() } else { app.window.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.96)).tap() }
        XCTAssertTrue(question.waitForNonExistence(timeout: 5))
        reveal(app.buttons["decideLater"]); app.buttons["decideLater"].tap()
        reads("needWhy-1", "Held by the email check.")
        reveal(app.buttons["campaignDetails"]); app.buttons["campaignDetails"].tap()
        reveal(app.staticTexts["emailCheckCounts"])
        XCTAssertTrue(app.staticTexts["emailCheckCounts"].label.hasSuffix("38 passed · 2 held · 4 not checked yet"), app.staticTexts["emailCheckCounts"].label)
    }

    /// Their first email is out, so a held follow-up can only be sent or left for later.
    func testAHeldFollowUpCanBeReleased() {
        launch(["--email-check"])
        openCampaigns()
        app.buttons["campaign-cmp_partners"].tap()
        let need = app.buttons["need-2"]
        reveal(need); need.tap()
        XCTAssertTrue(app.buttons["chooseForEmail"].appears(within: 10))
        XCTAssertFalse(app.buttons["editEmail"].exists)
        capture("A held follow-up")
        app.buttons["chooseForEmail"].tap()
        XCTAssertTrue(app.buttons["sendAnyway"].appears(within: 5))
        XCTAssertFalse(app.buttons["writeMyOwn"].exists); XCTAssertFalse(app.buttons["leaveOut"].exists)
        capture("What should happen with a held follow-up")
        app.buttons["sendAnyway"].tap(); confirm("confirmSendAnyway")
        XCTAssertTrue(need.waitForNonExistence(timeout: 10))
        reads("campaignStatus", "Sending")
    }

    func testNewPeopleAreNamedBeforeApproving() {
        launch(["--small-campaigns", "--added-people"])
        openCampaigns()
        app.buttons["campaign-cmp_supper"].tap()
        reads("campaignHeadline", "New people were added")
        let approve = app.buttons["approveCampaign"]
        enabled(approve)
        XCTAssertEqual(approve.label, "Approve 2 new people")
        reveal(app.buttons["campaignEmail-4"])
        XCTAssertTrue(app.buttons["campaignEmail-4"].label.contains("New"), app.buttons["campaignEmail-4"].label)
        XCTAssertFalse(app.buttons["campaignEmail-1"].label.contains("New"))
        capture("New people on an approved campaign")
        approve.tap()
        XCTAssertTrue(app.staticTexts["It adds Fieldnote and Quill Press. Everyone you approved before stays approved."].appears(within: 5))
        capture("Approving new people")
        confirm("confirmApproveCampaign")
        reads("campaignStatus", "Approved")
    }

    func testEditingOneHeldEmail() {
        launch(["--email-check"])
        openCampaigns()
        app.buttons["campaign-cmp_open_house"].tap()
        let need = app.buttons["need-1"]
        XCTAssertTrue(need.appears(within: 10))
        reveal(need); need.tap()
        XCTAssertTrue(app.buttons["chooseForEmail"].appears(within: 10))
        app.buttons["chooseForEmail"].tap()
        XCTAssertTrue(app.buttons["writeMyOwn"].appears(within: 5))
        app.buttons["writeMyOwn"].tap()
        let subject = app.descendants(matching: .any)["emailPart-company"]
        XCTAssertTrue(subject.appears(within: 10))
        let save = app.buttons["saveCampaignEmail"]
        XCTAssertFalse(save.isEnabled, "Nothing changed yet")
        capture("Your version")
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
        XCTAssertTrue(app.buttons["chooseForEmail"].appears(within: 10), "Back on their email, with nothing left to discard")
        reads("emailSubject-1", "everyone who works there")
    }

    func openNewWording() {
        launch(["--small-campaigns", "--suggested-edit"])
        openCampaigns()
        app.buttons["campaign-cmp_supper"].tap()
        reads("campaignStatus", "Approved")
        reads("campaignNote", "1 more is on hold.")
        reads("needWhy-2", "The old opening was too long")
        capture("Campaign with new wording waiting")
        let need = app.buttons["need-2"]
        reveal(need); need.tap()
        XCTAssertTrue(app.buttons["useSuggestion"].appears(within: 10))
    }
    func testNewWordingWaitsForADecision() {
        openNewWording()
        reads("emailBody-1", "the letterpress will be running")
        XCTAssertTrue(app.descendants(matching: .any)["whyItChanged"].firstMatch.exists)
        capture("New wording for one email")
        let old = app.buttons["showOldEmail"], bar = app.buttons["useSuggestion"]
        reveal(old)
        for _ in 0..<4 where old.frame.maxY > bar.frame.minY { app.window.swipeUp() }
        XCTAssertLessThanOrEqual(old.frame.maxY, bar.frame.minY, "The last row scrolls clear of the buttons")
        old.tap()
        reads("emailBody-1", "an afternoon of short demos")
        XCTAssertFalse(bar.exists, "Only the words on screen can be accepted")
        XCTAssertFalse(app.buttons["refuseSuggestion"].exists)
        capture("The old email")
        app.buttons["showNewEmail"].tap()
        reads("emailBody-1", "the letterpress will be running")

        // Refusing it is a question with answers, and changing it starts from the new words.
        app.buttons["refuseSuggestion"].tap()
        XCTAssertTrue(app.staticTexts["What should happen with Harbor & Pine?"].appears(within: 5))
        XCTAssertFalse(app.buttons["keepOldEmail"].exists, "The old one was held, so keeping it would send nothing")
        capture("What should happen with them")
        app.buttons["writeMyOwn"].tap()
        let opening = app.descendants(matching: .any)["emailPart-opening"]
        XCTAssertTrue(opening.appears(within: 10))
        XCTAssertTrue((opening.value as? String ?? "").contains("letterpress"), "Starts from the new wording")
        XCTAssertTrue(app.buttons["saveCampaignEmail"].isEnabled)
        capture("Your version of new wording")
        app.buttons["closeCampaignEmail"].tap()
        let use = app.buttons["useSuggestion"]
        XCTAssertTrue(use.appears(within: 10))
        use.tap()
        XCTAssertTrue(use.waitForNonExistence(timeout: 10))
        reads("campaignHeadline", "5 emails go out")
        reads("campaignNote", "Nothing needs you.")
        XCTAssertFalse(app.buttons["need-2"].exists, "Nothing waits any more")
    }
    /// The largest regular text size, in the dark: every decision can still be reached.
    func testDecisionsFitInDarkLargeText() {
        let look = ["-fixtureAppearance", "dark", "-UIPreferredContentSizeCategoryName", "UICTContentSizeCategoryXXXL"]
        launch(["--small-campaigns", "--suggested-edit", "--open-url", "cxmail://campaigns/cmp_supper"] + look)
        reads("campaignStatus", "Approved")
        capture("Large dark campaign")
        let need = app.buttons["need-2"]
        reveal(need); need.tap()
        XCTAssertTrue(app.buttons["useSuggestion"].appears(within: 10))
        capture("Large dark new wording")
        app.buttons["refuseSuggestion"].tap()
        XCTAssertTrue(app.staticTexts["choiceQuestion"].appears(within: 5))
        capture("Large dark question")
        reveal(app.buttons["backToEmail"]); app.buttons["backToEmail"].tap()
        XCTAssertTrue(app.staticTexts["choiceQuestion"].waitForNonExistence(timeout: 5))
        app.terminate()

        launch(["--small-campaigns", "--open-url", "cxmail://campaigns/cmp_gallery"] + look)
        let approve = app.buttons["approveCampaign"]
        enabled(approve)
        capture("Large dark draft")
        reveal(app.buttons["campaignDetails"])
        capture("Large dark draft, end of the list")
        app.buttons["campaignDetails"].tap()
        XCTAssertTrue(app.staticTexts["campaignTitle"].appears(within: 5))
        capture("Large dark details")
        pop()
        approve.tap()
        XCTAssertTrue(app.staticTexts["approveQuestion"].appears(within: 5))
        capture("Large dark approval question")
        reveal(app.buttons["cancelApproveCampaign"]); app.buttons["cancelApproveCampaign"].tap()
        XCTAssertTrue(app.staticTexts["approveQuestion"].waitForNonExistence(timeout: 5))
    }
    func testDecidingLaterThenLeavingOneOut() {
        openNewWording()
        app.buttons["refuseSuggestion"].tap()
        XCTAssertTrue(app.buttons["decideLater"].appears(within: 5))
        app.buttons["decideLater"].tap()
        reads("needWhy-2", "You turned down the new wording.")
        capture("Turned down for now")
        let need = app.buttons["need-2"]
        reveal(need); need.tap()
        XCTAssertTrue(app.buttons["refuseSuggestion"].appears(within: 10))
        app.buttons["refuseSuggestion"].tap()
        XCTAssertTrue(app.buttons["leaveOut"].appears(within: 5))
        app.buttons["leaveOut"].tap()
        XCTAssertTrue(app.staticTexts["Leave Harbor & Pine out?"].appears(within: 5))
        capture("Leave out confirmation")
        confirm("confirmLeaveOut")
        XCTAssertTrue(need.waitForNonExistence(timeout: 10))
        reads("campaignHeadline", "4 emails go out")
        let out = app.staticTexts.containing(NSPredicate(format: "label CONTAINS %@", "Left out. Gets nothing")).firstMatch
        reveal(out)
        capture("Someone left out")
    }

    func testCampaignStepOpensItsFullMessage() {
        launch()
        openCampaigns()
        app.buttons["campaign-cmp_open_house"].tap()
        reveal(app.buttons["campaignDetails"]); app.buttons["campaignDetails"].tap()
        reveal(app.buttons["campaignTemplate"]); app.buttons["campaignTemplate"].tap()
        let step = app.buttons["campaignStep-1"]
        reveal(step)
        step.tap()
        let body = app.staticTexts["campaignStepBody"]
        XCTAssertTrue(body.appears(within: 5))
        XCTAssertTrue(body.label.hasSuffix("Would a visit next Thursday work?\n\nMorgan"), "The whole message is shown")
        XCTAssertEqual(app.staticTexts["campaignStepSubject"].label, "A quick invitation for {{company}}")
        capture("Campaign step full message")
        pop()
        reveal(app.buttons["campaignStep-2"])
        pop()
        // Who was skipped and why, and what happened so far.
        reveal(app.buttons["campaignSkipped"]); app.buttons["campaignSkipped"].tap()
        XCTAssertTrue(app.staticTexts["frankie@orchard.example"].appears(within: 5))
        pop()
        reveal(app.buttons["campaignActivity"]); app.buttons["campaignActivity"].tap()
        XCTAssertTrue(app.staticTexts.containing(NSPredicate(format: "label CONTAINS %@", "Created")).firstMatch.appears(within: 5))
    }

    func testChangedCampaignReloadsInsteadOfResendingStaleFingerprints() {
        launch(["--campaign-changed", "--open-url", "cxmail://campaigns/cmp_open_house/approve"])
        let approve = app.buttons["approveCampaign"]
        enabled(approve)
        approve.tap(); confirm("confirmApproveCampaign")
        XCTAssertTrue(app.descendants(matching: .any)["campaignChanged"].firstMatch.appears(within: 10))
        reads("campaignStatus", "Waiting for your approval")
        capture("Changed after opening")
        enabled(approve, "The new version can be reviewed and approved")
        approve.tap(); confirm("confirmApproveCampaign")
        reads("campaignStatus", "Approved")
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
        reads("campaignStatus", "Sending")
        actions.tap()
        let stop = app.buttons["Stop campaign…"]
        XCTAssertTrue(stop.appears(within: 5)); stop.tap()
        XCTAssertTrue(app.staticTexts["Stop this campaign?"].appears(within: 5))
        capture("Stop confirmation")
        XCTAssertEqual(app.staticTexts["campaignStatus"].label, "Sending", "Nothing stops before the destructive confirmation")
        confirm("confirmStopCampaign")
        reads("campaignStatus", "Stopped")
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
            XCTAssertTrue(app.buttons["campaignSection-stopped"].exists, "A Stopped section")
            reveal(app.buttons["campaign-cmp_workshop"])
            XCTAssertTrue(app.buttons["campaignSection-completed"].exists, "A separate Completed section")
            XCTAssertFalse(app.staticTexts["Finished"].exists, "Nothing reads Finished any more")
            capture("Campaign sections \(appearance)")
            app.terminate()
        }
    }

    /// Any section folds from its header, keeps its count, and stays folded next time.
    func testCampaignSectionsFoldAndStayFolded() {
        launch()
        openCampaigns()
        let review = app.buttons["campaignSection-review"], active = app.buttons["campaignSection-active"]
        let draft = app.buttons["campaign-cmp_open_house"], partners = app.buttons["campaign-cmp_partners"]
        XCTAssertTrue(draft.appears(within: 5), "Sections start open")
        XCTAssertEqual(review.value as? String, "Expanded")
        XCTAssertGreaterThanOrEqual(review.frame.height, 43.99)
        let label = review.label
        capture("Sections open")

        review.tap()
        XCTAssertTrue(draft.waitForNonExistence(timeout: 5), "The section folds")
        XCTAssertEqual(review.value as? String, "Collapsed")
        XCTAssertEqual(review.label, label, "A folded section still says how many it holds")
        XCTAssertTrue(partners.exists, "Other sections stay open")
        active.tap()
        XCTAssertTrue(partners.waitForNonExistence(timeout: 5))
        capture("Two sections folded")

        app.terminate()
        app.launchArguments = ["--uitesting"]
        app.start()
        openCampaigns()
        XCTAssertEqual(review.value as? String, "Collapsed", "Remembered after a restart")
        XCTAssertFalse(draft.exists)
        review.tap()
        XCTAssertTrue(draft.appears(within: 5), "And opens again")
        XCTAssertFalse(partners.exists)
    }

    func testCampaignSectionsFoldOnOpenDuo() throws { try openDuo(.flat); testCampaignSectionsFoldAndStayFolded() }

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
        XCTAssertTrue(app.staticTexts["campaignStatus"].exists, "Nothing is deleted before the confirmation")
        confirm("confirmDeleteCampaign")
        XCTAssertTrue(app.buttons["campaignSettings"].appears(within: 10), "Back on the list")
        let gone = XCTNSPredicateExpectation(predicate: NSPredicate(format: "exists == false"), object: draft)
        XCTAssertEqual(XCTWaiter.wait(for: [gone], timeout: 10), .completed, "The deleted draft left the list")
        XCTAssertTrue(app.buttons["campaign-cmp_partners"].exists, "Other campaigns stay")
        capture("List after delete")

        // A completed campaign that sent mail offers no actions at all, so no Delete.
        reveal(app.buttons["campaign-cmp_workshop"])
        app.buttons["campaign-cmp_workshop"].tap()
        reads("campaignStatus", "Finished")
        XCTAssertFalse(app.buttons["campaignActions"].exists, "Nothing to stop or delete once mail went out")
    }

    func testEmptyCampaigns() {
        launch(["--no-campaigns", "--open-url", "cxmail://campaigns"])
        XCTAssertTrue(app.staticTexts["No campaigns"].appears(within: 10))
        capture("No campaigns")
    }

    // The open phone shows Campaigns in a sheet, 653pt wide. The Actions menu works there too, but each
    // time it opens or closes XCTest waits a minute for an animation, so the closed tests cover it.
    func testApproveCampaignOnOpenDuo() throws { try openDuo(.flat); testReadEveryEmailThenApprove() }
}
