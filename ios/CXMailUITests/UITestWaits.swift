import XCTest

extension XCUIElement {
    /// `waitForExistence(timeout:)` first looks after about a second, even when the element is
    /// already on screen. Across the 186 iPhone tests that added almost four minutes
    /// (2026-12-22). This looks right away and only then waits.
    /// For "must never appear" checks keep `XCTAssertFalse(x.waitForExistence(timeout:))`: an
    /// element that is still animating away would fail an immediate look.
    func appears(within timeout: TimeInterval) -> Bool {
        exists || waitForExistence(timeout: timeout)
    }

    /// For scroll loops: is the row there and tappable now? A lazy row that is off screen doesn't
    /// exist yet, so waiting for it only delays the next swipe. Swipes already wait for idle.
    var isOnScreen: Bool { exists && isHittable }
}
