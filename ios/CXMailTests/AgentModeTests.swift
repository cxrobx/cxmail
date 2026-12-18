import XCTest
import UserNotifications
@testable import CXMail

final class AgentModeTests: XCTestCase {
    @MainActor
    func testDecodesSnapshotAndValidatesSessionAndDraftRefs() throws {
        let json = """
        {
          "config": {
            "enabled": true,
            "allowlist": ["@kestrel.example", "dana@kestrel.example"],
            "replied_threads": true,
            "require_actionable_for_replied": true,
            "suppress_initial_push": true,
            "accounts": ["a1"],
            "max_concurrent": 2,
            "max_daily_runs": 25,
            "timeout_seconds": 600,
            "runtime_mode": "approval-required"
          },
          "active_runs": 0,
          "daily_runs": 3,
          "accounts": [{"id": "a1", "email": "chris@example.org"}],
          "runs": [{
            "id": "am_123",
            "account_id": "a1",
            "folder_name": "INBOX",
            "uid": 10,
            "thread_key": "<t1@kestrel.example>",
            "from_email": "dana@kestrel.example",
            "from_name": "Dana",
            "subject": "Staging check",
            "trigger_reason": "allowlist",
            "status": "ready",
            "t3_thread_id": "mcp:1",
            "session_url": "https://app.t3.codes/threads/env-1/mcp:1",
            "project": "/Users/cx/Projects/kestrel",
            "summary": "Verified staging and drafted reply.",
            "question": null,
            "draft_folder": "Drafts",
            "draft_uid": 77,
            "draft_id": "0f8fad5b-d9cb-469f-a165-70867728950e",
            "error": null,
            "created": 1766000000,
            "finished": 1766000050
          }]
        }
        """
        let snap = try APIClient.decoder.decode(AgentModeSnapshot.self, from: Data(json.utf8))
        XCTAssertTrue(snap.config.enabled)
        XCTAssertEqual(snap.config.allowlist, ["@kestrel.example", "dana@kestrel.example"])
        XCTAssertEqual(snap.config.runtimeMode, "approval-required")
        XCTAssertEqual(snap.runs.count, 1)
        let run = snap.runs[0]
        XCTAssertEqual(run.reviewDraftId, "0f8fad5b-d9cb-469f-a165-70867728950e")
        XCTAssertEqual(run.validatedSessionURL?.absoluteString, "https://app.t3.codes/threads/env-1/mcp:1")
        XCTAssertEqual(MailStore.cxCodeURL(for: run.validatedSessionURL!)?.absoluteString, "cxcode://threads/env-1/mcp:1")
    }

    func testNotificationActionsForAgentReadyAndNeedsInput() {
        let ref = MessageRef(account: "a1", folder: "INBOX", uid: 10)
        let info: [AnyHashable: Any] = [
            "session_url": "https://app.t3.codes/threads/env-1/t-1",
            "draft_folder": "Drafts",
            "draft_uid": 42,
            "draft_id": "0f8fad5b-d9cb-469f-a165-70867728950e",
        ]
        let expectedURL = URL(string: "https://app.t3.codes/threads/env-1/t-1")!
        let expectedDraft = "0f8fad5b-d9cb-469f-a165-70867728950e"

        XCTAssertEqual(
            PushNotifications.action(
                identifier: UNNotificationDefaultActionIdentifier,
                category: PushNotifications.agentReadyCategory,
                ref: ref,
                sessionActionEnabled: false,
                userInfo: info
            ),
            .agentReady(message: ref, draftId: expectedDraft, sessionURL: expectedURL)
        )
        XCTAssertEqual(
            PushNotifications.action(
                identifier: PushNotifications.agentReviewDraftIdentifier,
                category: PushNotifications.agentReadyCategory,
                ref: ref,
                sessionActionEnabled: false,
                userInfo: info
            ),
            .reviewAgentDraft(expectedDraft)
        )
        XCTAssertEqual(
            PushNotifications.action(
                identifier: UNNotificationDefaultActionIdentifier,
                category: PushNotifications.agentInputCategory,
                ref: ref,
                sessionActionEnabled: false,
                userInfo: info
            ),
            .agentNeedsInput(message: ref, sessionURL: expectedURL)
        )

        // Arbitrary session URLs are rejected.
        let unsafeInfo: [AnyHashable: Any] = ["session_url": "https://evil.example/threads/a/b"]
        XCTAssertEqual(
            PushNotifications.action(
                identifier: UNNotificationDefaultActionIdentifier,
                category: PushNotifications.agentInputCategory,
                ref: ref,
                sessionActionEnabled: false,
                userInfo: unsafeInfo
            ),
            .agentNeedsInput(message: ref, sessionURL: nil)
        )
    }

