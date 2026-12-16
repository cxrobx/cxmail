# CXMail product review

These findings describe the pre-implementation snapshot. See [the implementation and verification notes](implementation.md) for the current work, updated screenshots and remaining release checks.

14 December 2026 · Desktop first, with iPhone, remote and agent workflows · Working tree at `f1513d4` including in-progress campaign work

**Make CXMail the place where you can see what you owe people, make the decision, and trust the follow-through.** Keep All Inboxes as the complete chronological record. Give Needs You equal billing and let people choose where they start.

[Try the interactive concept](needs-you.html) · [Current Needs You](current-queue.png) · [Current reader with Claude](current-chat.png)

In the concept, open **Show source**, choose a response, edit it, then **Keep draft**. Use J/K to come back, switch to Waiting, or mark an item Done and undo it. The sample conversation, decisions and replies are fictional. Edits live in memory. The demo cannot send, connect to mail, or call a model.

## What deserves to become the signature experience

Imagine five new messages from a printer. The latest changes the cutoff from noon to 3 PM. The inbox still shows the conversation. Needs You shows one row, **Maya Chen · Approve cover · Today 3 PM**. The reader opens on the change, with a link to the exact sentence. One click prepares an approval or a request for another crop. Nothing implies Chris has approved the work until he does. If a new proof arrives while he writes, the proposed approval goes stale. His own words remain intact.

After sending, “Can you confirm the print slot?” moves the relevant request to Waiting. “I’ll send final art Thursday” offers a separate reminder for Chris. A reply that answers one question and asks another closes only the answered item. That distinction is where a mail app can do better than an unread count.

