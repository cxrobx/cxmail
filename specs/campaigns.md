# Campaigns

**Status:** Implemented 2026-11-29 (design approved and built end to end).
**Related:** `specs/mcp.md` (agent boundary), `specs/mcp-send-approval-bridge.md` (why
`send_email` stays disabled), `specs/scheduled-send-reliability.md` (claim-before-send),
`remote/README.md` (reviewed-draft send, digest binding), `specs/security.md`.

## Why

All mail goes through one harness, CXMail, cold outreach included. Agents research and
draft. A person approves a campaign once, and CXMail's signed binary sends it within
limits that person set. Replies land in the same inbox, so CXMail can stop a sequence
the moment someone answers.

## The one rule this must not break

**No agent can cause mail to be delivered.** Agents can prepare campaigns. Only a human
action can approve or resume one. `send_email` stays disabled, and no MCP tool approves,
launches, resumes or raises a limit. Every limit an agent can touch moves in the safe
direction only: pause, stop, remove a recipient, or add to suppression.

## Concepts

| Term | Meaning |
|---|---|
| **Campaign** | A sender account, a sequence of 1–3 steps, a recipient list, limits, and a status. |
| **Step** | A subject template, a body template and a delay (days after the previous step, step 1 = 0). Step N goes to a recipient only if they haven't replied, bounced or unsubscribed. |
| **Template** | Plain text or simple HTML with `{{slot}}` placeholders. The campaign declares its slots (`first_name`, `company`, `link`, …). Any undeclared `{{…}}` is a validation error. |
| **Recipient** | An email address plus a value for every declared slot. A recipient missing a slot value is **excluded**, never sent with a blank. |
| **Campaign account** | An account with `campaign_sender = 1`. People can toggle it in Desktop Settings → Campaigns or Remote Campaign settings. MCP can enable eligible domains and disable any sender. Use a dedicated outreach mailbox to reduce reputation risk to primary domains. |
| **Suppression list** | Global across all campaigns: addresses and whole domains that are never sent to. Unsubscribes and hard bounces are added automatically. People and agents can add to it; only a person can remove from it. |
| **Approval** | A human decision bound to fingerprints of exactly what will go out (below). |

## Statuses

`draft → approved → sending ⇄ paused → completed | stopped`

- `draft`: agents and people can edit anything.
- `approved`/`sending`: the content and list are frozen. An edit to any step or the
  recipient list, or adding recipients, moves the campaign to `paused` with
  `needs_reapproval = 1`, and the change has to be approved before sending resumes.
  Adding recipients is a **delta approval**: the person approves only the new rows, and
  the approval records the new list fingerprint.
- `paused`: nothing sends. Set by a person, by an agent (`campaign_pause`), or by a
  stop rule (with the reason recorded).
- `stopped`: terminal, set by a person or an agent. Nothing more sends, but a stopped
  campaign may never have sent anything at all (an agent replacing its own draft used to
  stop the old one). The UIs read that as **"Stopped · never sent"** and list Stopped
  and Completed separately, never together as "Finished" or "Done".
- `completed`: every recipient has finished every step or was excluded.

### Start date

A campaign may carry a planned **start date** (`campaigns.start_date`, v72): a calendar
day in the account owner's local time, `YYYY-MM-DD`, or NULL for "as soon as approved".
It is for holding an approved campaign while its inbox warms up or another plan runs
first. It is not a status: an approved campaign waiting for its date reads as
**"Scheduled · Dec 14"** (`CampaignSummary.scheduled`) on every surface, and pause, stop,
resume and the state machine above are unchanged.

- **Runner:** `claim_next_send` skips a campaign whose start date is after today's local
  day; an unparseable stored date skips too (fails closed). On the day, sending begins
  when the window opens. Waiting is not a pause and posts no notice.
- **Approval:** the approval row records the date shown (`campaign_approvals.start_date`)
  and the approval screen shows it. Expiry is `ttl` days after the later of the approval
  time and the start day's window opening, so a campaign planned weeks out keeps its full
  approval window from the day it starts. `next_send_at` never precedes the start.
