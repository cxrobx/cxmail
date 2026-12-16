# CXMail implementation and verification

14 December 2026 · Signed Mac and iPhone builds

## A shorter path from request to reply

![Needs You with an example approval request](after-queue.png)

The screenshot uses fictional messages in the React app with a simulated mail backend. Needs You separates requests, waiting threads, and personal promises. Open a source, correct a date, draft a response or mark the item done with Undo. The optional briefing sees the same items without opening them. The start view and reading controls live in Settings. Folders, inbox groups, views and scoped searches can be pinned.

A decision shortcut prepares editable prose. Thread checks compare a reviewed suggestion against the local messages again before delivery. Drafts are excluded from the comparison. Arrivals the Mac has not yet synced cannot be detected. “What changed since my reply?” presents excerpts from the originals. It uses simple text matching and makes no claim that every change was detected.

Waiting includes sent-only conversations. A follow-up goes to the intended counterpart. Promise detection looks for explicit commitments in cached English text. Reminders require a chosen time. Copy task with link writes a quote and a local CXMail link to the clipboard. A missing original or a mismatched link fails closed. Nothing is filed in another app automatically.

## Switching inboxes on Mac

The [inbox mockup](mac-inbox.html) follows Duo’s two rows. Pick an account or mail group above the filters. Click a group name to see its combined inbox, or use the chevron to reveal individual accounts inline. Accounts hidden from combined inboxes remain available individually. Settings → General → Inbox tabs switches between Mail groups (the default) and Individual accounts.

## Space to read

![Reader and Chat on a 1280 pixel window](after-chat.png)

The desktop gives the reader at least 520 pixels when docked, preserving the user's normal widths. At narrow sizes it switches to a focused pane. Plain mail has a comfortable line length and an original monospace option. HTML stays in the sandbox. Reader actions and contextual tools stay available from More. Keyboard navigation uses visible account, folder and UID identities. Empty categories retain their filters.

## Protection while composing and sending

- To, Cc and Bcc are finalized before submission. Domain and name hints use recent To and Cc addresses from the sending account's last 500 locally indexed sent rows, capped at 600 addresses. Hints never substitute a recipient and do not authenticate a domain.
- Manual edits, signature and quoted history are protected during AI rewrites. Compare revisions, apply selected changes and review both sides of a draft conflict. A saved local copy can be recovered from Outbox.
- The composer and Send Later share validation. Find a time uses the selected Google calendars for one account. It suggests half-hour openings between 9 AM and 5 PM local time and rechecks before insertion or a calendar change. A hold has no guests. An invitation requires a separate review and confirmation.
- See [delivery and recovery](../../specs/scheduled-send-reliability.md) for Undo, uncertain delivery, late holds, helper behavior and ownership. Offline read and star changes queue locally by account, folder, mailbox generation, UID and flag. The status bar exposes pending work and retry.

## Intelligence and attachments

[Mail intelligence](../../specs/mail-intelligence.md) covers ranked retrieval, evidence links, voice controls, briefing and rule activation. A matching quote proves where the words came from. It cannot guarantee the model interpreted them correctly. Verify consequential answers against the linked source. Writing voice extraction is explicit. Rule proposals require repeated manual actions, offer a dry run and keep reversible history.

Attachment history groups byte-identical copies, including renamed forwards. Quick Look, save and optional local indexing recheck the mailbox identity. OCR uses the sandboxed helper, with a 5 MiB and six-page limit. Indexed content follows existing search and AI settings.

[Campaign replies](../../specs/campaigns.md) can be read alongside a stored sent step when a snapshot exists. A reviewed personal reply is separate from sequence activation and respects suppression. The [phone](../../ios/README.md) preserves parked drafts with attachments and can review schedules on the shared host.

## Verification and limits

| Check | Result |
|---|---|
| Production web build | TypeScript and Vite passed |
| Frontend | 720 tests passed across 107 files |
| Rust workspace | 1,199 tests passed, seven ignored |
| Companion | 108 fixture tests, 33 notification and helper tests, and the read-only installed schema check passed |
| iOS | 88 unit and WebKit tests passed. On iOS 27.2, 64 compact UI tests passed and one inner-display test skipped. All 26 wide checks passed across separate runs. |

The desktop, Rust workspace and companion tests use fictional messages. WebKit exercised group and individual inboxes, a quick switch and revisit, an empty Social category, keyboard selection, the 800-pixel reader, the 1280-pixel chat layout and a pending second recipient. Native extraction handled a synthetic PNG and two-page PDF. No live message or calendar invitation was sent as a test.

The installation checks covered the Mac app signature, the updater signature, the installed helpers, schema 76 and access to the companion over HTTPS. The companion rejected unauthenticated local requests. The physical Duo reported build 24 installed and the app launched successfully.

Physical-device recovery, native Quick Look, signed helper delivery after quit and live provider operations still need hands-on verification. Briefing notifications require the app to be running. Separate Macs cannot coordinate independent queues.

### Design studies

[Mac inbox](mac-inbox.html) · [Needs You](needs-you.html) · [Compose checks](compose-checks.html) · [Workflows](workflows.html) · [Personalization](personalization.html) · [Delivery options](send-options.html)