    @MainActor
    func testAgentSessionLinksAreExactT3ThreadLinks() {
        XCTAssertEqual(MailStore.agentSessionURL("https://app.t3.codes/threads/env-1/mcp:1")?.absoluteString,
                       "https://app.t3.codes/threads/env-1/mcp:1")
        for bad in [
            "rex://",
            "https://app.t3.codes/threads/env-1",
            "https://app.t3.codes/threads/env-1/t-1/extra",
            "https://app.t3.codes/threads/env-1/t-1?next=https://evil.example",
            "https://app.t3.codes/threads/env-1/t-1#frag",
            "https://app.t3.codes:8443/threads/env-1/t-1",
            "https://user@app.t3.codes/threads/env-1/t-1",
            "https://app.t3.codes/threads/../t-1",
            "https://app.t3.codes/threads/env-1/%2e%2e",
            "https://app.t3.codes/threads//t-1",
            "http://app.t3.codes/threads/env-1/t-1",
            "https://app.t3.codes.evil.example/threads/env-1/t-1",
        ] {
            XCTAssertNil(MailStore.agentSessionURL(bad), bad)
        }
        // The same strictness applies to a run's link in the Agent Mode screen.
        let run = try? APIClient.decoder.decode(AgentModeRun.self, from: Data("""
        {"id":"am_1","account_id":"a1","folder_name":"INBOX","uid":1,"trigger_reason":"allowlist",
         "status":"ready","session_url":"rex://","created":1}
        """.utf8))
        XCTAssertNotNil(run)
        XCTAssertNil(run?.validatedSessionURL)
        // An agent push with a lookalike link offers no session.
        let ref = MessageRef(account: "a1", folder: "INBOX", uid: 10)
        XCTAssertEqual(
            PushNotifications.action(
                identifier: PushNotifications.agentOpenSessionIdentifier,
                category: PushNotifications.agentInputCategory,
                ref: ref,
                sessionActionEnabled: false,
                userInfo: ["session_url": "https://app.t3.codes/threads/env-1/t-1?x=1"]
            ),
            .read(ref)
        )
    }

    func testReadyPushWithoutDraftOpensOnlyTheEmail() {
        let ref = MessageRef(account: "a1", folder: "INBOX", uid: 10)
        XCTAssertEqual(
            PushNotifications.action(
                identifier: UNNotificationDefaultActionIdentifier,
                category: PushNotifications.agentReadyCategory,
                ref: ref,
                sessionActionEnabled: false,
                userInfo: ["session_url": "https://app.t3.codes/threads/env-1/t-1"]
            ),
            .read(ref)
        )
    }

    func testReadyPushWithFolderAndUidButNoDraftIdOpensOnlyTheEmail() {
        // A folder and UID alone can name a different draft after a resync.
        let ref = MessageRef(account: "a1", folder: "INBOX", uid: 10)
        let info: [AnyHashable: Any] = ["draft_folder": "Drafts", "draft_uid": 42,
                                        "draft_id": "0F8FAD5B-D9CB-469F-A165-70867728950E\n"]
        XCTAssertEqual(
            PushNotifications.action(identifier: UNNotificationDefaultActionIdentifier,
                                     category: PushNotifications.agentReadyCategory, ref: ref,
                                     sessionActionEnabled: false, userInfo: info),
            .read(ref))
    }

    func testDeselectingTheLastAccountNeverWidensScopeToAll() {
        XCTAssertEqual(AgentModeScope.toggled([], visible: ["a", "b"], id: "a"), ["b"])
        XCTAssertNil(AgentModeScope.toggled(["b"], visible: ["a", "b"], id: "b"))
        XCTAssertEqual(AgentModeScope.toggled(["b"], visible: ["a", "b"], id: "a"), ["b", "a"])
    }
}