- **Who may change it** (`db::campaigns::set_campaign_start_date`), only while nothing
  has been sent or claimed (`sends_total = 0`) and never on stopped/completed; a new date
  must be today or later and at most 365 days out:

| Who | Draft | Approved |
|---|---|---|
| A person (Desktop `set_campaign_start_date`, Remote `POST /api/campaigns/start-date` → `cxmail-mcp remote campaign-start-date`) | set, move, clear | set, move earlier or later, clear. The latest approval's expiry is re-anchored to the new date, but its base stays the approval time, so clearing never renews an old approval. |
| An agent (MCP `campaign_create`/`campaign_update` `start_date`) | set, move, clear | move **later** only, and only to a day the current approval still covers. It can delay mail, never speed it up or stretch an approval. |

  Changing only the date never pauses the campaign or asks for re-approval: the content
  and list fingerprints are untouched, and an earlier date is a person's call. The
  agent-shell hook denies `cxmail-mcp remote campaign-start-date` like `campaign-approve`,
  since Remote's person rule would let a shell bring a date earlier.

### Postal address line

`campaigns.show_postal_address` (v83, default 1) decides whether a campaign's emails print
the postal address under the unsubscribe line. Previews and the runner read the same flag,
so the preview is what sends. Off removes that line only.

- **People only** (`db::campaigns::set_campaign_show_postal_address`): Desktop
  `set_campaign_show_postal_address`, Remote `POST /api/campaigns/mailing-address` →
  `cxmail-mcp remote campaign-postal-address <id> show|hide`, a form of the subcommand the
  agent-shell hook already denies. No MCP tool sets it. Refused on stopped/completed.
- **The saved address is still required** to approve, resume or send, shown or not.
- **Nothing is undone.** The footer is outside both approval fingerprints and the email
  check. The change applies from the next send, follow-ups included. It leaves `updated_at`
  alone and the plan reader ignores its events, so prepared wording doesn't go stale; an
  applied plan open for approval does reload, because its screen shows the footer.
- Each change logs `mailing_address_shown` or `mailing_address_hidden`. A Mac that doesn't
  send the field prints the address, so clients read a missing field as shown.

### Deleting

A campaign with **zero rows in `campaign_sends`** (no send was ever claimed, in any
status) that is not `sending` can be deleted, with its steps, recipients, approvals and
events, in one `BEGIN IMMEDIATE` transaction (`db::campaigns::delete_campaign`), so the
runner can't claim a send between the check and the delete. Anything that sent keeps its
history: the refusal says "This campaign has already sent N emails; stop it instead so its
history is kept." `CampaignCounts.sends_total` carries the row count so the UIs only offer
Delete when it would succeed.

| Who | May delete |
|---|---|
| A person (Desktop IPC `delete_campaign`, Remote `POST /api/campaigns/delete` → `cxmail-mcp remote campaign-delete`) | any zero-send campaign except one that is `sending`, including approved-but-not-yet-sent |
| An agent (MCP `campaign_delete`) | only zero sends **and** zero `campaign_approvals` rows **and** status `draft` or `stopped`, so it can clean up drafts it made but never anything a person approved |

The actor decides the rule: `desktop` and `remote` are people; every other actor gets the
agent rule, so a new caller fails safe. Deleting only removes mail that would have gone
out, so it is the safe direction and the agent-shell hook does not deny `campaign-delete`.

## Approval binding

An approval row records:

- `steps_sha256`: SHA-256 over the canonical JSON of every step (subject, body, delay, order).
- `list_sha256`: SHA-256 over the sorted, canonical recipient rows (email lowercased + slot values).
- what the runner checks: the sender account, limits (`daily_cap`, `min_gap_seconds`, window), `expires_at`, the approver surface (`desktop` | `remote`), and the timestamp.

