# Changelog

All notable changes to CXMail are documented here.

## Unreleased

### Added
- **Writing voice learns from the changes you ask for.** CXMail now keeps the first draft, every version after it, what you asked for and what you finally sent. When the same kind of change turns up in at least three emails on three different days, Settings → Writing voice shows it as a pattern, with how many emails it came from. Nothing changes until you keep it, and then it's a suggestion, never a rule. One piece of feedback on one email never sticks, a pattern seen with one person applies only to that person, and one you dismiss doesn't come back. The same screen shows whether your drafts are taking fewer rounds. Mac only.
- **See which address someone wrote to, on iPhone.** When another address forwards into one of your inboxes, make an inbox group for it on the Mac that matches only on To. The iPhone then shows it as a tab beside your accounts, in a folder of its own if you like, labels its emails in every list, and starts the alert with its name. Mail to it alerts whenever a person wrote it, and stays silent when a product or a mailing list did. Tabs and labels need iOS build 42; alerts need only CXMail Remote.
- **Style suggestions, separate from writing rules.** Writing voice now keeps two lists. Rules are followed in every email. Suggestions, such as "short replies often work best", are weighed by the writer, who decides what each email needs, and a draft is never marked wrong for not following one. Add them for an account or one person in Settings → Writing voice, or tell your agent, and turn one into the other with one click. Rules you already have stay rules. Mac only: the iPhone app has no Writing voice screen.
- **Desks: an agent that works a client's mail for you.** Name the people, the folder and what the agent may do. When one of them writes, CXMail starts a T3 Code thread there, or continues the one that conversation already has, and sends one alert when the options and the draft are ready. If the email needs nothing from you, the alert says so and the thread closes itself. After you send the reply, the same thread can update your records, and a morning check can bring up what is late. Only verified, low-risk mail from the exact addresses you list can start it, a safety check you supply has to pass first, and it never sends anything. Off until you set one up on the Mac; there is no switch for it in the app or on the phone. See `specs/desks.md`.
- **Approving a campaign covers its schedule too.** An approval now names the start date, sending hours, limits, sender and mailing address you were shown, along with the words and people. If any of it changed on another device while you were deciding, or somebody paused the campaign, nothing is approved and you're asked to look again. This works the same on Mac, iPhone and the web. The iPhone also says when a first email is on its way out, and no longer counts an email you chose to send anyway as one that passed your check. Needs iOS build 40; an older app can't approve or resume until it's updated.
- **Fold campaign sections on iPhone.** Tap Needs review, Active or any other heading in Campaigns to close or open it. Each heading shows how many campaigns it holds, and CXMail remembers which ones you closed. Needs iOS build 40.
- **Hold a campaign email to preview it on iPhone.** Touch and hold anyone in a campaign's email list, or an email that needs you, to see it as a page: who it's to, the subject, the words and the footer. A long one fades at the bottom, and a line underneath says if it's on hold, has new wording waiting or has follow-ups. Tap Open email for the full screen. Previewing doesn't mark an email as read. Needs iOS build 39.
- **New campaign screen on the Mac.** It works like the new iPhone screens. A campaign opens on what goes out, when, and whether it needs you, with the people beside the finished email. Anyone waiting on a decision comes first. A suggested edit shows why it changed with the new words marked, and saying no asks what should happen instead. A draft is read email by email and approved from the same screen, and prepared wording waiting for approval is shown there too. Start date, hours, results and history are under Details.
- **New campaign screens on iPhone.** A campaign opens on one card that says what goes out, when, and whether it needs you. Anyone waiting on a decision is listed under it with one button, then every email by name, each opening finished with its footer. A draft can be read email by email and approved from the same screen. New wording for one person shows why it changed with the new words marked, and saying no asks what should happen instead: write your own, keep the old one, leave that person out, or decide later. Limits, results, template and activity moved to Details. Agents can now say why they suggest an edit, and only a person can leave someone out. Needs iOS build 38 and a current Mac app.
- **Hide the mailing address in one campaign.** Each campaign has a Show mailing address switch, on Mac, iPhone and the web. It's on unless you turn it off, and off removes only that line: the "no thanks" line stays, your saved address stays, and nothing needs approving or checking again. Only a person can change it, never an agent. US law requires a mailing address in sales emails, and the switch says so. The iPhone switch needs iOS build 38.
- **Edit one person's email in a campaign.** Open their email, change the parts written for them and see the whole email as you type, on Mac, iPhone and the web. In an approved campaign your edit approves that one email and nobody else's; it never extends the approval or resumes a paused campaign, and it still has to pass your email check. An agent can only suggest an edit: that one email waits, everyone else keeps sending, and you see the old and new versions with Use this and Discard. Once their first email has gone out it can't be edited. The iPhone screen needs iOS build 37.
- **Hold campaign emails that fail your own check.** Connect a check of your own and CXMail sends only the emails that passed it. Each campaign shows how many passed, which are held and why, on Mac, iPhone and the web, and you can send one anyway. An edit after the check holds that email until it's checked again. Off until you use it. The iPhone panel needs iOS build 37.
- **Campaigns on your other Mac.** Campaigns live on the Mac that sends them. CXMail on a second Mac can now list, review, approve, pause and stop them there, over Tailscale. Set it up with `scripts/configure-campaign-host.py`.
- **Review prepared wording on the Mac.** When a campaign has prepared wording waiting, Review & approve shows it person by person, with both emails, and approves it in one step, as on iPhone.
- **Links can skip the browser on Mac.** A build signed with `scripts/sign-mac-links.sh` opens `https` draft and campaign links itself.

### Changed
- **A calmer top of the sidebar on Mac.** Needs You comes first, with how many emails need you in a badge and how many replies you're waiting for underneath. "Pin current view" is gone: right-click an account, folder, group or view to pin it, and save a search with the pin in the search box. Existing pins stay.
- **Open in Session starts with the short ID.** The prompt is a few lines instead of a page, and no longer repeats the sender's raw subject line to the agent.
- **Emails start higher on iPhone.** The reader no longer spends its first line on the word "Message". The sender, with their initial, date and recipients, sits at the top in one row you can tap for details, and the subject is right above the email. Recipients are easier to read, and a failed domain check now says so in words. Needs iOS build 34.
- **Agent Mode is locked down before it goes live.**
  - **Who can start it.** Only a verified sender starts a background agent: their mail must pass Gmail's sender check for the domain it claims, and a rated risk check before launch. If the risk check isn't available yet, Agent Mode waits and tries again; it never guesses. Replied-to threads count only when you really sent a reply from your own address to that same person; someone new who cites the thread doesn't count. A message the risk rules flag as high stays blocked even while the AI check is unavailable.
  - **What the agent sees and may do.** It gets only the email's location, never its subject or text in its instructions. It is told the email is untrusted, and it must stop and ask before sending, deleting, touching credentials or leaving the project. It always runs in "ask before changes" mode; the file-edits option is gone, because T3 Code never let an Agent Mode key use it.
  - **How runs behave.** Runs go through T3 Code's own connection with a short-lived key that is revoked after each run. A reply to a thread that is waiting on you is held for you, not fed to the agent. Cancel and timeouts stop exactly that T3 run, never the whole thread or anything you started there, and keep retrying until T3 confirms. If CXMail can't tell whether T3 started a session, it stops nothing, tells you to check CX Code, and sends the normal alert. Each key is recorded when it's requested, and only those keys are cleaned up after a crash. Just before starting, Agent Mode checks the email, your settings, the sender check and the risk check once more, and if anything changed while T3's first answer was unclear, it doesn't try again. If T3 doesn't say which run it started, Agent Mode never guesses, so it can't stop your own work there. A sender or risk check that's briefly unavailable retries the run later instead of failing it. A cancel or settings change during the final check stops the launch, and Agent Mode never retries a launch if the email's text or sender check changed in between. Agent Mode only talks to T3 on this Mac (no redirects or proxies), and refuses a reply that repeats its key. A message whose project came from someone other than the sender, or that maps to no T3 project, waits for you instead of launching. Follow-ups reuse a session only for the same person, project and T3 install, never from a manual run, never while the session is busy, and never one that ended by asking you something. Manual runs follow the same limits, except that you can run one on an older email.
  - **Alerts.** Ordinary alerts work exactly as before when Agent Mode is off, broken or busy, and CXMail Remote starts even if Agent Mode can't. If an agent alert can't reach your phone, you get the normal alert instead, never nothing. Turning Agent Mode back on never processes mail that arrived while it was off. Settings changed from the phone are no longer overwritten by an older Mac window. Agent alerts that hit an error are retried instead of lost, are never sent twice, and skip hidden accounts; an agent alert that never got through hands the email back to the normal alert within two hours, even if Agent Mode or its storage is gone, and a damaged Agent Mode table can't stop normal alerts from starting. Account scope has an explicit "All active accounts" choice, and turning off the last account no longer means all of them. In-app Chat always asks before changing Agent Mode settings, every time. On iPhone, tapping a ready alert opens the email instead of leaving for a session link, only exact T3 thread links are opened, and Review Draft appears only on the email the agent answered and opens the draft by its own id, so a resync can't swap in a different draft.
