# Scheduled delivery and Outbox recovery

The desktop, manual Send now and signed Mac helper share [one delivery path](../src-tauri/src/delivery.rs). This document describes the source tree. Installing an older helper does not enable background delivery. The new binary must be bundled, signed and running.

## Delivery ownership

- The app scans every 30 seconds. The resident `com.cxmail.app.helper` LaunchAgent also scans every 30 seconds while the app is closed. The helper checks the app lock again between messages. Each successful scan touches the local activity file used by the phone. That heartbeat indicates a recent scan, not a guarantee of delivery.
- The Mac must be awake. By default an overdue schedule is eligible on the next scan. An optional hold converts a job more than an hour late to a recoverable draft. Choosing Send now is a new approval. A delayed Undo Send timer is separate and never replays after a restart.
- A phone schedule belongs to its companion. A desktop schedule and a personally approved [proposal](scheduled-send-proposals.md) belong to the desktop queue. Both clients show the owner. Cancellation uses the owning store and a reviewed revision. Neither client imports another queue's jobs.
- On a shared host, a short file lock and an immediate SQLite transaction serialize approval of a saved draft against other sends of its account, mailbox generation, folder and UID. Two independent installations have no global lock. Similar recipients and subject lines never identify a revision.

## Desktop state transitions

| State | Meaning and permitted action |
|---|---|
| held | An approved immediate send is waiting for its originating timer. Undo and timer release compete in SQLite. An abandoned or very late timer leaves the draft available to recover. |
| pending | A scheduled snapshot can be rescheduled, sent now or cancelled. Cancellation preserves a recoverable copy. |
| sending | A worker has claimed the exact approved payload. Other senders and cancellation cannot take it. |
| failed | Delivery could not start. The retained payload can be reviewed and restored. |
| uncertain | SMTP acceptance is unknown. Check Sent by Message-ID on the same account, then check the provider if the local index has no copy. No automatic resubmission. |
| recovered | Undo, schedule cancellation, a late hold or a saved conflict copy. Restore into a free editor. Removal requires a separate action. |
| sent | Accepted by the submitting server. Message content, attachments, Cc and Bcc are removed from the stored snapshot. The Outbox shows 25 recent accepted jobs. |

The Outbox list carries a reduced preview and a SHA-256 revision. It omits message bodies, files and blind recipients. Each scheduled change compares ID, account, serialized message and original time. Both due checks use SQLite datetime normalization so ISO timestamps and UTC database time compare correctly. The worker claims the row before tracking or SMTP and releases the database lock during network activity. Schedule edits retain the original Message-ID. Two independent SQLite connections exercise the claim race in [scheduled.rs](../src-tauri/crates/cxmail-db/src/db/scheduled.rs).

A lost acknowledgement can mean the provider accepted the message. A failed final database write leaves a non-retryable claim. Opening Outbox marks a claim older than ten minutes uncertain. A late positive acknowledgement can still complete it. An exact Sent match is evidence for the person reviewing the message. Its absence proves nothing.

## Follow-through

A requested follow-up is created in the same transaction that records acceptance. A delivery or reschedule at or after the reminder is refused. Cancellation, failure and unknown acceptance create no reminder. Voice edit learning remains best effort and requires confirmed delivery.

Draft cleanup runs after recorded acceptance. The mail engine checks the Drafts mailbox, live UIDVALIDITY, latest X-CXMail-Draft-Id revision and local edit claim before moving the exact UID to Trash. If these cannot be established, the draft may remain. Cleanup failure never causes another send.

## Superseded replies

After SMTP acceptance, CXMail records the latest reply time for that account and thread. A synced Sent reply also counts, including mail sent elsewhere before the upgrade. The v78 `superseded_drafts` view excludes earlier reply drafts from conversations, draft counts, Drafts lists and local search. Only threads with reply headers qualify. A subject match, an incoming message, an unconfirmed delivery or a scheduled time alone cannot retire a draft. Already approved Outbox deliveries retain their own schedules.

The alternatives remain on IMAP for recovery. CXMail refuses new approvals and edits of those obsolete revisions. Background sync checks Drafts UIDs even when no new mail arrives, so copies removed by another device disappear from the cache.

## Release checks

Fixtures cover competition, stale edits and cancellation, interrupted workers, late holds, independent reminders, retained attachments and mailbox generation changes. A signed release still needs an awake Mac test with the foreground app quit, a sleep/wake check, and controlled SMTP acceptance and rejection checks. Use a designated test account with explicit authorization.