A yes also names `terms_sha256`, the third fingerprint a screen gets with a campaign and
its preview. It covers what the other two don't: the start date, days, hours, daily limit,
gaps and expiry; the sending account, its address, name and signature; the postal address
line; and where the campaign stands (status, what needs approving, when the latest approval was given
and ends, and which pause it is in).
Approving, resuming and approving prepared wording all compare it inside the write
transaction and refuse with `fingerprint_mismatch`, so a start date moved on another device,
or a campaign paused behind the question, is never approved by an old yes. Remote answers
400 to an app too old to send it. What happens by itself changes nothing here: `approved` and
`sending` read the same, and editing one email copies the approval with its time. It isn't
stored and the runner doesn't use it.

Every change to a campaign takes the write lock before it reads (`write_lock`), so a limit
or a person added while an approval lands always asks for a new one.

Before **every** send, the runner recomputes both fingerprints from the current rows and
refuses (pausing the campaign with reason `fingerprint_mismatch`) if they differ from the
latest approval. That is the same rule as Remote's reviewed-draft digest: what was
approved is exactly what leaves.

The approval screen shows the sender, each step's raw template, **three fully rendered
samples** (first, last, one random), the recipient count, excluded rows and why
(suppressed, missing slot, duplicate, invalid address, previously emailed from this
account), the limits and the expiry. Approval is one deliberate action ("Approve and
start"), not a toggle.

### Who can approve

- **Desktop:** a Campaigns view in the app, through a Tauri IPC command. IPC validates
  all input (invariant 5).
- **Remote (phone):** an authenticated Remote web session (`remote/`), using its existing
  auth. The Remote server calls a signed-helper subcommand.

Approval and resume must not be reachable from the MCP, in-process or HTTP. The signed
helper's approve/resume subcommands require the approval payload to carry the three
fingerprints the person was **shown** (as Remote's `send-draft` takes the reviewed digest),
so an approval can't be for content nobody saw.

**Residual risk, named:** an agent with a shell could run the signed helper's subcommand
directly, as it already could with `remote send-draft`. Mitigations: (1) a Claude Code
PreToolUse rule in `~/.claude/hooks/` denies direct shell invocation of
`cxmail-mcp remote campaign-approve|campaign-resume|send-draft` with a message pointing at
the human surfaces; (2) blast radius is bounded by campaign-account-only sending,
caps, suppression and automatic stop rules; (3) every approval posts a macOS
notification and appears in Remote, so an approval you didn't make is visible at once.

## Sending (the runner)

- Runs inside an always-on **signed** process that already holds send credentials,
  without the desktop app being open. Prefer a tokio task in the `cxmail-mcp` HTTP
  LaunchAgent process; the implementation must confirm that process's keychain access
  and document the choice.
- **Claim before send, never retry ambiguity** (as `scheduled-send-reliability.md` and
  `remote/scheduled.py` do): a send row moves `pending → sending` in one transaction
  before SMTP. A crash or timeout mid-send leaves it `sending` → reported as `unknown`,
  never re-sent.
- **Limits:** a per-account daily cap counted across *all* campaigns (default 30, hard
  ceiling 200), a minimum gap with jitter between sends (default 90–180 s), a sending
  window in the account owner's local time (default weekdays 08:00–18:00), and an
  approval expiry (default 14 days; at expiry → paused, reason `approval_expired`).
- **Send path:** builds the message through `smtp::deliver` (the Bcc-safe path), one
  recipient per message, no Cc or Bcc, no attachments in v1. Adds `List-Unsubscribe:
  <mailto:sender?subject=unsubscribe>` and `List-Unsubscribe-Post` only if a one-click
  HTTPS endpoint exists (it does not in v1, so mailto only). Footer: one unsubscribe line
  plus the postal address from Settings. **A campaign can't be approved while no postal
  address is set** (CAN-SPAM). Signature appended as in compose.
- **Follow-up steps** reply in the same thread (`In-Reply-To`/`References` set to the
  previous step's Message-ID, subject `Re: …`) unless the step sets its own subject.
- Pre-send checks per recipient, every time: not suppressed (address or domain), status
  still eligible, no reply recorded, fingerprints match, campaign still `sending`, cap
  and window allow it.

### Verified mailboxes on managed installations

The local CX Ventures sourcing job opts this Mac into `require_verified_mailbox` in
`campaign_settings`. It installs the evidence table, `cx_outreach_current` view and
claim guards together. The runner joins the view on the exact recipient before every
step, skipping held rows. The guards also abort any unverified claim from older clients.
The view requires a positive mailbox result under 30 days old and MX under one day
old. A missing view on an opted-in installation fails closed. Installations without
this setting are unaffected. No campaign approval or ordinary email uses this table
as authorization. Schema changes to campaign recipients or sends must preserve the
view, its backing table and both triggers on managed installations.

### Email check

An owner can run their own check on every cold email and have CXMail refuse to send what
didn't pass. CXMail judges nothing: it hands out the exact words, keeps the verdicts and
enforces them.

- **Off until used.** The first recorded verdict sets `require_email_check` in
  `campaign_settings`. Setting it to `0` turns the check off. Other installs see no change.
- **A verdict belongs to one person and one text.** Its fingerprint is a SHA-256 over the
  address and the rendered subject and body of every step, before the signature and postal
  footer that every campaign shares. Any later edit makes a new fingerprint, so that email
  counts as not checked. Once the first email is sent, a follow-up is checked with the subject
  that person really got, because that is the one it answers.
- **Held or not checked means not sent.** The runner skips that recipient and carries on with
  the rest. A follow-up needs the same clearance as the first email. The same transaction that
  claims a send writes `campaign_sends.check_sha256`, and two triggers abort a claim whose
  fingerprint isn't cleared. The app and the `cxmail-mcp` HTTP process both send and can be
  different versions, so an older copy stops too instead of sending unchecked. The upgrade that
  adds them is all or nothing, and no verdict can turn the check on while a trigger is missing.
- **Send anyway** is a person's action, on Desktop, Remote and iPhone, one email at a time
  with a confirmation. It is bound to the fingerprint on screen, is refused once the campaign
  would send other words, is refused by a development Remote (no sign-in), is logged as
  `held_email_allowed`, and survives a later check of the same words. The campaign still
  needs its own approval, and caps, windows and suppression still apply. MCP has no such tool.
- **The check's own commands** are `cxmail-mcp remote campaign-check-emails <id>`, which lists
  every email still to send, and `campaign-check-record`, which reads
  `{"campaign_id", "verdicts": [{"recipient_id", "content_sha256", "passed", "reasons"}]}` on
  stdin. An agent may run both: they can hold an email or clear it, never approve or send.
  A running campaign with prepared wording waiting lists both versions of an email. A draft
  lists only the prepared one, because approval refuses the text it replaces. Each email says
  whether it is `cleared`, `allowed` by a person, or `proposed` (prepared wording).
- **Human release from a shell** is `remote campaign-approve --email <id> <recipient_id>
  <content_sha256>`, which Remote calls. It is a flag of `campaign-approve` so that the
  agent-shell rule above already denies it.
- `email_check` in the detail and preview payloads holds the counts and everyone who didn't
  simply pass, with reasons. The sending forecast leaves held emails out.

An agent could record a pass without checking anything. That gains it nothing it didn't have:
before this setting every email in an approved campaign was sent.

### Editing one email

A person can change one recipient's email, even in an approved campaign, without approving
everyone again. The text everybody gets stays with the campaign.

- **What can change.** Only the parts written for that person: the slot values its templates
  use, or the subject, first email and follow-up when an experiment assigned the text. The
  screens show the whole email as it would be sent while somebody types. A part can't be
  empty, hold `{{`, `}}` or `<`, or carry invisible characters, and a subject is one line.
  An email whose template needs a value the person doesn't have opens with that reason instead.
- **When.** Until their first email is attempted. An ended campaign, an excluded person and a
  draft with newer prepared wording waiting are refused with the reason on screen.
- **A person's save is the approval of that email.** It copies the latest approval with new
  fingerprints and the same creation time, dates, limits and expiry, so an edit never extends
  an approval, resumes a paused campaign or approves anybody else's text. When the campaign no
  longer matches its approval, the save is refused. In a draft nothing is approved.
  Changing an approved email while new people wait for approval turns that approval into a full
  one, so the preview stands for everybody again and not only the new people. Its samples also
  include up to ten emails edited since the last approval, labelled Edited.
- **It is bound to what was on screen.** Opening an email returns one `revision`: a SHA-256 over
  the person and address, the approval in force, the templates, the parts and the suggestion. A
  save or a discard gives it back, and any change since returns `fingerprint_mismatch`. So a
  screen opened before an approval, or before a suggestion was replaced, can't act on what it
  never showed.
- **New words are not checked words.** With the email check on, an edited email waits until it
  passes. Remote runs the owner's check straight after a save (`CXMAIL_EMAIL_CHECK`).
- **An agent can only suggest.** `campaign_edit_email` changes a recipient nobody has approved
  at once, like any draft edit. For an approved one it stores a suggestion in `campaign_edits`.
  That one email then waits and everyone else keeps sending. A person sees the old and new
  versions and picks **Use this** or **Discard**. A new suggestion replaces the last. An agent
  can't take one back, because that would restart the email without anybody looking. One written
  for words that changed since can only be discarded.
- **The wait is enforced twice**: the runner skips that recipient, and two triggers on
  `campaign_sends` abort the claim of an older copy that doesn't know about suggestions.
- `campaign-check-emails` also lists suggested words, as `proposed` with their `slots`, so a
  verdict is there before a person decides.
- **From a shell** a person's edit is `remote campaign-approve --edit` and `--discard-edit`,
  which Remote calls. They are flags of `campaign-approve` for the same reason as `--email`.
- Every edit, suggestion and discard is logged with the text before and after.
- **A suggestion can say why.** `campaign_edit_email` takes an optional `reason`, one line of up to
  300 characters. The iPhone shows it above the new words, and it is part of the `revision`.
- **Leave one person out.** `POST /api/campaigns/leave-out {campaign_id, recipient_id, revision}`
  (helper: `campaign-approve --leave-out`, JSON on stdin). People only, before that person's first
  email. The row stays as `excluded` / `removed`, also in a draft: an approved list keeps matching
  its approval, everyone sees who was left out, and an agent can't add them back.
- `campaign-email` returns `ending`: the signature, the "no thanks" line and the address as this
  campaign prints them, so a screen can show the finished email.

## Stop rules (read from the inbox CXMail already syncs)

| Signal | Effect |
|---|---|
| Any inbound message from the recipient's address after their first send, or one whose `In-Reply-To`/`References` matches a sent campaign Message-ID | recipient → `replied`; no further steps. Shown in the campaign view with a link to the thread. |
| A DSN / bounce for a sent Message-ID (`multipart/report`, mailer-daemon) | recipient → `bounced`; hard bounce → suppression. |
| A reply whose subject or first line is "unsubscribe" / "remove me" (case-insensitive) | recipient → `unsubscribed`, address → suppression. |
| Bounce rate > 5 % after ≥ 20 sends, or 3 bounces in a row | campaign → `paused` (`bounce_threshold`), notify. |
| Unsubscribe rate > 3 % after ≥ 20 sends | campaign → `paused` (`unsubscribe_threshold`), notify. |

The stop-rule scan runs on the runner's tick against `cxmail.db` (read-only queries) and
must not depend on the desktop app being open: the helper's sync keeps messages current.

## Agent surface (MCP tools)

All tools return fenced output as other tools do. None of them sends.

| Tool | Does |
|---|---|
| `account_set_campaign_sender` | enable an eligible configured account by ID or email, or disable any account and pause its approved and sending campaigns |
| `campaign_set_postal_address` | set the global CAN-SPAM footer address (non-empty, up to 500 characters); applies from each campaign's next send, approves nothing, and never clears the address |
| `campaign_create` | name, sender account (must be a campaign account), slots, steps, optional `start_date` → `draft` |
| `campaign_update` | edit steps, slots, limits (limits only within ceilings; editing a non-draft campaign triggers `needs_reapproval`), or `start_date` (see Start date: later only once approved, no re-approval) |
| `campaign_add_recipients` | rows of email + slot values; dedupe, validate, report exclusions |
| `campaign_remove_recipients` | always allowed (safe direction) |
| `campaign_edit_email` | change parts of one person's email; on an approved email it only suggests, and that email waits for a person (see Editing one email) |
| `campaign_preview` | renders N recipients exactly as they'd be sent, with exclusions |
| `campaign_status` / `list_campaigns` | counts per status, sends today, next send time, start date and `scheduled`, stop-rule events, replies with thread refs |
| `campaign_pause` / `campaign_stop` | always allowed |
| `campaign_delete` | only a never-sent, never-approved campaign in `draft` or `stopped` (see Deleting) |
| `suppress_address` | add an address or domain to suppression |

MCP checks the configured mailbox's email domain against a built-in consumer-domain
list and the exact primary domains in **Desktop Settings → Campaigns → Protected sender
domains**. The migration seeds `cxventures.io`, `artistadvisory.io`, `pocketbuddy.org`,
`chrisx.art`, and `teacherhero.org`. People can still enable blocked accounts in
Desktop or Remote. Each flag change records the account, email, actor surface, previous
and new values, and UTC timestamp in `campaign_sender_audit`. Disabling pauses approved
and sending campaigns in the same transaction. Enabling does not resume them.

**Residual risk.** Exact domain matching leaves unlisted consumer and custom domains,
including unlisted subdomains, eligible. An agent can enable a mailbox that shares a
brand or sending infrastructure with a primary domain, or disrupt outreach by turning
a sender off. Campaigns still require human approval and resume. The domain policy
applies to MCP enables and does not change existing sender flags.

No `campaign_approve`, `campaign_resume`, `campaign_launch` or suppression removal over
MCP, ever. A test asserts the MCP tool list contains no tool whose name or description
offers any of them.

## Human surfaces

- **Desktop:** a Campaigns entry in the sidebar. List (status, progress, replies, today's
  sends; filters All / Needs approval / Sending / Paused / Stopped / Completed). Detail:
  steps, recipients with per-row status, the approval screen above, Pause/Resume/Stop,
  Delete for a never-sent campaign, the reapproval banner, and the event log. Settings: campaign-account
  toggle per account, protected sender domain list, postal address, suppression list.
- **Remote (web):** campaign list (chips All / Needs review / Active / Paused / Stopped /
  Completed) and detail, approval screen, pause/resume/stop, two-tap Delete, and
  Campaign settings (campaign-account toggle per account, postal address), so a headless
  Mac needs no screen session to set campaigns up. Suppressions stay desktop-only.
  The native iOS app (`ios/`) uses the same endpoints: list (sections Needs review /
  Active / Paused / Drafts / Stopped / Completed), detail, approval, settings and Delete.
- **Notifications:** approval made, campaign paused by a stop rule, campaign completed,
  a daily digest (sent, replies, bounces).

## Data (cxmail.db, next migration)

`campaigns`, `campaign_steps`, `campaign_recipients` (status: `pending|active|replied|
bounced|unsubscribed|excluded|done`, with `exclude_reason`), `campaign_email_checks` (one
verdict per recipient and text, see Email check), `campaign_edits` (at most one suggested
edit per recipient, see Editing one email), `campaign_sends` (one row
per recipient × step: status `pending|sending|sent|failed|unknown`, Message-ID,
timestamps), `campaign_approvals`, `campaign_events` (append-only audit),
`suppressions` (address or domain, source, created_at), and the `accounts.campaign_sender`
column. No credentials and no rendered bodies beyond what's needed for audit (store the
rendered subject and the Message-ID; re-render from approved templates).

## Done means

- Unit tests: rendering (declared slots, undeclared → error, missing → excluded),
  canonical fingerprints (stable, byte-sensitive), approval binding refusal, the
  claim/never-retry rule, caps across campaigns, the window, the stop-rule parsers
  (reply match, DSN, unsubscribe), delta approval, MCP tool-list guard.
- An end-to-end run against a local SMTP sink, plus **one** real campaign sent only
  to the owner's own addresses (the owner's accounts in CXMail), covering approval,
  send, a follow-up step, reply-stop and unsubscribe.
- `cargo test --workspace`, frontend build/tests and `remote/test_server.py` green.
- Docs: this spec, `specs/README.md` row, `specs/mcp.md` tool list, `specs/database.md`,
  CHANGELOG, gotchas for anything surprising.

## Implementation decisions (2026-11-29)

1. **Always-on runner host:** `cxmail-mcp --http` (`com.cx.mcp.cxmail` LaunchAgent) hosts
   `spawn_campaign_runner` on a 30 s tokio tick (`CXMAIL_CAMPAIGN_TICK_SECS` overridable for
   tests), posting macOS notifications via argv-safe `osascript` (honouring
   `CXMAIL_DISABLE_NOTIFICATIONS=1`) and a daily digest after 18:00 local time. Because the
   loose `cxmail-mcp` binary is signed with the same Developer ID identity as `CXMail.app`
   (refreshed on every `/ship`), it shares Keychain ACL access for SMTP OAuth2/password
   credentials without the desktop app open. The desktop app also invokes `run_tick` in its
   30 s scheduler loop as a fallback and emits `"campaigns-changed"` for live UI refresh;
   every send claim runs inside `BEGIN IMMEDIATE` in SQLite, so concurrent ticks can never
   double-claim a row.
2. **Schema v67:** adds `accounts.campaign_sender INTEGER NOT NULL DEFAULT 0` plus
   `campaign_settings`, `suppressions`, `campaigns`, `campaign_steps`,
   `campaign_recipients`, `campaign_sends`, `campaign_approvals`, and `campaign_events` in
   `crates/cxmail-db/src/db/campaigns.rs`. `campaign_steps.delay_seconds_override` is an
   internal/test-only override and is never exposed over MCP.
3. **MCP fencing & tool guard:** all campaign MCP tools (`account_set_campaign_sender`, `campaign_set_postal_address`, `campaign_create`,
   `campaign_update`, `campaign_add_recipients`, `campaign_remove_recipients`,
   `campaign_preview`, `campaign_status`, `list_campaigns`, `campaign_pause`,
   `campaign_stop`, `campaign_delete` (added 2026-12-01), `suppress_address`) are
   registered in `UNTRUSTED_OUTPUT`. A unit test
   (`mcp_tool_list_never_offers_campaign_approval_resume_launch_or_unsuppress`) asserts the
   exposed tool catalog contains no approval, resume, launch, limit-override, or
   unsuppression capability.
4. **Human surfaces:**
   - **Desktop:** `Campaigns` sidebar entry (priority badge: `needs_approval` > stop-rule
     pause > active sending), `CampaignsView` (campaign list, a headline, the people beside
     one finished email, and one approve question that holds the exact fingerprints of what
     is on screen), and `Settings → Campaigns` (`CampaignsSection`) for per-account
     `campaign_sender` toggles (automatically pausing active campaigns if disabled), the
     CAN-SPAM postal address, and global suppression management.
   - **Remote (web):** `GET /api/campaigns`, `GET /api/campaign`, `GET /api/campaign-preview`,
     and CSRF-guarded `POST /api/campaigns/{approve,resume,pause,stop,delete}` backed by
     `cxmail-mcp remote campaign-*` signed-helper subcommands requiring matching 64-hex
     `(steps_sha256, list_sha256, terms_sha256)` digests. Added 2026-11-30: `GET /api/campaign-settings`
     and CSRF-guarded `POST /api/campaign-settings/{sender,postal-address}`, backed by
     `campaign-settings`, `campaign-sender <account> on|off` and `campaign-postal-address`
     (JSON on stdin). Turning a sender on posts a macOS notification; turning one off pauses
     its active campaigns, as on the desktop.
5. **Shell guard:** Rule 11 in `~/.claude/hooks/deny-secret-exposure.sh` denies direct Bash
   invocation of `cxmail-mcp remote campaign-approve|campaign-resume|campaign-sender|campaign-postal-address|send-draft` with a reason
   pointing at CXMail Desktop and CXMail Remote.
6. **Wording waiting for a draft:** the draft's stored steps are the text its prepared plan
   replaces, so ordinary approval of that draft is refused on every surface until the plan is
   applied, and its preview lists the reason as a blocker. One check, `stage::wording_waiting`,
   answers for all of them. Any new way to approve a campaign must call it. Full rule:
   `docs/draft-links.md`.
7. **Another Mac:** with `campaign-host.json` present, the desktop's list, review, approve,
   resume, pause, stop, delete, start date, address switch and one person's email (edit,
   discard, send anyway, leave out) go to Remote on the Mac that sends. Everything else
   refuses there instead of writing to a database no campaign runs from.


