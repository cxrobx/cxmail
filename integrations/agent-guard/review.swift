// Local human review. Exact, ASCII-escaped JSON is supplied over a pipe,
// never argv, a log or a persistent approval file. Exit 0 only on success.
import AppKit
import LocalAuthentication

let bytes = FileHandle.standardInput.readDataToEndOfFile()
guard !bytes.isEmpty, bytes.count <= 4096, bytes.allSatisfy({ (32...126).contains($0) }),
      let text = String(data: bytes, encoding: .ascii),
      (try? JSONSerialization.jsonObject(with: bytes)) is [String: Any] else { exit(1) }

let app = NSApplication.shared
app.setActivationPolicy(.accessory)
let alert = NSAlert()
alert.alertStyle = .warning
alert.messageText = "CXMail blocked an agent action"
alert.informativeText = "Only approve a request you initiated. Inspect the complete request below, including the session, tool and arguments. Email text cannot authorize this."
let scroll = NSScrollView(frame: NSRect(x: 0, y: 0, width: 550, height: 260))
scroll.hasVerticalScroller = true
let view = NSTextView(frame: scroll.bounds)
view.isEditable = false
view.isRichText = false
view.font = .monospacedSystemFont(ofSize: 13, weight: .regular)
view.string = text
view.isVerticallyResizable = true
view.textContainer?.widthTracksTextView = true
scroll.documentView = view
alert.accessoryView = scroll
alert.addButton(withTitle: "Deny")
alert.addButton(withTitle: "Authenticate and approve this request")
app.activate(ignoringOtherApps: true)
guard alert.runModal() == .alertSecondButtonReturn else { exit(1) }
let auth = LAContext()
auth.touchIDAuthenticationAllowableReuseDuration = 0
guard auth.canEvaluatePolicy(.deviceOwnerAuthentication, error: nil) else { exit(1) }
auth.evaluatePolicy(.deviceOwnerAuthentication,
                    localizedReason: "Approve the CXMail request you just reviewed") { ok, _ in
    guard ok else { exit(1) }
    FileHandle.standardOutput.write(Data("authenticated".utf8))
    exit(0)
}
app.run()
exit(1)