- **Themes on Mac and iPhone.** Mac Settings → Appearance now shows a theme grid: Light, Dark and System, plus Cream (warm off-white), White, Mist (cool grey-green), Graphite and Midnight. Vault still appears once Onyx shares a palette. Named themes get the same legibility checks as the vault palette. On iPhone, Settings → Appearance keeps System/Light/Dark and adds a Light theme (Paper, Cream, White, Mist) and a Dark theme (Black, Graphite, Midnight), so System switches between your two choices.
- **Older drafts disappear after you reply.** CXMail clears earlier drafts in the same conversation from the thread, Drafts and search. Replies sent elsewhere count once Sent syncs. New drafts stay visible, and you can recover unsent alternatives through your mail provider.
- **Switch inboxes on Mac.** Click an account or group above the message list. The arrow next to a group reveals its accounts. Choose Mail groups or Individual accounts in Settings → General → Inbox tabs.
- **Chat across Mac, iPhone and the web.** Ask in Chat keeps the conversation inside CXMail. Open in Session hands the message to your chosen external app.
- **Replying marks the thread read.** Once you reply in a thread, from CXMail on the Mac or phone or from Gmail web, the next sync marks the unread inbox messages that came before your reply as read, in Gmail too. Mail that arrives after your reply stays unread, a message you mark unread yourself stays unread, and mail you send yourself doesn't count as a reply.
- **Stopped campaigns no longer read "Finished".** Desktop, Remote and iPhone list Stopped and Completed separately (the old Done/Finished group mixed them), and a stopped campaign that never sent anything reads "Stopped · never sent". Badges and what needs attention are unchanged.
- **Finished chat turns fold.** Once Chat answers, its steps (tool calls, interim notes, approvals) collapse into one "Worked for 34s · searched mail, read 3 emails" row above the reply; tap to see each step.
- **Chat on iPhone, rebuilt on T3 Code's layout.** Tool calls fold into one work-log line ("Searched mail, read 2 emails · 4s") that opens to each step; approvals sit above the composer and close the keyboard; a Working capsule and a scroll-to-end button float above a composer the transcript never runs under. Replies are unboxed with copy and time; your messages are neutral bubbles.
- **Paper-toned light mode on iPhone.** The inbox, reader, chat and composer use a warm paper canvas (#F4F1EC) with lighter cards (#FAF8F4) instead of a near-white.

### Fixed
- **A deleted Gmail email no longer lingers in search.** A search can save Gmail's All Mail copy of an email, and deleting the email left that copy behind in CXMail. It now goes too, once Gmail confirms it's gone.
- **Mail from your other addresses is signed for their own domain.** If Gmail sends one of your addresses through its own mail server, CXMail now does too. Before, that mail went out unsigned for the address's domain, so it could land in spam or be refused. If CXMail can't check with Gmail, it sends nothing and says so.
- **Your writing voice is learned from your words only.** Replies written in CXMail quote the other person under "Name wrote on …", which the voice profile didn't recognise, so it studied their writing as yours. It now stops at that line. Short emails count too: anything under 500 characters used to be skipped, now the floor is 200. Rebuild a profile to pick this up.
- **Verified Outlook mail is recognised.** Mail from some companies' Outlook carries a header with an underscore in its name, which made CXMail read the sender check as "unknown". Pictures stayed blocked and Agent Mode never started for those senders. The check now reads them.
- **Agent Mode follows a thread it started.** T3 Code's run names can contain a percent sign, which CXMail refused, so it lost track of the run.
- **Sidebar numbers match what they open.** An account folder counted the same email again in All Mail, plus Drafts and Spam; it now counts inboxes only. Needs You no longer counts items you dismissed or put off.
- **Review & approve on iPhone always opens the current wording.** A draft edited after its wording was prepared used to stop at "Newer wording is waiting". The mini now updates the wording when you open it, and you approve that version. Needs iOS build 35 and `CXMAIL_PLAN_REFRESH` on the Mac.
- **Campaign links open on Mac.** `cxmail://campaigns/…` links did nothing: the app stayed in the background and nothing said why. They now open that campaign, ready to review if it needs approval. Any link CXMail can't open says so.
- **A draft can't be approved with its old wording.** While prepared wording is waiting for a draft, the ordinary approval on Mac, iPhone and the web is blocked and says where to review the new text. Before, it showed the text being replaced and would have sent it.
- **Pictures in the body of an email arrive.** A picture placed in the text, a signature logo or a picture in a quoted reply was sent in a form Gmail and Outlook remove, so the other person saw a broken image. They now travel as proper embedded pictures.
- **An attached picture stays on its draft.** Opening a draft with an attached PNG or photo dropped the file, and the next save or send went out without it. Attached pictures sent from Gmail also show in the attachment list now, once the message is loaded again.
- **A dropped connection can't lose mail any more.** If the server hung up halfway through a sync, CXMail took what it had for the whole answer: it could skip the rest of the new mail for good, or remove emails that were still there. It now stops and tries again. One message the server can't hand over no longer holds up the rest. Deleting many emails through an agent also stops when the folder can't be opened, and only removes what the server really deleted.
- **An email account that was deleted and made again shows its new mail.** Under the same address, CXMail kept showing the old account's mail and none of the new, because the server reuses the same message numbers. It now notices, moves the old mail to folders of its own ("Old Inbox", "Old Sent Mail") where you can still read and search it, and loads the new mail.
- **An action never lands on another email.** If a folder is reloaded between your click and the change reaching the server, archiving, deleting, moving or starring is dropped instead of hitting whichever email has that number now. A download that turns out to be another email is no longer saved, and an open draft is saved as a new one instead of replacing whichever draft took its place.
- **Changing From keeps to the right draft.** If a saved draft was autosaved or discarded just as you switched it to another account, CXMail could edit or delete a different draft in the new account. It now removes the draft from the account it was saved in, and nothing else.
- **A repaired account syncs at once.** After your other Mac fixed a sign-in, the account could wait up to 15 minutes before it tried again.
- **A mistyped password no longer signs you out.** Adding an iCloud or IMAP account that was already there saved the new password before testing it, and deleted it when it failed, the working one included. It's now tested first.
- **Claude's mail tools notice a new sign-in.** They could keep using the one they had read at startup until they were restarted.
- **Changing a mail account's server can't mix up passwords.** The account and its password are now saved together or not at all.
- **A saved sign-in can't wipe the others.** If the credential file that CXMail's command-line tools use couldn't be read for a moment, saving one sign-in replaced the whole file.
- **Draft and email links no longer say "isn't on this Mac yet".** A link to something this Mac hasn't synced now fetches it right then and opens it, on Mac and iPhone. If it still can't be found, the message says why. Needs iOS build 34 on the phone.
- **Links to an email now open it on iPhone.** The `cxmail://message/…` and `cxmail://thread/…` links agents give you opened the app but not the email. They now open it in the reader, also from Chat. A message you're writing is kept in Drafts on this iPhone first. Needs iOS build 31.
- **Expired campaigns can be approved again from iPhone.** They offered Resume, which the Mac always refuses once an approval has run out. They now open Review & re-approve. Needs iOS build 30.
- **Every campaign link opens in the iPhone app.** Links for campaigns without a prepared plan stopped at an error. They now open approval, resume or details, and the campaign tools return the right link. Needs iOS build 28.
- **Campaign replies now alert from hidden mailboxes.** The iPhone alert for campaign replies skipped accounts hidden from the combined inbox, which is how outreach senders are set up. Replies to your campaigns now come through; other mail in those mailboxes stays silent.
- **Phone draft review failed with "Could not determine client ID from request."** The phone's send helper had been rebuilt without CXMail's Google sign-in client, so it failed the first time it had to renew a Gmail token. The helper now installs only through a script that refuses such a build, `/ship` refreshes it with every app update, and a build without the client says so instead of passing on Google's error.
- **Slow message opens and previews on iPhone.** Opening or long-pressing mail the desktop hadn't shown yet logged in to IMAP up to five times, and every reopen logged in again. New inbox mail now has its body stored as it arrives, every fetched body is stored with its attachment list, and the mini keeps one short-lived connection per account for the rest. The preview also skips the sender image check, since it never loads images.
- **Phone actions no longer log in each time.** Mark read (sent every time you leave a message), star, archive, move and trash reuse the mini's one connection per account instead of a new Gmail login each: about 1 s and one login per action before, a fraction of that after.
- **A failed move could duplicate or delete a message.** When a move was refused (or the connection dropped), CXMail fell back to copy + delete + a folder-wide expunge. It now falls back only on servers without the MOVE command, and then removes just that message. Trashing a message already in Trash is refused instead of permanently deleting it.
- **Images could load on a message with a risky attachment.** A body stored without its attachment list was judged as attachment-free, which skipped the executable/double-extension check behind automatic images. The image check now uses a stored copy only when its attachments were stored too.
- **Duo mail tap targets.** Blank row space is tappable, and a pending mark-read request no longer disables opening or scrolling a message.
- **Wide emails cropped on the closed Duo.** Fixed-width HTML now fits the native reader, recalculates after rotation or pane resizing, and preserves the full footer. Responsive emails retain their normal size; email scripts remain disabled and image permissions are unchanged.

### Added
- **Sign in once for two Macs.** With sharing on, an account you sign in to on one Mac appears on the other, with its Google Calendar. If a sign-in dies on one Mac, that Mac gets a working one from the other by itself. Sign-ins travel sealed with a key only your two Macs hold, are tried before they're saved, and never replace one that works. Hidden and outreach accounts are never added. Off until you pair the Macs and turn it on in Settings → Accounts ([how](docs/account-sharing.md)).
- **Short email IDs.** Every sent and received email has an ID like `cx-7k3qf2a` that means the same email on both Macs. Copy ID (right-click a message on Mac, touch and hold on iPhone) copies it with the sender and subject, and any agent session with CXMail understands it: "cx-7k3qf2a handle this". It keeps working after the email is moved or archived. If an ID ever matches two emails, the tools ask which one.
- **Your iPhone tells you when a campaign's approval expires.** One alert names the campaign; tap it to review and approve again. It comes once per expiry, about a minute after it, at any hour. Pausing a campaign yourself stays silent. Needs iOS build 30.
- **Follow through on replies.** Needs You separates requests, conversations waiting for a response and promises you made. Return to the original message, set a reminder or prepare an editable reply.
- **Review changes before sending.** Check for newer mail, compare draft revisions and recover a saved local copy from Outbox. If delivery is uncertain, review the message before retrying it.
- **Find supporting mail.** Open the messages behind an answer, search indexed attachments and preview a proposed rule against existing mail.
- **Links to the exact email an agent cites.** `read_email`, `read_thread` and `search_emails` now end with links to each message: `cxmail://message/<Message-ID>` opens that message in CXMail on any of your Macs (it still works after a UID change or a move), `cxmail://thread/…` opens the conversation's newest message, and Gmail accounts also get a Gmail web link to the exact message, which works on the phone too. The new `open_email` tool shows a message in the reading pane. The links are server-written and sit outside the untrusted-mail fence, with the sender-written Message-ID fully percent-encoded.
- **Agents can withdraw a proposal they replaced.** `withdraw_send_proposal(proposal_id)` takes a pending agent-made proposal off your approval list (same result as Reject; it can only stop sends). Proposals now show the whole email (desktop: *Show full email*), flag a draft that changed since it was proposed, and a proposal where every draft changed says nothing in it can send and offers only Reject.
- **Agents can propose scheduled sends; you approve the batch.** The new MCP tool `propose_scheduled_send(account_id, drafts, send_at)` snapshots existing drafts (every To/Cc/Bcc, subject, a digest of the stored draft) into a pending proposal and schedules nothing. Approve it in Scheduled → *Awaiting your approval* (or through CXMail Remote's `/api/send-proposals`), where every recipient is listed and any item can be left out; a draft edited since the proposal is refused rather than scheduled in its changed form. Proposals expire unapproved at their send time or after 48 hours. Approved drafts become ordinary scheduled sends, fired by the CXMail app (schema v73).
- **Delete a campaign that never sent anything.** Desktop, Remote and iPhone offer Delete, behind a confirmation, for any campaign with no send attempts that isn't sending, approved-but-unsent included. Anything that sent keeps its history and is refused ("stop it instead"). Agents get `campaign_delete`, which only removes a never-sent, never-approved draft or stopped campaign, so replacing a draft no longer leaves stopped copies behind.
- **Campaigns (digest-bound outreach sequences).** Prepare 1–3 step templated outreach campaigns from agents (`campaign_*` MCP tools) and review/approve them only in CXMail Desktop (`Campaigns` view + `Settings → Campaigns`) or CXMail Remote. Every approval binds canonical SHA-256 fingerprints of both the steps and the recipient list, shows three fully rendered samples with exclusions and limits, and requires a configured CAN-SPAM postal address and an opted-in `campaign_sender` account. An always-on signed runner in `cxmail-mcp --http` sends with claim-before-send (never retrying ambiguity), cross-campaign per-account daily caps, jittered gaps, sending windows, `List-Unsubscribe` headers, threaded follow-ups, and automatic stop rules for replies, bounces, unsubscribes, and rate thresholds (schema v67).
- **Campaign settings from the phone.** CXMail Remote's Campaigns tab now has Campaign settings: turn an account's campaign sending on or off and set the postal address, so a headless Mac needs no screen session. Both go through the signed helper (`campaign-sender`, `campaign-postal-address`), stay off the MCP surface, and are denied to agent shells like `campaign-approve`.
- **Message preview on long-press (iPhone).** Press and hold an inbox row to see the email itself (sender, recipients, subject and the rendered body, remote images off) above the actions, as in iOS Mail. It never marks the message read.
- **Notify Me for a conversation.** Long-press a message on iPhone and choose Notify Me to get an alert for every later reply in that thread, as in iOS Mail. Junk and likely phishing still never alert. Choose Stop Notifying to turn it off.
- **Optional message when opening a T3 session.** Use Open in Session from an inbox row, the reader, or a notification. CXMail asks for an optional message before starting the session for that email.
- **Mail previews and account switches for smart notifications.** Alerts show sender, subject, and an available snippet. Choose which inboxes can notify across your CXMail devices.
- **Open in Session from a smart notification.** Turn on the action in CXMail Settings, then press and hold a new mail alert to start a T3 session for that message.
- **Native smart notifications.** Opt in on iPhone for new mail from exact trusted addresses and Luna Decisions classifications of important mail. Privacy-gated inference, persistent duplicate protection, bounded retries and a daily classification cap run on the mini. Tapping an alert opens the exact message. Notification trust is separate from image loading.
- **iOS appearance setting.** Choose System, Light or Dark in Settings; the app remembers the choice on this device.
- **Shared sender image trust and authentication.** Desktop and iOS use the same trusted-sender list. Images load automatically only when the current message passes Google From-domain authentication and has no Medium/High risk or Junk flag. A discreet domain-authentication indicator explains the result; Show once remains separate from trust. CSS images, stale decisions and offline caches cannot bypass the gate.
- **Open a draft from an agent.** The MCP's new `open_draft` tool opens a specific draft in the compose window and brings CXMail to the front. `compose_draft` and `edit_draft` results now carry a `cxmail://draft/<id>` link that does the same from anywhere on the Mac, and it keeps working after the draft is re-saved.
- **Herdr host (Settings → Open sessions in).** *Open in Session* and *Continue in terminal* can start their session in the Herdr on another Mac: enter an SSH target such as `user@host`, or leave it blank for this Mac. A session that can't open there says why and opens nothing, rather than starting on the wrong Mac.

## 1.1.0 (2026-10-18)

CXMail is free and source-available (Business Source License 1.1). This is the first public download: signed and notarized, Apple Silicon, no license key.

### Changed
- **Gmail connects with an app password in the public build.** It carries no Google sign-in client, so **Connect Gmail** opens the app-password form with Gmail's settings filled in. A build made with your own Google client keeps the sign-in.

### Added
- **Quick Ask email context.** Quick Ask can identify the email selected in CXMail through a local, read-only interface. CXMail publishes selection coordinates instead of sending message bodies or capturing the screen.
- **Feedback on highlighted text.** Highlight draft or email text to open Shorten, Soften, Humanize, and a free-text instruction immediately. Draft rewrites replace only the saved selection with one-step undo and keep changed drafts safe. Email rewrites stay in a Copy / Use in reply bubble; free-text feedback opens Claude chat with the selected email as context. Native text Copy remains available.
- **Mail intelligence (Settings).** Opt into prepared replies and meaning search per account. Replies use recipient writing context and calendar busy intervals, then open in the composer for review. Background work is bounded; suggestions refresh when a thread changes and never send automatically (schema v65).
- **Search inside documents and ask your mail.** Text-based PDFs, DOCX and text attachments are indexed locally as MIME messages are parsed; older attachments have an **Index document text** button. Meaning search uses local Ollama or the configured OpenAI-compatible provider; turning it on starts indexing right away, newest mail first, with progress in Settings (local indexing has no daily limit). **Ask mail** answers from indexed passages with clickable message sources and respects the selected account scope; an answer that cites none of them is marked unverified. Scanned PDFs require OCR; extraction skips files over 5 MB.
- **Needs You has two lanes:** **Needs my response** and **Waiting on them**, with explicit deadlines and prepared replies. Sent replies clear answered requests; new incoming replies move the conversation back to your queue.
- **Chat with Claude, inside CXMail.** Press `⌘L` (or click **Claude** in the title bar) and ask in plain words — *"write a follow-up to Nick"*, *"what needs a reply from me today?"*. It runs on your own Claude Code sign-in (`claude` CLI), so there is no API key to set up.
  - **It reads what you would read.** It searches your mail, reads threads, and looks up which project folder a correspondent belongs to (the same links as *Open in Claude*, set in Settings → Claude repos), then reads that project's notes before writing.
  - **It writes drafts, never sends.** A finished draft shows an **Open draft** button that puts it in the compose window for you to review and send.
  - **Anything that changes your mail asks first.** Archiving, moving, deleting, flagging, rules, groups and calendar changes show a card in the chat — *"Archive this email?"* with the subject, sender and account — and wait for **Allow**, **Allow for this chat** or **Deny**. It cannot run commands or edit files at all.
  - **Ask about one email:** right-click it → *Ask Claude in Chat*, or `⌘K` → *Ask Claude About This Email*. The chat starts in that email's project folder.
  - **Continue in terminal** hands the conversation to a Claude Code session in Ghostty, picking up exactly where the chat left off.
- **Hide an account from All Inboxes & groups.** Right-click an account → *Hide from All Inboxes & groups*. A hidden account's mail leaves every cross-account surface at once — All Inboxes, its account folder, rule-based inbox groups, Needs You, nudges, search run from anywhere but inside it, the category-tab counts and the dock badge — and comes back with *Show in All Inboxes & groups* (database schema v58). Built for a warm-up mailbox whose traffic is noise everywhere except in its own inbox.
  - **Clicking the account is the only way in.** Its inbox, folders and category tabs are untouched, and a search typed while inside it searches that account. Sync and IMAP IDLE continue as before, so the mail is already there when you look.
  - **Hidden wins over group membership.** An account added to an inbox group explicitly, or one whose mail a group's rules would match, contributes nothing to that group while hidden; the group editor labels such an account rather than offering a checkbox that does nothing. The sidebar row carries a small glyph whose tooltip lists what the account is hidden from.
  - **Notifications are a separate switch.** *Mute notifications* still governs whether new mail in the account alerts you; hiding does not change it.
  - Claude's `search_emails` skips hidden accounts unless `account_ids` names them, and its result says which accounts it skipped; `list_accounts` shows the flag.
  - Also fixed on the way: a search scoped to an account folder no longer has its server-side fallback merge in rows from every other account.
- **A Settings window, and a translucent "glass" look for dark mode.** The window now sits on a real macOS blur of whatever is behind it, the way Notes and Finder do, instead of being a flat opaque rectangle.
  - **Settings** opens from the gear beside Compose in the title bar, or from the command palette (`⌘K` → "Settings"). It holds Theme, Density and the new Window transparency dial. Theme and density were previously reachable only by knowing to search the command palette for them.
  - **Transparency is a slider, not a set of presets**, because how much is right depends entirely on the wallpaper behind the window. Dragging it left all the way returns the window to fully opaque — that end of the range is a real destination, not a disabled state.
  - **The sidebar runs slightly glassier than the mail itself**, so the rail reads as chrome laid over the work rather than a gutter cut out of it. Menus, dialogs, the composer and every pop-out window stay fully opaque — they float over the window rather than being part of it, and a see-through menu is text on a wallpaper.
  - **Light mode holds more opacity at the same setting.** Dark text loses to a bright wallpaper much faster than light text does, so the same slider position deliberately means less transparency there. The Settings panel says so.
  - Native menus, sheets and scrollbars now follow CXMail's own theme instead of the system's — so a dark CXMail on a Mac set to Light mode no longer erupts a light-grey right-click menu.
  - **The blur keeps what is behind the window recognisable.** It is a true blur whose strength follows the transparency slider — the more see-through, the more blur — rather than macOS's standard frosted material, which turned any wallpaper into the same flat grey. It honours **System Settings → Accessibility → Display → Reduce transparency**: with that on the window is fully opaque whatever the slider says, and turning it off gives you back exactly the window you had.
  - **The message you are reading has its own transparency.** Settings → *Email transparency* holds the body of an email more opaque than the rest of the window, because that is where text sits directly on the glass and a busy wallpaper starts to cost readability. It never makes the email more see-through than the window (drag it past the window's value and it says *capped*), and it starts where your window already is, so nothing changes until you move it.

### Fixed
- **Readable email text in dark mode.** Text now follows the background behind it, including nested white cards, tables and colored buttons, instead of being forced pale everywhere. The reading pane, thread cards, pop-out views and hover previews share the same contrast correction; sender backgrounds and readable text colors are preserved.
- **Stray `â` characters in the inbox preview line.** A message from Tim Ferriss previewed as `âA writerâand, I believe, generally all personsâmust` where the sender had written `“A writer—and, I believe, generally all persons—must`. Smart quotes, em dashes, accented letters and emoji were all affected — anywhere the preview text had to be pulled out of a message's HTML, which is most newsletters (database schema v54).
  - **Only the one-line preview was ever wrong.** The subject on the same row, and the message itself when opened, were always correct — the text was being mangled on its way into the preview, not on its way into CXMail.
  - **Previews already stored are repaired on first launch**, not just new mail. 417 of them in this mailbox. A preview is written once when a message arrives and never recalculated, so without this they would have stayed wrong forever.
  - The repair is deliberately cautious and leaves anything it cannot repair with certainty exactly as it is: genuinely accented text like *Café au lait* is untouched, and 19 previews consisting of invisible spacer characters are beyond recovery — their readable text was already correct.
  - The same fault was fixed in the unsubscribe link handler, where it could have garbled a non-English subject line.
- **Detected meeting times are read correctly again.** A meeting invite whose schedule looks like this —

  ```
  *Thursday, August 13, 2026:*
  12:30pm - 1:00pm ET - Hiring Manager Screen
  ```

  was being filed as an **all-day event on the day the email arrived**, and the reading-pane card showed a different (also wrong) time than the calendar did. It is now read as Thursday 13 August, 12:30–1:00pm Eastern, with the end time included (database schema v53).
  - Three separate things were wrong: nothing looked for a time on the line *below* a date; a date line styled bold by the sender (`*Thursday, …*`) could not be parsed at all; and the time zone was liable to be taken from the sender's signature — these emails say `PST` at the bottom while the meeting is `ET`, which would have moved the meeting three hours.
  - **Meeting invites already in your mailbox are corrected on first launch**, not just new ones. Events you had dismissed stay dismissed, and real calendar invitations are never touched — only CXMail's own guesses are rewritten.
  - All-day events no longer display a day early with an invented time.
  - Also fixed a crash: an email containing a line of `──────────` could make detection fail outright on that message, because a character-count check was mistaken for a safe text boundary. Two more instances of the same mistake were found and fixed, one of which ran on every message that syncs.

### Added
- **"Open in Claude" now opens in the right repo.** Right-clicking an email and choosing *Open in Claude* used to start a session in a scratch folder containing only that email — Claude had the mail and no project. It now starts in the repo the email belongs to, so its `CLAUDE.md`, its code and its history are already there (database schema v56).
  - **The repo is worked out from who the email involves**, in this order: a correspondent you have mapped (an address, or a whole domain like `northwind.example`) → an inbox group whose rules match the message → the account it arrived in → a group that account belongs to → a default. The first match wins; anything unmatched opens in the scratch folder exactly as before.
  - **Correspondent mappings read the recipients too, not just the sender.** A reply you sent to a client lands in the same repo as their original, and an email *from* someone else with the client on cc still lands there.
  - **Mappings are yours to set**, in a new panel: the terminal icon at the top of the sidebar. Type a path or pick a folder; empty the field to remove a mapping. A path that isn't there any more is flagged in the panel, and a handoff that hits one still opens — in the scratch folder, and it tells you why.
  - A toast names the repo it opened in and the rule that chose it, since the terminal window itself looks the same wherever it landed.
  - **Option-click → *Copy Claude Prompt* carries the repo too**, as a ready-to-run `cd` line, so a prompt pasted into a Claude session you already had open moves it to the right project. A mapping whose folder has moved is named but never `cd`-ed into.
  - The email's own material (`email.json`, downloaded attachments) is still readable from the repo.
  - Mappings are made in Settings → Claude repos.

- **Zoom meetings on calendar events.** A calendar event Claude creates can now be backed by a real Zoom meeting instead of a Google Meet link, for the case Meet cannot cover: sharing your screen *with computer audio* on macOS, which a browser has no way to do. The meeting is created on Zoom, its join link is written into the event, and CXMail's "Join meeting" button opens it (database schema v52).
  - **Google Meet is still the default and nothing about existing events changes.** Zoom is requested per call, through the CXMail MCP (`create_calendar_event` with `conference: "zoom"`). The "Add Google Meet" checkbox in CXMail's own event window is untouched.
  - **The meeting follows the event for its whole life.** Move the event, rename it, make it longer, or delete it, and the Zoom meeting is updated or removed to match — *including when you drag the event around in Google Calendar's own website*, which nothing in CXMail is told about. A rename changes only the title; the meeting's time is left alone.
  - **It will not delete a meeting it is unsure about.** If CXMail loses its cached copy of an event — which happens routinely, for example after a full calendar re-sync — it asks Google whether the event still exists rather than assuming it was deleted. A meeting it cannot check on is left alone and listed for you in the Zoom settings panel. Meetings that have already happened are never deleted, because deleting one on Zoom also destroys its cloud recording and attendance report.
  - Rescheduling an event *and* rewriting its description in the same MCP call is refused rather than silently dropping the join link out of the description.
  - The approval card shown before invitations go out now names the actual conferencing for the meeting — it previously always said "Meet", and read "Meet: None" on a Zoom event.
  - Set it up in Calendar → the video icon: a Zoom **Server-to-Server OAuth** app's Account ID, Client ID and Client Secret. The credentials are checked against Zoom before they are saved, and the Test button reports the scopes Zoom actually granted — the one thing that distinguishes "the app has no permissions" from "wrong secret", since both otherwise look identical. Not required unless you use Zoom.
- **Pinned writing rules — a way to say "always".** You can now state a permanent instruction for how your mail is written, and it is obeyed on every draft: *always address Sam as "Bro. Ellis", never "Sam"*, or *never open with "Hope you're well"*. Rules are set through the CXMail MCP (`set_voice_rule` / `list_voice_rules` / `delete_voice_rule`) and apply either to one correspondent or to every message sent from an account (database schema v51).
  - **They are stored apart from the learned voice profile, and cannot be erased by it.** The learned profile is a description of how you have written in the past, rebuilt from your sent mail; rebuilding it — even forcibly — leaves your rules untouched. This is the difference the feature exists for: a profile built from mail that opens "Bro. Ellis" twice and "Sam" once can only report that you do both, which leaves an assistant free to pick the wrong one.
  - Rules override the learned profile everywhere it is used: CXMail's own AI writing tools, and any assistant working through the MCP. Where an account-wide rule and a rule for one person disagree, the more specific one wins.
  - Drafting through the MCP now reports the rules that apply to the message it just created, so a rule cannot be silently missed.
  - A rule pinned to a name rather than an email address, or one whose scope contradicts its recipient, is refused with the reason — each of those would otherwise be stored happily and then quietly never apply.

## 1.0.0 — 2026-08-07

### Added
- **Automatic server setup for any mail domain.** CXMail now works out where a mail address gets its mail, so connecting a custom domain or a self-hosted server usually needs nothing but the address and a password. It tries, in order: nine curated providers, a bundled database covering 969 more domains, configuration published by your own mail domain, and finally your domain's DNS records — including following the MX record to whoever actually hosts the mail.
  - The provider database is **bundled, not fetched**, so setup is instant, works offline, and does not depend on anyone else's server staying up. Refreshed with each release.
  - Discovery never connects and never sees your password. Anything found over the network is shown in the server-settings panel first, so you can see the hostname before a credential is sent to it.

- **Generic IMAP/SMTP accounts.** A fourth provider, `imap`, connects any mailbox that speaks standard IMAP and SMTP with an app password — Fastmail, Zoho, Yahoo, GMX, Yandex, AOL, mail.com, a self-hosted server, or a custom domain (database schema v50). Presets cover nine known providers by email domain, so a recognized address needs only an address and a password; anything else asks for server settings. OAuth remains the default path for Gmail and Outlook.
  - **Gmail is available by app password too**, and that is the point of shipping this now: an app-password connection is not OAuth, so it consumes none of the Google Cloud project's 100-consent lifetime cap, shows no unverified-app warning, and needs no Google review.
  - Setup validates **both** transports before saving the account and deletes the stored password if either fails. IMAP uses native-tls and SMTP uses rustls, so they do not share a trust store — an IMAP success is not evidence that sending works.
  - Folder detection prefers the server's RFC 6154 SPECIAL-USE attributes and falls back to name matching (last hierarchy segment, matched whole) for servers that do not publish them.
  - Connections are always encrypted. Ports 993/465 use implicit TLS and 587 uses STARTTLS; port 25 and the POP3 ports are refused by name with the reason. IMAP STARTTLS (port 143) is not supported yet.

- Commercial activation with encrypted macOS Keychain storage, server-side validation, revocation support, and a 30-day offline grace period.
- Bring-your-own inference support for OpenAI, Anthropic, and local or hosted OpenAI-compatible providers, including connection testing and encrypted API-key storage.
- Needs You, an on-device action queue for messages that appear to need a reply, decision, follow-up, or document review.
- Durable per-recipient voice learning groups sent mail by local style and semantic similarity, incrementally assigns new messages, and balances profile extraction across long-lived groups instead of using only the newest messages (database schema v44).
- Signed automatic updates. Signing is verified working end to end — a CI-built artifact validates against the embedded public key. The delivery endpoint is implemented and begins serving as soon as this release's artifacts are published to it; until then it correctly reports that there is no update rather than erroring.

### Removed
- PGP encryption. It was four IPC commands with no user interface and no callers — nothing in the app could reach it. Its library (`sequoia-openpgp`) was the only copyleft dependency in the project, carrying obligations that complicate commercial distribution, so it was removed rather than kept for unreachable code. The application binary is 1.7 MB smaller as a result.

### Fixed
- **A failed update check left no trace.** Release builds ship without developer tools, so the one place the failure was written — the browser console — could not be read by anyone, including us. Update-check and update-install failures now go to the application log alongside everything else.
- **Removing an account left its credentials in the Keychain.** Mail, folders and messages were deleted, but up to seven credential entries per account survived — including the separately connected Google Calendar grant. They are now removed with the account.
- **A send could hang for an hour with no signal.** The SMTP client was using its library's default one-hour timeout; it is now 30 seconds, matching the rest of the app.
- Archive, delete and draft-save now use the account's actual synced folder list, falling back to the built-in provider names only before the first folder sync. Previously the destination was resolved from a hardcoded table at ten separate places, which disagreed about where iCloud keeps sent mail, and could pick nondeterministically between two candidate folders.

- Recipient voice profiles no longer forget older writing modes when the latest-message window rolls forward. Refreshes merge the cached profile with representatives from every durable style group, raw drafting examples use the same diverse selection, and pre-v44 profiles lazily rebuild into the new store. Voice extraction also accepts valid provider JSON that omits the optional `voice_examples` field, while preserving the last good cache and logging refresh failures.
- **MCP reply quoting silently failed and misreported why.** Drafting a reply through `compose_draft` / `edit_draft` returned *"quoted history unavailable — original body not cached"* and produced a draft with no quoted history — which pushed agents to paste the thread into `body`, landing the user's signature *below* the quote. The message was factually false: the body was cached. `messages.message_id` is stored in three spellings — bracketed `<id@host>` from the IMAP sync (29,257 rows), bare `id@host` minted by `draft_local.rs` / `import.rs` (16 rows), and HTML-escaped `&lt;id@host&gt;` when an agent copies an ID off a rendered surface — and both reply lookups exact-matched it. Any mismatch degraded to "not cached" *and* silently corrupted the emitted `References` header.
  - Lookups are now bracket-insensitive via `message_id IN (?2, ?3)` — deliberately not `trim(message_id,'<>')`, which would defeat `idx_messages_message_id` and scan ~29k rows per reply. The column is not migrated; the two ingress points normalize instead.
  - `compose_draft` / `edit_draft` accept **`reply_to_folder` + `reply_to_uid`**, the same `(account_id, folder, uid)` key the app itself quotes from and the coordinates every read tool already prints. Coordinates win over `reply_to_message_id`; half a pair is `invalid_params`. Both params are optional, so existing callers are unaffected.
  - A quote that cannot be built is now a **hard error** naming the reason and the remedy, raised before the IMAP APPEND and before `edit_draft`'s delete+expunge — so no stray draft is created and no original is destroyed. Success is confirmed explicitly with `+ quoted original`. Deliberate opt-outs (`quote_original=false`, an already-quoted body) stay silent no-ops.
  - Six distinct skip reasons replace the single static string. The swallowed IMAP-connect error (`.ok()?`) and ignored `select_folder` result (`let _ =`) are now matched, logged, and disconnected — the old select-failure path leaked the session — and `parse_message` is wrapped in `catch_unwind` per gotcha #9.
  - `get_reply_source` preferred any folder with a body *row*, including a blank one; it now prefers a non-blank body. An IMAP-fetched body is cached via the new `upsert_body_preserving_metadata` (`INSERT … ON CONFLICT DO UPDATE`), which preserves the six columns `insert_body`'s `INSERT OR REPLACE` would null — `summary`, `summary_model`, `to_json`, `cc_json`, `bcc_json`, `attachment_metadata_checked` — and refuses to overwrite a good body with a blank one.
  - `read_email`'s IMAP-miss branch handed back a bare Message-ID while its cached branch handed back a bracketed one, so the spelling an agent copied depended on cache state. All read tools now emit normalized IDs plus `Folder:` / `UID:`; `read_thread` gained the folder it was missing.
  - The `/cxmail:reply` skill documents the coordinates path and gains an error-recovery step. `format_quoted_history` — byte-contract with `src/lib/utils.ts` and TipTap's `QuotedBlock` — is untouched; its contract test passes unmodified. +32 tests (257 → 289). See gotcha #30.
- Email bodies rendered clipped to a 200px sliver, and email links, "Show images", and the image context menu silently stopped working. The tightened Content Security Policy below is inherited by the sandboxed `srcdoc` iframe used to render mail, which blocked the inline script that measures the message and reports its height. The script now loads from `public/email-frame.js`, so the policy stays strict. Pinned by a regression test; see gotcha #29.
- The updater public key embedded in `tauri.conf.json` did not match the signing key — the comment had lost a character and one byte of the key body was wrong, while the key ID still matched. Every signed update would have been rejected by every installed copy, with no error until the update silently failed to apply. `release-check.sh` now compares the embedded key against the signing key's public half, and `scripts/verify-updater-signature.mjs` validates a real signature end to end.
- Outlook reported "not configured" in any build that did not receive `CXMAIL_MS_CLIENT_ID` at compile time, because the fallback was an empty string. It now defaults to the production public client ID, matching how the Google client ID is handled.
- A `workflow_dispatch` release run could never finish: it addressed the draft release by branch name instead of the tag, failing *after* notarization and leaving the draft holding an un-stapled DMG.

### Changed
- Production credentials now use the macOS Keychain. Outlook uses a PKCE public client with a loopback callback and no client secret. Google is registered as a **Desktop app** client and ships a `client_secret` — not an oversight, and not a Web-application mislabel: Google's token endpoint requires the secret for Desktop clients too, on both the code exchange and every refresh, verified live twice. PKCE is additive for Google, not a substitute, and the "not applicable" carve-out in Google's docs names only Android/iOS/Chrome-app clients. Registering a second Desktop client does not avoid this and has already regressed once; see the comment on `GOOGLE_CLIENT_SECRET` in `src-tauri/src/secrets.rs`. Google treats an installed-app secret as non-confidential by design, so this is not the credential-leak class a Web-app secret would be.
- The macOS bundle builds universally for Apple silicon and Intel and is prepared for Developer ID signing, notarization, and stapling.
- Claude Sonnet 5 requests omit sampling parameters that the current Anthropic Messages API rejects and disable adaptive thinking for CXMail's short email-generation tasks.

### Security
- Tightened Content Security Policy, input validation, TLS-only remote inference URLs, local-only HTTP provider URLs, and paid-release gating.
- Preserved sanitized HTML storage and sandboxed email rendering with scripts disabled.

## 2026-06-02 — Fix ISO-vs-`datetime('now')` time-comparison bug (scheduled send, snooze, follow-up, calendar)

### Fixed
- **Time-based features fired at the wrong instant** (`src-tauri/src/db/{scheduled,snoozed,followup,calendar}.rs`). The frontend/ICS store timestamps as ISO-8601 (`2026-06-03T13:00:00.000Z` — capital `T`, `.000` ms, trailing `Z`), but the "is it due?" scans compared that TEXT column **lexicographically** against SQLite's `datetime('now')` (`2026-06-03 13:00:00` — space separator, no `T`/`Z`). At byte index 10, `T` (0x54) sorts after the space (0x20), so a row whose UTC date equals today never read as "due" until the UTC clock rolled to the next day. Net effect: a 9 AM (13:00 UTC) scheduled email would have fired at ~00:00 UTC the next day (~8 PM local), and calendar events earlier today lingered as "upcoming" until UTC midnight.
- **Fix**: wrap **both** operands in SQLite's `datetime()` so they normalize to the same comparable form — `datetime(send_at) <= datetime('now')`, `datetime(wake_at) <= datetime('now')`, `datetime(remind_at) <= datetime('now')`, `datetime(dtstart) >= datetime('now')`, and `datetime(dtstart) >= datetime(?) AND datetime(dtstart) < datetime(?)` for the calendar date-range scan. This extends the idiom already proven at `src-tauri/src/email/voice.rs:377` (`datetime(m.date) > datetime(?3)`). **Storage format is unchanged** (stays ISO) so the frontend display paths that rely on `new Date(iso)` parsing the trailing `Z` keep rendering correct local time. No schema change, no migration, `CURRENT_VERSION` stays v38.
- **Scope**: 5 query groups across 4 files — `scheduled::list_due`, `snoozed::list_due`, `followup::list_due`, `calendar::list_upcoming` (both account-scoped and all-account branches), `calendar::list_by_date_range` (both branches). `created_at`/`updated_at`/`fetched_at`/etc. (SQLite-native space format via `DEFAULT (datetime('now'))`) and `messages.date` search filters (ISO on both sides) were audited and left untouched.

### Added
- **Regression tests** (`#[cfg(test)] mod tests` in `scheduled.rs`, `snoozed.rs`, `followup.rs`, `calendar.rs`, in-memory SQLite, +9 tests → 180 total). The critical fixture inserts a row dated `date('now') || 'T00:00:00.001Z'` — today at the very start of the UTC day, always in the past yet sharing today's UTC date. A naive 2020/2999 past/future test does **not** catch this bug (it passes lexicographically even when broken); this fixture fails pre-fix and passes post-fix (verified by temporarily reverting the query). Calendar tests also assert all three `dtstart` storage shapes from gotcha #21 (`…Z`, floating `…THH:MM:SS`, date-only `YYYY-MM-DD`) survive `datetime()` without being silently dropped.

## 2026-05-29 — Plain-text meeting-invite calendar detection

### Added
- **Strategy 5 body-invite detection** (`src-tauri/src/email/detect_events.rs::detect_meeting_invite`): detects Zoom / Google Meet / Microsoft Teams / Webex / Jitsi invites pasted into the email *body* (no `text/calendar` MIME part — e.g. forwarded "Sent from my iPhone" invites). Two-signal gate to suppress promos: requires a host-anchored provider join URL **and** at least one of {an invite signature phrase, a parseable labeled date/time}. Webinar/training/workshop/course blasts require the explicit phrase signal and are confidence-capped at 0.7. Confidence tiers: URL=0.7, +datetime=0.85, +phrase+datetime=0.95. Wired into `detect_events()` after Strategy 4; `persist_parsed_metadata` (`src-tauri/src/commands/messages.rs`) inserts at the unchanged confidence ≥ 0.6 threshold. Join-URL regexes mirror `src/lib/meetingLink.ts` exactly (host-anchored, so a bare "zoom" mention won't match), compiled once via `OnceLock`.
- **Named-zone → UTC with per-date DST** (`parse_datetime_tz`, `match_tz` + `TZ_ALIASES`): parses "Month Day, Year HH:MM AM/PM <tz>", resolving Central/Eastern/Pacific/Mountain (full names, "… (US and Canada)" suffix, and 2–3-letter codes, plus UTC/GMT) to IANA zones via the new `chrono-tz = "0.10"` dep (`src-tauri/Cargo.toml`), then to true UTC honoring the DST offset for that calendar date (May Central 09:00 → 14:00Z; January → 15:00Z). Aliases are word-boundary matched (`contains_word`) so "ct"/"et" don't fire inside words like "contact" or "meeting".
- **dtstart emit contract**: recognized tz → UTC `"%Y-%m-%dT%H:%M:%SZ"`; tz unknown-or-absent but a time is present → floating `"%Y-%m-%dT%H:%M:%S"` (no trailing `Z`); no parseable time → `None`, so the caller falls back to a date-only all-day `"%Y-%m-%d"` (existing all-day behavior). DST-ambiguous hours fall back from `.single()` to `.earliest()`.
- **`insert_detected` description column** (`src-tauri/src/db/calendar.rs`): added a `description: Option<&str>` param and a `description` column to the INSERT; `DetectedEvent` (`detect_events.rs`) gained a `description` field (the four pre-existing constructors set it `None`).
- **v38 backfill migration** (`src-tauri/src/db/schema.rs::migrate_v38_backfill_detected_events`, `CURRENT_VERSION` 37 → 38): re-runs `detect_events` over every already-synced message that has no calendar event yet (`LEFT JOIN message_bodies`, `WHERE NOT EXISTS` a `calendar_events` row) and inserts results ≥ 0.6 via `insert_detected`. Keyset-paginated by `messages.id` (PAGE=1000, not OFFSET) so mid-scan inserts can't shift a page window; each page commits in its own `unchecked_transaction`. Idempotent — the `NOT EXISTS` filter plus `insert_detected`'s existing-row guard prevent duplicates and preserve any user-set `dismissed` flag. Per-row insert errors are logged and skipped so one bad row can't abort the run. Unit test asserts the sam@harborline.example Zoom invite backfills to dtstart `2026-05-29T14:00:00Z` and re-runs without duplicating.

### Changed
- **Join URL routed into `description`, not `location`**: the meeting join URL is stored in `description` so the frontend's `extractMeetingLink` (`src/lib/meetingLink.ts`, scan order location → description → raw_ics) lights up the accent-colored "Join meeting" button (`CalendarEventCard.tsx`) without rendering an ugly raw URL — `location` would surface as a visible MapPin line, while `description` is scanned but not displayed. **No frontend changes were needed.**

## 2026-05-04 — Gmail-style threaded conversations

### Added
- **List collapse**: each conversation appears as a single row in the inbox/folder views. The badge shows the full thread size (folder-agnostic) so a 2-message thread with one Inbox + one Sent member still displays "2" in Inbox.
- **Reader thread stack** (`ReadingPane.tsx`): multi-message threads render as a vertical stack of cards (older collapsed, latest expanded). Clicking a collapsed card lazy-loads its body via `fetchBody` (cached in a 30-entry FIFO map), expands inline. Single-message threads render unchanged.
- **Quote-trim toggle** (`src/lib/quoteToggle.ts` + `ThreadMessageCard.tsx`): a "•••" pill below an expanded card body hides any trailing quoted-reply blob. Detection covers `<blockquote>`, `div.gmail_quote`, and the "On … wrote:" lead-in (en/es/fr/ru). The toggle is a React button **outside** the iframe — `EmailFrame` is unchanged, preserving the iframe sandbox posture.
- **Thread fan-out for actions**: archive (`e`), delete (`#` and Trash button), context-menu "Move to Trash", and unsubscribe → "Move to Trash" all expand to every thread member in the displayed folder before issuing the IPC. Cross-folder Sent copies are intentionally untouched (Gmail parity). New helper `src/lib/threadActions.ts::uidsForThreadAction`.
- **Mark-read fan-out**: opening a thread marks every unread sibling in the displayed folder as read on the server, and clears the representative row's `thread_has_unread` flag locally.
- **Aggregated unread state**: `MessageSummary.thread_has_unread` boolean on every list row. The list-item bold/dot styling treats `!is_read || thread_has_unread` as unread, so a read latest with an unread older sibling still highlights the row.
- **DB schema v29 migration** (`src-tauri/src/db/schema.rs`): adds `thread_root_id TEXT` column + `idx_messages_thread_root` index. Backfill runs in Rust (paged) via the new `compute_thread_root_id` helper because a single-pass SQL `SUBSTR/INSTR` cannot parse RFC 5322 whitespace-separated `<id> <id>` references.
- **Message-ID parsing helpers** (`src-tauri/src/email/message_id.rs`): `parse_first_message_id` accepts both bracketed (IMAP raw header) and unbracketed (mail-parser-stripped) shapes; `compute_thread_root_id` derives a stable per-account thread key. 13 unit tests.
- **`get_thread_uids_in_folder` IPC** + TS wrapper `api.messages.threadUidsInFolder` (`src/lib/tauri.ts`).

### Changed
- **List query rewrite** (`db/messages.rs::list_by_folder`, `list_all_inboxes`; `db/inbox_groups.rs::list_messages_for_group`): now uses an `eligible → keys → aggregates → ranked` CTE chain. Partitions by `(account_id, group_key)` so unified inbox never collapses across accounts. `total_count` from a folder-agnostic aggregate so the badge reflects the full thread; folder-eligible representative chosen by `is_pinned DESC, datetime(date) DESC, uid DESC`. SQLite window functions (≥ 3.25) required.
- **Mbox import** (`src-tauri/src/email/import.rs`): now passes `parsed.references` (re-bracketed and joined) into `insert_batch`. Imported conversations now thread correctly.
- **Get-thread query** (`db/messages.rs::get_thread`): now matches `thread_root_id` first; legacy reference-chain match retained as a fallback.
- **MessageRow / MessageSummary**: added `thread_root_id` and `thread_has_unread` fields.
- **`insert_batch` self-computes `thread_root_id`** so sync.rs and import.rs callers don't need to know about the new column.
- **`update_thread_counts_with_conn`** now also calls `update_thread_root_ids` to keep the column current on legacy inserts.

### Fixed
- **SQL injection invariant** (`db/messages.rs::validated_category`): the category string interpolated into list query SQL is now validated against the `EmailCategory` enum. Pre-existing in touched code; addressed during the CTE rewrite.
- **Cached-body selection inheriting stale loading/error**: `loadBody` now clears `isLoading`/`error` on a cache hit so a previously-failed selection doesn't carry its error screen forward to the next message.
- **`thread_has_unread` not clearing in store**: `markMessageRead` now also sets `thread_has_unread: false` on the matched row, so opening a thread immediately drops the bold/dot styling even if the unread member was an older sibling.

### Security
- `EmailFrame.tsx` is **unchanged**. Quote toggling is parent-controlled (React state changes the iframe srcDoc), so the iframe sandbox attribute and `FRAME_SCRIPT` contents do not deepen the existing pre-spec divergence.

## 2026-03-31 — Unified Primary Inbox, Account Groups, Sync Fixes

### Added
- **Default unified primary inbox** — app starts in unified inbox with "Primary" category pre-selected
- **Account group inbox filtering** — click group name in sidebar to view combined inbox for that group only
- Account group–aware category tabs and message counts
- Icon generation script (`src-tauri/icons/generate_icon.py`) with baked squircle mask, all standard macOS iconset sizes
- 15s IMAP connection timeout on all providers (Gmail, iCloud, Outlook)
- 45s per-account timeout in `sync_all_inboxes` — one hung account doesn't block others
- `catch_unwind` around all `parse_message` calls with sanitizer fallback to escaped plain text
- `in_reply_to` index migration (v21) for faster thread count queries
- Account groups — group accounts in sidebar with context menu
- Unsubscribe sender tracking with toast notifications for new mail from unsubscribed senders
- Reading pane retry button on message fetch failure
- Body prefetching during sync (up to 10 per account) for faster message loading
- SQLite busy timeout (5s) for multi-process resilience
- DB schema v19–v21 (account groups, unsubscribed senders, in_reply_to index)

### Fixed
- **Critical**: ammonia HTML sanitizer panicked on `<style>` tag (in both `tags` and `clean_content_tags`), crashing the tokio worker thread and causing infinite "Syncing..." state
- **Critical**: IMAP connections had zero timeouts — dead sockets hung the entire app indefinitely
- **Critical**: `parse_message` panics on certain HTML emails (UIDs 99740, 99724, 229, 2074) crashed sync; now caught by `catch_unwind` with plain-text fallback
- Overlapping rows in virtualized message list — added `getItemKey`, `measureElement` ref, and dedup on append
- Shift-click multi-select broken in unified inbox (UID collisions across accounts) — keyed by `account_id-uid`
- DB Mutex held too long during sync blocked `fetchBody` — split into small lock scopes
- New accounts never got folders synced (Sidebar called `list()` instead of `sync()`)
- Background sync and manual "Sync All" could run concurrently, doubling IMAP connections
- Auto-select first account no longer fires when unified inbox is active

### Changed
- Default initial state: unified inbox + primary category (was: no selection)
- Unified inbox shown for 1+ accounts (was: 2+)
- Sidebar group click → select group inbox; chevron click → collapse/expand (separated concerns)

## 2026-03-29 — AI, Productivity & Compose Enhancements

### Added
- AI email summarization with configurable provider
- AI writing assistant menu in compose modal (generate reply, rewrite, tone adjust)
- Smart replies powered by AI
- Email open tracking with pixel injection
- Snooze messages UI with custom date/time picker
- Snoozed messages list view
- Undo send with configurable delay (default 5s)
- Scheduled send view with edit/cancel
- Email categories with AI-powered auto-categorization (primary, updates, social, promotions)
- Follow-up reminders for sent emails with desktop notifications
- One-tap unsubscribe — detects List-Unsubscribe headers, supports RFC 8058 one-click POST, browser, and mailto
- Email templates — save and apply reusable compose templates per account or globally
- Compose attachments — file picker, drag-and-drop, attachment list with remove, 25 MB limit
- Attachment reminder — warns when email body mentions attachments but none are attached
- Calendar integration — parses ICS/text-calendar invites, displays event cards, RSVP via email
- Remaining IPC wiring for all command modules
- DB schema v3–v7 migrations (categories, follow-ups, tracking, templates, calendar)

### Changed
- Default all accounts to collapsed state in sidebar

### Fixed
- Tracker Dockerfile configuration
- Reverted title bar icon change back to CXMail text

## Earlier Development

### Phase 6: Polish
- App icon iterations (envelope design, rounded rectangle, dark corners)
- RFC 2047 decoder fix for encoded subjects
- Separated account click from collapse behavior
- Account renaming with double-click to edit
- Comprehensive CLAUDE.md documentation

### Phase 5: Plugin System
- QuickJS sandboxed runtime for plugins
- Plugin manifest loading and trigger system
- Example auto-tagger plugin

### Phase 4: MCP Server
- rmcp-based MCP server with 12 tools
- 3 permission tiers: open, confirm, approve
- Standalone binary sharing SQLite database

### Phase 3: Power Features
- Attachment download and inline image rendering
- Folder operations (create, rename, delete)
- Full-text search with Tantivy *(replaced by SQLite FTS5 in 2026-07; Tantivy is no longer a dependency)*
- Conversation threading
- PGP encryption/decryption support *(removed 2026-08-05 — see Removed under 1.0.0)*
- Bayesian spam filter
- JMAP protocol support
- Email import (mbox format)
- Mail rules engine

### Phase 2: Compose & Multi-Account
- Compose modal with TipTap rich text editor
- SMTP send with Gmail XOAUTH2 and iCloud LOGIN auth
- Reply, forward, reply-all with quoted original
- Draft saving to IMAP Drafts folder
- Unified inbox combining all accounts
- Multi-account UI with per-account folder trees and color coding
- Outlook account support (Microsoft OAuth2)
- iCloud account support (app-specific passwords)

### Phase 1: Foundation
- Tauri 2 + React 19 + TypeScript project scaffold
- SQLite schema with migration system
- Unified error types and AppState
- macOS Keychain wrapper (later replaced by file_store for dev)
- OAuth2 PKCE flow for Gmail
- IMAP client with XOAUTH2 auth
- MIME parser and HTML sanitization (ammonia)
- Database CRUD operations
- Complete React frontend
- All IPC commands for accounts, folders, and messages

### Infrastructure
- OAuth2 debugging: token exchange logging, URL-decode auth code, event emission
- IMAP debugging: manual server greeting, tokio-native-tls compat layer, spawn_blocking for async-std
- Switched from macOS Keychain to file-based credential store for dev builds