## Experiments and outcome review (v74)

Desktop → Campaigns → Results reads a prepared JSON plan from a file the user
chooses, or from `~/Library/Application Support/CXMail Outreach/<campaign_id>.json`.
Reading changes nothing. The user can inspect each recipient, both texts and
the sender, then select **Pause and stage for approval**. Staging checks the two
displayed fingerprints and the exact current pending IDs under an immediate
transaction. No tool enrolls or approves anyone. A human must review and approve
again after staging. This version freezes enrollment and experiment copy.
A two-step campaign can have two to six labels. Example file for pending IDs 11 and 12

```json
{
  "campaign_id": "cmp_example",
  "sender_name": "Sam",
  "assignments": {
    "11": {"variant":"A", "timezone":"America/Denver", "district":"north",
           "subject":"Sample", "opener":"Would a sample help?", "followup":"Here is an example."},
    "12": {"variant":"B", "timezone":"America/Chicago", "district":"south",
           "subject":"Activity", "opener":"Here is an activity.", "followup":"Would a second example help?"}
  }
}
```

Use plain text with all variables resolved. A null district disables the
organization limit for an individual address, useful for public email providers.
The serialized plan is part of the steps fingerprint. Earlier clients computing
the legacy hash cannot claim an experiment. The sender label applies to the
campaign. Previously contacted people retain original copy and timing. Every
active variant gets a sample in approval. Both preview and claim apply the same
step override before signature, unsubscribe line and footer assembly.