CXMail already has [prepared replies, semantic search and Needs You](../../specs/mail-intelligence.md), [additive triage with a shadow mode](../../src/components/shared/TriageSection.tsx#L15), calendar integration, pinned voice rules, [reviewed scheduling](../../src/components/mail/SendProposals.tsx#L80) and [campaign approvals](../../specs/campaigns.md). Reuse those capabilities. The product work is deciding when to show them, how to verify them, and how to recover when the situation changes.

## First release · Protect the person sending mail

The first three issues below have small, reproducible cases. The remaining delivery risks follow from source inspection. No live delivery failures were induced or measured.

### 1. Account for every recipient

**Reproduced in WebKit.** In a new message, type one address and press Enter. Type a second valid address, click the subject, then Send. Only the first address reached the mocked send command. [RecipientField](../../src/components/mail/ComposeModal.tsx#L2332) keeps uncommitted text locally. Blur closes suggestions. Tab is also intercepted on an empty field.

- Parse pasted lists and finalize To, Cc and Bcc before preview, save, send or schedule. Keep invalid input visible beside its error. Never choose a contact just because it ranks first. Support arrow keys, explicit acceptance and Tab out.
- Make the From account and full addresses inspectable without removing chips. Flag lookalike names and new external domains quietly. Keep Bcc envelope-only.
- Regression cases include a quoted name with a comma, overlapping contact lookups, a pending Cc with a valid To, keyboard send and a restored draft.

### 2. Bind AI results to the right message and draft

**Reproduced with mounted components and deferred mock responses.** Generate a summary or replies on A, switch the component to B, then resolve A. A’s text appears under B. A stale reply chip can call B’s callback with A’s text. [SmartReplies](../../src/components/mail/SmartReplies.tsx#L21) and [AISummary](../../src/components/mail/AISummary.tsx#L19) clear state on change, but late responses can still overwrite it. The [cached reader path](../../src/components/mail/ReadingPane.tsx#L144) can keep both components mounted.

- Capture account, folder, UID, relevant thread revision and request sequence. Validate at display **and** acceptance. Ignore stale errors and loading changes too. Use [ReplySuggestionCard](../../src/components/mail/ReplySuggestionCard.tsx#L8) as a starting point.
- [Tone and Proofread](../../src/components/mail/AIWritingMenu.tsx#L148) read one selection and replace the current one after inference. Apply only to the original authored range if still valid. Otherwise show a diff with Copy. Reuse the [selection feedback protection](../../scripts/check-selection-feedback-webkit.mjs#L30). Preserve quotes, signature, designed HTML and intervening edits.
- Test the same UID in two folders, A → B → A, two generations finishing out of order, offline failure, and typing while inference runs.

### 3. Make one review apply to Send and Send Later

**Reproduced in the validator.** The [calendar-aware generator](../../src-tauri/src/commands/intelligence.rs#L471) deliberately writes `[confirm availability]`. The [placeholder detector](../../src/lib/draftValidation.ts#L100) misses this, `[confirm decision]` and `[confirm next steps]`. [Send](../../src/components/mail/ComposeModal.tsx#L1317) checks attachment mentions. [Schedule](../../src/components/mail/ComposeModal.tsx#L1442) skips even that check.

Use structured unresolved fields for generated drafts. Clicking a time opens available options with date, timezone and calendar scope. Require resolution for known generated fields. For ambiguous human prose, offer a warning with a clear override. Scan authored content only. Make missing files, unresolved recipients, changed drafts and timing visible beside the relevant field. Run the same checks for keyboard actions and revalidate critical invariants in Rust. Clean drafts should still send in one action.

### 4. Preserve both versions when edits collide

**Source risk.** The [external edit listener](../../src/components/mail/ComposeModal.tsx#L1036) adopts a replacement UID even with unsaved local words. Autosave pauses, but [Send and Schedule](../../src/components/mail/ComposeModal.tsx#L1878) remain enabled. [Cleanup](../../src/components/mail/ComposeModal.tsx#L1376) can target the newer version after sending older text.

Compare local and remote text, recipients, attachments and sender side by side. Offer Use latest, Save both and Keep mine. Recheck the revision for each destructive operation, including cleanup. Keep a local recoverable copy until the conflict is settled. Borrow the [iPhone revision review](../../ios/CXMail/ComposerView.swift#L855). Test a phone edit and an agent edit while the Mac is typing, including a third revision during comparison.

### 5. Give every send a recoverable place in Outbox

| Current exposure | Product and engineering change |
|---|---|
| [Send](../../src/components/mail/ComposeModal.tsx#L1327) awaits autosave before disabling the button. [Undo](../../src/components/shared/UndoSendToast.tsx#L29) tracks one active send. An older completion clears the current toast. | Lock before the first await. Persist the exact approved version, a stable send ID and a Message-ID. Key every completion, reminder and cleanup by that ID. Closing a toast only hides it. |
| [The timer lives in memory](../../src-tauri/src/commands/compose.rs#L64). [Cancellation](../../src-tauri/src/commands/compose.rs#L197) can return success after the timer wins. | Make Undo a conditional transition during the grace period. On success reopen the precise draft. Once SMTP starts show Sending. Keep ambiguous outcomes visible as **Check Sent**. |
| [Send now](../../src/components/mail/ScheduledView.tsx#L39) removes the schedule before submitting cached content. The [desktop loop](../../src-tauri/src/lib.rs#L1037) reads a batch without claiming each row. [Schedule listing](../../src-tauri/src/commands/schedule.rs#L25) omits failed rows. | Send now, cancel and the scheduler must compete for one pending row by ID and revision. Keep failures and recent outcomes visible. A stale window should refresh and explain what happened. |
| [Rescheduling](../../src-tauri/crates/cxmail-email/src/email/scheduling.rs#L75) matches account, To and subject. Two distinct weekly updates can replace one another. | Only an explicit edit to a schedule supersedes it. A similar message can prompt a warning. Preserve both by default. |
| [Phone schedules](../../ios/README.md#L113) and desktop schedules have different owners. Approved [agent proposals](../../src-tauri/crates/cxmail-mcp/src/send_proposals.rs#L434) use the desktop queue. | Start with a common view showing who will send, whether that host is available, local time, status and permitted actions. Route commands to the owning queue. Never copy a pending job into a second sender. |

Implement atomic claiming **before** adding another worker. The [existing helper proposal](../../specs/scheduled-send-reliability.md) would retry expired claims. A process can die after SMTP accepts mail and before the local success write. Follow the [companion’s uncertain state](../../remote/scheduled.py#L100) for that case. Retry automatically only when acceptance can be ruled out. Explain late sends after sleep and let time-sensitive messages expire for review. Preserve human approval on agent proposals and campaigns.

**Release checks** — double click while saving, two sends with reversed completions, quit during Undo, cancel racing the scheduler, stale Send now, sleep through a deadline, identical subjects for separate sends, and termination immediately after simulated acceptance. Assert that no unapproved version goes out, uncertain jobs never auto-replay, and every unsent draft remains recoverable.

## Next release · Make everyday mail feel effortless

### Fix the physical layout first

![Current 1280 px WebKit fixture showing the reader squeezed by chat](current-chat.png)

At 1280 px the default [sidebar and list](../../src/stores/uiStore.ts#L543) consume 240 and 500 px. The [divider](../../src/components/layout/AppLayout.tsx#L629) takes 3 px and [chat](../../src/components/chat/ChatPanel.tsx#L144) takes 380 px. **157 px remain for reading.** Even at the default 1500 px window, chat leaves only 377 px. At the supported 800 px minimum, the reader gets 57 px with chat closed.

- Give the reader a target minimum of 520 px when docked. Preserve the user's preferred widths separately from the temporary layout. Hide the sidebar first, then let Claude replace the list. At 800 px, use a single focused pane with a back action that restores selection and scroll. Let a user pin a message as context without copying its text into a prompt.
- Keep the warm dark palette, a warm white light mode and custom themes. Use opaque mail and floating controls, optional translucency on navigation, and a single accent for selection and action. Preserve the existing glass preference. Use a second semantic color only for genuine deadlines or warnings.
- Cap normal correspondence around 68 characters per line with 15–16 px system text and 1.5–1.6 line height. [Plain mail currently uses a preformatted block](../../src/components/mail/MessageBody.tsx#L53). Preserve whitespace and offer original monospace for logs, tables and code. Keep designed HTML isolated and full width.
- Put Reply, Archive and More on a quiet toolbar. Keep Reply All, Forward, Move, Mute, Snooze, raw headers and authentication details within reach. Move routine tracking details into message information. Warn prominently on failed authentication.
- Test at 800, 1024, 1280 and 1500 px with a long subject, large recipients, chat, a docked reply, an image-blocked newsletter, a wide table, increased text size, keyboard only and reduced motion. Make every action reachable without hover.

### Give the queue a clear hierarchy

![Current Needs You with fictional mail in the React app](current-queue.png)

The eye has to cross three search and queue controls, colored action icons and matching badges, then a second set of AI actions above the letter. In the [concept](needs-you.html), the row states the decision, the letter gets the main space, and drafting choices sit directly under the evidence.

1. Place **All Inboxes** and **Needs You** above account trees. Move [Sync All and technical setup](../../src/components/layout/Sidebar.tsx#L549) into status and settings. Keep the sender account visible, especially with aliases. Let users pin folders, inbox groups, saved searches and Campaigns.
2. Show separate response and Waiting counts. The [sidebar currently counts both](../../src/components/layout/Sidebar.tsx#L106), but [the initial list shows one](../../src/components/mail/NeedsYouList.tsx#L30). Sort explicit deadlines first, group the rest by actionable reason, and show one request per row. Keep the original subject searchable. An inferred deadline needs a visible source and a correction action.
3. Fold [four possible bands above the body](../../src/components/mail/ReadingPane.tsx#L691) into one relevant action. Short personal mail rarely needs a summary. On long threads offer **What changed since my reply?** Show the new amount, date, file or decision with links to both messages. For a meeting, offer times instead of generic reply chips. Stay silent on ordinary mail with no useful action.
4. Add Done with Undo, Snooze until, Wrong reason and Next. Dismissing a queue item should leave the inbox alone. Preserve mute, unsubscribe, hidden-account and automated-mail filters. Surface escalation only when the facts change.
5. Build Waiting from conversation history. [Nudge generation](../../src-tauri/crates/cxmail-db/src/db/nudges.rs#L215) requires an inbox badge target, excluding sent-only conversations. [Waiting](../../src-tauri/crates/cxmail-db/src/db/action_queue.rs#L121) opens an older inbound anchor. Show the actual latest send, what was requested, elapsed business days and an optional follow-up draft. Let the user explicitly track an outbound request even if it has no inbound history.

### Small fixes people will notice every day

| Finding | Change and acceptance check |
|---|---|
| **Empty filters trap people.** Reproduced by selecting an empty Social category. The tab count dropped to zero because [the empty return precedes the controls](../../src/components/mail/MessageList.tsx#L700). | Keep filters mounted through loading, error and empty states. Offer Clear filters. Make Unread visible anywhere it applies. Use All, Primary and a More menu when tabs would overflow. |
| **Read state can reverse.** In WebKit, open unread A, switch to B within 500 ms, return to A and dwell. No mark-read command reached the mock. [Cache hits skip the write](../../src/components/mail/ReadingPane.tsx#L144). | Share one dwell policy across cache and network reads. Apply local read status and queue its write together. Use the same thread scope for swipe and reader actions. |
| **Keyboard selection can leave the visible list.** [J/K](../../src/hooks/useKeyboardShortcuts.ts#L105) uses mailbox rows, [range selection](../../src/components/mail/MessageList.tsx#L395) indexes unfiltered rows, and [search](../../src/components/mail/MessageList.tsx#L567) omits folder in highlights. [Needs You clears the mailbox array](../../src/stores/mailStore.ts#L292) used for thread lookup. | Share visible ordered identities and active thread metadata across input methods. Include account, folder and UID. Reset range anchors on scope change. Test filtered rows, pending archive, same UID across folders, J/K after Done and overlay focus. |
| **Offline flag changes can disappear.** [Local updates](../../src-tauri/src/commands/messages.rs#L944) precede IMAP success. [Reconciliation](../../src-tauri/crates/cxmail-db/src/db/messages.rs#L1467) can restore old flags. | Coalesce pending flags by account, folder, UIDVALIDITY and UID. Show “3 changes waiting” in status with retry. Reconcile after reconnection and invalidate stale identities on a folder reset. |
| **Settings outgrew the [420 px scrolling dialog](../../src/components/shared/SettingsDialog.tsx#L147).** | Add searchable sections and account-specific shortcuts. One action registry should drive the palette, menus and shortcut sheet. Include Needs You and Campaigns, scope keys to the frontmost surface, trap focus and restore it when closed. |
| **A phone reply can open a different recovered draft.** [newDraft](../../ios/CXMail/MailStore.swift#L466) prioritizes the single recovered new draft over the selected reply. | Save several drafts locally by account, conversation and draft ID. Show Resume for the matching thread. Keep other drafts in a small shelf. Test two offline replies with attachments, a restart and a remote edit. |

## Then deepen the intelligence

| Opportunity | First useful version | Proof it works |
|---|---|---|
| **Ask Mail with evidence** | [Answer retrieval](../../src-tauri/src/commands/intelligence.rs#L615) appends semantic hits after up to 30 document hits, then takes eight. Reuse [hybrid ranking](../../src-tauri/crates/cxmail-email/src/email/hybrid_search.rs#L29) before truncation. Link each claim to an exact passage, sender, date and attachment. Keep the existing unverified and degraded-search states. | Eight lexical distractions and one correct paraphrase. Contradictory estimates should show both amounts and which came later. Preserve exact quotes, exclusions and account scope. |
| **Real revision history** | [Compose Assist](../../src/components/mail/AIAssistPanel.tsx#L252) shows turns while follow-ups can use the original message or editor. “Shorter” should revise the last candidate. Offer compare, accept by change, revert and restore. | Two revisions before Apply, a manually changed paragraph and a late model response. Nothing overwrites human text without review. |
| **Voice you can control** | [Opening Writing Assist](../../src/components/mail/AIWritingMenu.tsx#L101) can [trigger profile extraction](../../src-tauri/src/commands/ai.rs#L360). Make status reads local. Explain provider, samples and scope before building. Expose existing pinned rules, exclusions, reset and per-contact overrides. Link [learning](../../src/components/mail/ComposeModal.tsx#L1359) to applied text and confirmed sending. | A discarded suggestion, fragment rewrite, canceled send or failed send contributes no whole-message example. Never infer an absolute preference from one edit. |
| **Promises and reminders** | Detect an explicit commitment in authored sent text, show the quote, and ask whether to track it. Reuse reminders. Offer a task handoff with a link to the source when requested. | Track “I’ll send the deck Friday” once across copies. Ignore quoted promises, hypotheticals and out-of-office replies. A partial reply keeps the remaining commitment open. |
| **Scheduling in conversation** | Propose two times from chosen calendars. Show timezone, conflicts and calendars checked. Revalidate on acceptance. Offer a tentative hold, then a separate explicit invitation. | A new meeting invalidates one option. A missing calendar stays unknown. No invitation is sent on preview. |
| **Attachment history** | Expand [desktop download and indexing](../../src/components/mail/AttachmentList.tsx#L74) with Quick Look, newest version across the thread, page-level references and optional local OCR for scans. Match duplicates by content. | Two different PDFs named “final.pdf” and the same file forwarded twice should produce two versions. Mark OCR uncertainty and unsupported formats. |
| **Quiet daily briefing** | An optional saved view over the same queue showing due today, changed since yesterday and stalled requests. Let users mute a reason or sender and adjust notification windows. | Opening the briefing cannot mark mail read. Every row opens the original. Empty mornings produce no notification. |
| **Campaign replies in context** | The working tree already has [results and editable outcomes](../../src/components/campaigns/Results.tsx#L92). From an interested reply, show the exact step received, stop state and next human action. Offer a reviewed one-to-one draft. | A reply never restarts the sequence. An unsubscribe stays suppressed. Changing a classification cannot authorize a send. |
| **Personal rules from repeated actions** | After repeated matching moves or snoozes, offer a plain-language rule with a dry run, examples and exclusions. Start with reversible actions. Use the existing shadow mode approach to evaluate suggestions. | Show which accounts and how many messages would change. Require explicit activation, log changes locally and support rollback. |

## How I would ship it

1. **First patch.** Reproduce recipient loss and late AI responses in permanent tests. Fix them, the common send checks, stale edits and duplicate-submit guard. Ship empty-filter recovery and make chat stop squeezing the letter.
2. **Delivery work in parallel with design.** Make queue claims, cancellation, revision checks and recovery durable. Add a shared status view before enabling another sender. Establish one selection model and one set of mailbox actions.
3. **Put the new reader behind a preference.** Roll out Needs You and Waiting with existing evidence, no extra inference required. Then add decision drafts, promise tracking and answer ranking. Keep ordinary replies fast even when inference is unavailable.
4. **Expand only where the results earn it.** Use fictional reference threads for quality checks. Measure whether people can finish a decision with fewer corrections, find the source, and recover a draft. Track false positives, missed asks, stale suggestions, unsupported claims and undo success locally. Keep message text, recipients and attachments out of analytics.

**Hold for later** — another general chat panel, autonomous sending, a wholesale theme rewrite and a separate project-management system. Each duplicates an existing strength or adds a new approval problem. The most valuable screen is still the letter.

## Review limits

Three independent reviews covered desktop design and accessibility, intelligence, and mail reliability across Mac, iOS and the companion. The desktop walkthrough used a Vite build of the actual React app in WebKit with synthetic accounts, messages and mocked Tauri commands. The screenshots show that fixture, including simulated state. Native window effects, live providers, physical-device behavior and actual SMTP/IMAP delivery were outside the walkthrough. The desktop frontend suite passed 654 tests in 87 files. The prototype was exercised at 360, 390, 728 and 1280 px. These are audit findings and a standalone design study. Production behavior has not changed.
