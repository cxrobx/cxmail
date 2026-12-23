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

    /// Taps until the field has the keyboard, then types. `appears` is quick enough that a tap can
    /// land while the sheet is still sliding in, and miss.
    func enter(_ text: String) {
        for _ in 0..<3 where !hasFocus {
            tap()
            let deadline = Date().addingTimeInterval(2)
            while !hasFocus, Date() < deadline { usleep(100_000) }
        }
        typeText(text)
    }
    private var hasFocus: Bool { value(forKey: "hasKeyboardFocus") as? Bool ?? false }
}

extension XCUIApplication {
    /// Launches, then lets each step wait at most 10 seconds for the app's animations to end. XCTest
    /// allows a minute and sometimes misses the end: nine such waits in a row ended a run (2026-12-23).
    /// Launching keeps the minute, since a busy Mac can need it.
    func start() {
        limitWaits(to: 60)
        launch()
        limitWaits(to: 10)
    }
    private func limitWaits(to seconds: Double) {
        guard let symbol = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "_XCTSetApplicationStateTimeout") else { return }
        unsafeBitCast(symbol, to: (@convention(c) (Double) -> Void).self)(seconds)
    }
}