On iPhone the proposal and the rendered approval preview share one review.
The preview projects the pending assignments on a read-only connection and
includes the new steps digest, list digest and source version. Only the final
human confirmation can apply and approve the assignment in a single transaction.
Changed files, live edits, delivery races and replayed requests fail closed.
A link to an applied experiment opens progress even when the plan file is gone.

An assigned recipient must be inside both the sender's and their own local
window. For grouped contacts a previous claim in the last 24 hours on the
district or domain blocks another touch, across accounts and campaigns.
Unknown delivery counts. Among eligible campaigns the runner prefers fewer
successful sends today and breaks ties by creation time. It enforces the same
account-wide daily ceilings and gap as before.

The estimate uses current queues, previous sends, district spacing, step delays,
the midpoint of the configured gap and half-hour retries. It approximates other
campaigns as having work ready until their approval expires. The selected
campaign's estimated finish assumes continued human renewal. The forecast stops
at 366 days or two million candidate checks. It never changes a send time or an
approval. No holiday calendar is applied.

Reply classification reads the synced reply and suggests a class, with ambiguous
messages left for review. All replies, including automatic replies, still stop
further steps. In Recipients, correct a suggestion or record an outcome.
Independent flags count once per recipient. Manually clearing one persists an
override. No analytics write changes eligibility. Delivery health includes
failures, unknown sends, and, when imported, aggregate domain authentication.

The desktop results view pairs a reply with the sent step named by its
In-Reply-To header. Without a direct match, it labels the last step sent
before the reply. New sends retain their rendered plain text. Historical
copies come from a matching account, sender and Message-ID in Sent, or the
view indicates that the text is unavailable. The personal reply action
rechecks the message and suppression state before opening the threaded
composer. It never sends mail or restarts the sequence.
