# CXMail Remote

A thin web client that puts the Mac's CXMail on a phone, over Tailscale only.
It is not a second mail client: there is no sync, no IMAP and no credentials here.
Sending goes through CXMail's own signed binary, after you review the draft.

The native SwiftUI phone companion in [`../ios/`](../ios/README.md) uses this same
API, authentication and exact-draft send review. The web client remains supported.

| Does | How |
|---|---|
| Inbox (Primary / Unread / Starred / Updates / Promotions / Social / All), per account | reads `cxmail.db` **read-only** (`mode=ro` + `PRAGMA query_only`) |
| Native search | Fast FTS5 results, then `/api/search`: shared Rust operator/date parsing, weighted BM25, attachment passages and local semantic retrieval merged with reciprocal rank fusion. Ranked snapshots keep pagination stable; account visibility and semantic opt-out are rechecked. |
| Read a message and its thread | stored ammonia-sanitised HTML, or the signed helper's sanitized preview when the body is not cached; fetched HTML stays in a bounded 15-minute memory cache, never written to SQLite by this service. No-script CSP and blocked remote images apply to both paths. The human-reader adapter verifies and removes the MCP's matching-nonce envelope and excludes server-note blocks before parsing the preview/header format. MCP diagnostic headers and agent safety markers are never displayed as body text; AI consumers keep the original fenced output. |
| Archive, star, read/unread, move | calls the shared `cxmail-mcp` HTTP server (`127.0.0.1:18704`), which does the IMAP work and tells the app over the bridge socket |
| Reply, reply all, new message | `compose_draft`, then optionally **Review & send** |
| Drafts tab, **send** | `cxmail-mcp remote preview-draft` shows every From/To/Cc/Bcc and attachment name and records a SHA-256 of the stored draft. `cxmail-mcp remote send-draft` refetches the draft and checks the digest before sending the original MIME body with its attachments and inline images. It then expunges that one draft UID. Send needs two taps. |
| Native **Schedule send** | the same reviewed draft reference + digest, queued durably by this LaunchAgent; an atomic claim invokes the signed `send-draft` once when due. The phone can be closed. View outcomes or cancel pending sends from the clock in Drafts. |
| Home Screen app | `apple-touch-icon` PNG, `viewport-fit=cover`, locked zoom, a floating glass tab bar (Inbox · Unread · Drafts · Sent · Search; New is the pencil top right) like Telly's, a pushed reader with a bottom action toolbar, edge-swipe back and pull to refresh (Safari's own gestures are gone in a standalone app) |
| Long-press a message (right-click on a Mac) | Open in Session, Ask in Chat, Reply, Reply all, Archive, Star, Mark read/unread, Move to…, Move to Trash (`delete_email` without `permanent`, so recoverable) |
| **Open in Session** | `t3 thread start` in the repo `resolve_project_repo` maps the sender to (the desktop's resolver), else the home project, with the desktop handoff's prompt. Uses `~/.t3/bin/t3` first: Homebrew's copy can lag the T3 server's database |
| **Chat bubble** | `cxmail-mcp remote chat [<account> <folder> <uid>]`: the desktop chat panel's own launch (`chat::assemble_launch`), flags (gotcha #64) and permission gate (`chat::pump_stdout`), spoken as JSON lines. One chat at a time; the phone long-polls `/api/chat/events`. Its sessions live in `claude-chat-remote`, apart from the panel's. Stopped after an hour without a poll, and whenever this server goes away (EOF) |

It needs CXMail running on the same Mac (for sync), the `cxmail-mcp` HTTP LaunchAgent (for changes), and a CXMail build that has the `remote` subcommand (for sending; an older build answers "Ship the update on the Mac first").

## Run

```bash
remote/install.sh             # LaunchAgent com.cx.cxmail-remote on 127.0.0.1:18706 + Tailscale Serve HTTPS :18706
remote/install.sh uninstall   # stop it and remove the Serve entry
/usr/bin/python3 remote/test_server.py   # tests (fixture DB + a schema check against the real one, read-only)
```

Standard-library Python only (`/usr/bin/python3`, 3.9): no venv, nothing to break. Log: `~/Library/Logs/cxmail-remote.log`.

## Needs You feedback

The Duo uses the mini's schema 77 and signed helper. `GET /api/needs-you`
includes the reason and complete member references for each incoming request.
`GET /api/needs-you/history` returns marks, suggested alert scopes and rule
decisions. `POST /api/needs-you/feedback` accepts a mark, restore or rule
decision under the normal authenticated JSON and CSRF checks. The helper
receives JSON on stdin. The server's own mail connection stays read-only.

The helper validates current group membership and rule eligibility in SQLite.
An old group cannot silently absorb a new arrival. Refresh after an uncertain
response and check history before making another change. Deploy the signed
helper and restart the companion service before installing the Duo update.

## Sender authentication and image trust

The native app, web reader and desktop share `trusted_image_senders` on the mini.
`image_policy` on `/api/message` comes from the same Rust implementation as desktop;
its automatic permission requires explicit sender trust, passing Google receiver
DMARC evidence for this message's From domain, and no Medium/High risk/Junk flag.
Missing evidence or an older/unavailable helper leaves images blocked. The legacy
`images_trusted` flag now carries this gated permission, not address membership.

The human action `POST /api/image-trust` takes an exact account/folder/UID and a
boolean `trusted`; it invokes the signed helper once, never adds an MCP tool and
never writes through this service's read-only mailbox connection. `/api/body`
rechecks `images=auto`; `images=1` is the explicit per-message override. The final
`X-CXMail-Images-Allowed` response header binds native WKWebView permission to
that body response, so a stale metadata decision cannot override a revocation. HTTPS
placeholders are restored only after loading is allowed. Email scripts remain
blocked. Authentication is domain identity evidence, not a content-safety verdict
or Gmail's BIMI blue check. See `../specs/security.md` for the trust boundary.

## Draft attachment preview

The native draft review uses an authenticated download for the selected attachment.
The signed helper refetches the draft and verifies the reviewed digest before returning
the file. Quick Look opens supported formats and Share handles other files. The phone
can preview files up to 25 MiB. Refresh the review if it expires or the draft changes.
If Remote uses a separately signed send helper, `remote/install.sh` carries
its existing `CXMAIL_SEND_BIN` override through a reinstall.

The native received-mail reader previews or shares original files through the
same authenticated service. The signed helper opens the mailbox read-only,
checks its UIDVALIDITY against the listed attachment, and fetches the selected
MIME part. The phone uses Quick Look for received files.

A Rust change to `remote_send.rs` (send, edit, attachment preview) reaches the
phone only through that helper, not the desktop app. `/ship` refreshes it after every
app swap. To install one by hand, build it with the Google OAuth client (`secret run -k
CXMAIL_GOOGLE_CLIENT_ID -k CXMAIL_GOOGLE_CLIENT_SECRET -- cargo build --release --bin
cxmail-mcp`), `codesign --force --timestamp` it with the Developer ID (default
identifier `cxmail-mcp`), then run `remote/install-send-helper.sh <that binary>`. The
script refuses a binary whose `cxmail-mcp remote build-info` reports no Google client,
or one signed differently from the current helper (the Keychain would prompt). It keeps
the old file in a dated `rollback-send-*` folder and swaps with `mv`.

A plain `cargo build` compiles an empty Google client in. Such a helper works until a
Gmail access token expires on its watch, then every review fails. Those builds now say
"no Google sign-in client compiled in" instead of Google's "Could not determine client
ID from request" (gotcha #70).

## Photos and files from the phone

`/api/draft`, `/api/draft-edit` and `/api/chat/send` accept base64 uploads (48 MiB
per request; other routes keep 512 KiB). Photos must sniff as JPEG, PNG, GIF or WebP.
Mail files keep a sanitized name. A new draft gets them through `compose_draft`, which
reads them from a per-request folder under `~/Library/Caches/cxmail-remote/uploads`,
deleted after the call. An edit passes them to the helper, which appends them after
the draft's existing parts (`parser::append_draft_files`). Chat takes up to four images.

Word, Excel and PowerPoint page previews use the corresponding workers from T3
Code 0.1.7 on the mini.
Install the preview driver with `npm ci --ignore-scripts --prefix remote/word-preview`.
Run `python3 remote/word-preview/stage-assets.py` once to retain the pinned assets
when T3 updates. The renderer runs in sandboxed headless Chrome with network requests intercepted
locally. It takes only the exact reviewed attachment and returns a read-only PDF.
Office preview is bounded to 5 MiB of input and 24 pages, visible sheets or slides.
A workbook must fit within the renderer's bounded sheet area. Quick Look opens the
original file when the renderer is unavailable or the document exceeds a limit.
The share action always uses the original attachment.

T3 Code is MIT and its BetterOffice engine is Apache-2.0. The worker and fonts
come from the locally installed runtime, including its third-party notices.

## Editing a saved draft

The phone sends the exact revision and digest to the signed helper. The helper
verifies the revision, appends the edited draft and then retires the previous
UID. The edit path preserves file parts and any recognized signature, table and
quoted history. The editor supports plain-text changes to the message body.
A new review is required before sending. Cancel an active schedule before editing.

## Draft freshness

The native client requests `/api/drafts?include_superseded=1` for the current page
and a separate list of superseded account, folder and UID references. The default
response stays an array for older clients. A confirmed send also returns superseded
references for its account when available. The mini derives these from schema 78,
using a later sent reply in the same account and thread. A page boundary or an absent
cache row says nothing about another draft's validity.

`/api/message-link?kind=message|thread&id=<Message-ID>` finds the email a
`cxmail://message/…` or `cxmail://thread/…` link names, with the link's optional
`account`, `folder` and `uid` hints. It returns only account, folder and UID, and
mirrors the Mac's resolver (`db/message_links.rs`); change both.

With `fetch=1`, `/api/draft-link` and `/api/message-link` ask the CXMail app on the
mini to sync the mail in when the lookup misses, then look again (about 28 seconds
at most). Only a tapped link sends it. The server never syncs mail itself: it runs
`cxmail-mcp remote fetch-missing`, which asks the app over its local socket.

`/api/email-id?account=&folder=&uid=` returns `{code, text}` for Copy ID, from
`cxmail-mcp remote email-id`. The same helper writes the first lines of an Open in
Session prompt. The code is derived and the subject is cleaned there; do neither here.

For an open review, `/api/draft-link` accepts the exact reviewed reference alongside
the logical ID. Unlinked drafts use `/api/draft-status` with the same reference.
A superseded revision returns HTTP 410 with `draft_gone` so the phone can close
that review. These checks use SQLite and leave IMAP copies recoverable.

Draft list metadata comes from the mini's read-only cache. If the signed helper
confirms a particular revision no longer exists on IMAP, preview/send returns
HTTP 410 with `code: draft_gone`. The native app removes that exact reference
from its cached lists and refreshes Drafts instead of retrying an obsolete UID.
Confirmed missing revisions are excluded in the service's private
`missing-drafts.json` cache across restarts. The exclusion is scoped to the
account, folder, UID, cached message identity/date and UIDVALIDITY; a new mailbox
generation or changed cached revision can appear again. A successful fresh
preview also clears it. No mailbox row or server message is deleted. Connection,
account and digest errors never exclude a draft. New revisions still arrive
through the mini's normal folder sync; replacements are never guessed by subject.

## Companion schedules

The native review has a floating glass send capsule: paper plane → final **Send
now** confirmation; chevron → **Send now**, **Schedule send…**, or **Scheduled
sends**. Scheduling shows all recipients, including Bcc, a date/time picker in
the phone's timezone, and a separate final approval. Pending schedules can be
cancelled; the draft remains in Drafts.

`scheduled.py` keeps a private, separate SQLite queue at
`~/Library/Application Support/com.cxmail.remote/scheduled.sqlite` (0600).
The mailbox database remains read-only. This queue stores references, approved
digests, due times, subject and To summary; no bodies, Bcc addresses or credentials.
It is separate from desktop compose-window schedules. The resident service scans
every 10 seconds, including after waking; the mini must be awake and online to
deliver. An edited/deleted draft is refused by the signed helper at delivery.
No send is automatically retried: an error or a restart during a claimed send
shows **Check Sent before retrying**. A lost schedule-creation reply cannot queue
the same draft twice. A pending/claimed schedule blocks an immediate phone send
until cancelled. The worker is never started by fixture tests.

Authenticated, CSRF-protected routes: `GET /api/scheduled`, `POST /api/schedule`
(`account`, `folder`, `uid`, `digest`, timezone-aware `send_at`), and
`POST /api/scheduled/cancel` (`id`). GET needs tailnet identity; both POST routes
also require the JSON/header guard. No scheduling or send tool is added to MCP.

The phone also reads `GET /api/outbox/desktop` for the mini's desktop queue.
It includes To, subject, timing and status. Pending rows have a revision token.
`POST /api/outbox/desktop/cancel` takes that token and ID through the same
authenticated JSON guard. The signed `remote cancel-desktop-schedule` helper
checks both in the cancellation transaction. This requires updating the
companion, desktop app and signed helper together. No queue is copied.

Delivery approvals for saved drafts on this Mac take a short exclusive file lock
shared by the phone companion, desktop compose and proposal approval. The checks
use the exact draft reference and, where available, its mailbox generation or
reviewed digest. Heartbeats beside the queue databases indicate recent worker
activity. A desktop on another Mac cannot inspect the mini's local queue.

## Campaign proposals

The phone resolves `GET /api/campaign-change?id=<id>` on authenticated Remote.
Applied experiments return a progress marker. Otherwise the signed helper
renders the projected plan on a read-only connection. It computes the future
steps fingerprint from the same serialized assignments used for storage. The
phone checks the campaign ID, version, samples and approval fingerprints.
A plan older than the campaign counts as no plan: this route returns the same 404
as a missing file, and the phone opens the ordinary campaign screen. Staging and
approving an outdated plan still return 409.

A draft nobody has approved can't use that ordinary screen while a plan is waiting.
Set `CXMAIL_PLAN_REFRESH` to a command that rebuilds one plan and this route runs it
first when such a draft's plan is out of date, with the campaign ID as the last
argument. The command writes the plan file and nothing else. If the plan is still out
of date afterwards the route returns 503, never the old wording. `install.sh` keeps
the setting when it reinstalls the service.

The final confirmation sends `POST /api/campaigns/approve-changes` with only
`campaign_id`, `review_sha256`, `steps_sha256`, `list_sha256` and `terms_sha256`. The signed
`remote campaign-approve --changes` helper rechecks the file and snapshot
under one SQLite writer lock. It checks the terms, stages, checks both fingerprints using the
ordinary approval rules and reads the file again before committing. A failed
check rolls back both actions. A missing receipt requires a read of current
status. An existing frozen review uses the ordinary approval endpoint.

`POST /api/campaigns/send-anyway` takes `campaign_id`, `recipient_id` and the
`content_sha256` of the email on screen, and releases one email that the owner's check
held. Changed words return 409. See [the spec](../specs/campaigns.md#email-check).

`GET /api/campaign-email?id=&recipient=` opens one person's email for editing.
`POST /api/campaigns/edit-email` saves it and `POST /api/campaigns/discard-edit` drops an
agent's suggestion. Both are a person's action and give back the `revision` that opening the
email returned, so any change since is a 409. A development Remote refuses both. Set `CXMAIL_EMAIL_CHECK` to your own check, which gets the
campaign ID as its last argument, and a save runs it right away for up to 25 seconds. Without
it, or when it takes longer, the edited email waits for your next check. `install.sh` keeps
this setting too. See
[the spec](../specs/campaigns.md#editing-one-email).

The authenticated `GET /api/campaign-plan?id=<id>` returns proposed plain text
and current timing for pending recipients. The mini checks the local file and the
read-only database in [campaign_plan.py](campaign_plan.py). It never invokes a
send helper or writes a campaign. A paused experiment awaiting approval is read
from the frozen assignment in SQLite. See [link setup](../docs/draft-links.md).

Authenticated JSON `POST /api/campaigns/stage` accepts only `campaign_id` and
`review_sha256`. Remote recomputes the review and passes these two fields on
stdin to the separately signed `remote campaign-stage` command. No MCP tool is
added. The helper checks the same version under BEGIN IMMEDIATE and uses the
desktop staging transaction. Both implementations hash the ordered projections
in [campaign_snapshot.sql](campaign_snapshot.sql) as compact UTF-8 JSON arrays.
An unstaged version also covers the proposal bytes and modification time. The
response identifies the paused campaign and its new version. An experiment's
approval requires that preview version as well as the approval fingerprints.
Ship the signed helper before restarting Remote. Check for active companion
sends and chat first, and keep the schedule database and helper override intact.

## Security

- Bound to `127.0.0.1`; reachable only through Tailscale Serve.
- Every request must carry a `Tailscale-User-Login` in `CXMAIL_REMOTE_LOGINS` (set by `install.sh` to this Mac's own Tailscale user). Serve adds that header; a request without it (a tagged device, a direct local hit) gets 403. The server refuses to start with the list empty.
- **The MCP still cannot send.** The send path is two subcommands of the signed `cxmail-mcp` binary, not MCP tools, so an agent working through the MCP has no send (`send_email` stays refused). A process running as you could run the binary directly, as it could drive the app itself: the boundary is the MCP surface, not the user account. The subcommands only send a message from the account's Drafts folder, and only if it is byte-for-byte what you reviewed: a draft edited anywhere since gets refused. The Keychain trusts the binary by its signature, which is why it has to ship inside the app (`/ship`).
- POSTs need `X-CXMail-Remote: 1` and a JSON body, which a cross-site form can't send without a preflight this server never answers.
- `CXMAIL_REMOTE_DEV=1` turns the login check off for a localhost-only instance that agents and tests drive. Never give one a Serve entry, and point its `CXMAIL_MCP_URL` at a dead port unless you mean to change real mail (opening a message marks it read). Send routes additionally require an isolated `CXMAIL_SCHEDULE_DB`; dev instances never start a scheduling worker. Fixture tests also set a fake `CXMAIL_SEND_BIN`.

## Not here, on purpose

- **Delete**, **compose formatting**.
- **Undo send.** Two taps is the guard; there is no delay window.

## Native hybrid search

`GET /api/search?q=...&account=...` returns `results`, `semantic_status` and
`next_cursor`. Follow `cursor` with the same query/account for an immutable ranked
snapshot (five minutes, 20 snapshots maximum). Queries are limited to 2,000
characters. Initial retrieval has two concurrent slots, a bounded queue and an 18-second helper
budget; the native app already displays keyword matches while it runs. Expired
cursors require a refreshed search. Existing `/api/messages?q=...` remains the
fast keyword and legacy web-client path.

The signed `cxmail-mcp remote search` path opens the mailbox read-only and skips
startup migrations. `CXMAIL_SEARCH_BIN` can select the separately signed live
helper when the desktop bundle has not been swapped; `remote/install.sh` persists
that path. No send operation or new MCP tool is added. Exact quoted/negative
queries use the whole-message FTS lane; explicit metadata/account filters constrain every lane.
“Most recent”, “latest” and “newest” at the beginning request date ordering over
matching candidates. Retrieval is bounded to 500 candidates per lane; source
coverage remains cached mail and extracted attachment text, not uncached IMAP.

`local-vault` uses the existing loopback-only EmbeddingGemma 2 service on :11436,
with its actual Ollama-compatible `/api/embed` protocol and distinct document/query
task prefixes. Its vectors use a separate endpoint/model fingerprint. A 0.70
minimum cosine gate replaces the inappropriate generic 0.35 cutoff for this model.
Run `python3 scripts/eval-mail-retrieval.py` from the repo root for the live,
fiction-only positive/null-case check. This small check is a smoke benchmark, not
proof of relevance for every real-mail query. No judgment/reranking API is enabled.

After explicit local activation (`remote enable-local-search`), the production
remote service runs bounded local indexing passes (two passages/batch, 25-second
budget, five-second catch-up pause; two-minute idle/error pause). It uses the same
per-account opt-in and compare-and-set vector writes as desktop. Prepare-reply
settings remain unchanged. Hidden accounts are not background-indexed. The worker
is disabled in fixture/dev servers and refuses remote embedding providers. The
service shows partial coverage until catch-up completes; the phone remains usable
through provider outages. Restarting the remote service interrupts remote chat, so
do it between chat turns. Tests never activate indexing against the real mailbox.

Native requests include a per-launch client id and increasing generation. Queued
obsolete generations are rejected before a helper is started. A busy queue returns
`429 / search_busy`; the native client retries once. Expired snapshots return
`410 / search_expired` and refresh page one rather than declaring the mini offline.
The fast native keyword pass uses `mode=keyword` through the same Rust parser,
filters and deduplication as hybrid search. The legacy web endpoint is unchanged.

Exact exclusions are message-wide: passage retrieval is disabled for strict
queries so a forbidden term in a later passage cannot leak through an earlier
matching passage. “Most recent” places dated lexical matches ahead of looser
semantic-only suggestions. A cold model has a twelve-second query budget; keyword
results remain available while it loads. Local-vault model names are validated
and fixed in settings so task profiles/cutoffs cannot silently drift.

The 44,117-passage/768-dimension synthetic scale probe reads ~374 MB of serialized
vectors and measured ~0.78 seconds in optimized Rust on this mini. Re-run with
`cargo test --release -p cxmail-email full_mailbox_vector_scan_budget --lib -- --ignored --nocapture`
from `src-tauri/` (use the normal OAuth build environment). It is deliberately
excluded from ordinary tests. This measures the vector lane, not full cold-query
latency. Two long passages fit the local GPU where sixteen exhausted its memory;
input rejections are isolated, while network/provider failures remain pending.
The two-passage GPU bound lives in the shared embedding client too, so the
desktop's larger logical batches cannot bypass it. The explicit fictional live
regression is `cargo test -p cxmail-email local_vault_long_batch_is_split_before_gpu_submission --lib -- --ignored`.

Activating `local-vault` requires the updated desktop bundle as well as the signed
companion helper: older desktop builds cannot decode that new service choice.
The helper can be deployed first for the phone, but finish the desktop bundle
swap through the repository's shipping gate to restore its intelligence Settings.

## Search result previews

The native search list displays the same saved message preview as Inbox. If it is
missing, the service uses a bounded excerpt from the already-cached plain body;
if neither exists, the preview stays empty. Retrieval snippets are never used as
human previews: FTS may select its matching recipient column, whose storage is
JSON, and semantic/document hits describe passages rather than the mail's opening.
Ranking, matched references and cursor ordering are unaffected. No body fetch or
mail mutation is performed to populate list previews. `remote/test_server.py`
reproduces the real FTS recipient-JSON behavior and covers saved-preview,
cached-body and missing-body cases. The deployed keyword and hybrid paths were
checked against canonical message text for 50 live results each, without opening
or changing mail. This service-side fix requires refreshing Search, not a new iOS
build.

## Recency-first native results

The phone service orders accepted keyword/hybrid candidates by newest UTC calendar
day before creating the ranked snapshot. The stable sort retains retrieval
relevance within a day; missing/invalid dates trail dated mail. Every cursor page
uses that same immutable order. Matching, semantic thresholds, account boundaries
and body-preview handling are unchanged. The date-order and cross-page regressions
in `remote/test_server.py` cover this policy. Legacy web `/api/messages` behavior
is unchanged.

Deployed on the mini and verified over the authenticated endpoint for both
keyword and hybrid search with a live query, without opening or changing mail.
All 68 API regressions pass.

## Native smart notifications

The mini's 30-second notification worker sends native APNs alerts while the iOS
app is closed. Opt in from iPhone Settings → Smart notifications. Add exact
sender email addresses there; this separate list grants no image permission.
Choose mailboxes under Notification accounts. The allowlist applies to all
devices, and accounts start off until selected. Trusted senders and model
verdicts both respect the account list. Enabling an account starts at the
current mailbox watermark.
Hidden accounts, read mail, non-inbox mail, known junk/phishing/impersonation,
and messages older than a day are excluded. Enabling starts after the mailbox's
current message ID, so an old inbox never floods the phone.

**Notify Me** (long-press a message on iPhone) watches its conversation, keyed
like the desktop's threading (`thread_root_id`, else Message-ID). Every later
inbox reply in that thread alerts, even when its account is off or the mail
isn't rated important, and without inference. Junk, likely phishing or
impersonation, read mail and your own replies never alert. Replies that arrived
before you tapped Notify Me are not backfilled; Stop Notifying removes the watch.

**Campaign replies** are imported from the desktop campaign runner's
`recipient_replied` events in `campaign_events` (single source of truth). On
first run, the worker sets its event watermark to the current maximum event ID
so older campaign replies are never backfilled. Each new reply auto-watches its
conversation thread and alerts without inference using the subtitle
`Campaign reply · <campaign name>: <subject>`, while still excluding read mail,
your own replies, junk, phishing and impersonation. This is the one alert that
also covers hidden accounts, because outreach senders are hidden to keep warm-up
mail out of the combined inbox. Other mail there stays silent. An unsubscribe
("no thanks") is recorded as an opt-out and does not alert. Every
later unread inbox reply in that thread alerts too; campaign-created watches
expire after 30 days without removing user-created Notify Me watches.

**Campaign approval expiry**: when the runner pauses a campaign because its
approval ran out (`approval_expired`), or because it changed after approval
(`fingerprint_mismatch`), every phone with notifications on gets one alert that
names it. Tapping opens the campaign for a new approval, the same place as
`https://<link host>/campaigns/<id>`. The worker reads `campaign_paused` events
with `actor='runner'`, so a pause by a person, an agent or a stop rule is silent.
It keeps its own event watermark (`campaign_pause_state`), starting at the newest
event on first run, and queues alerts in `campaign_pause_alerts`. Each event
alerts once per device. If Apple can't be reached it retries for a day under one
collapse ID, and it drops the alert if the campaign is approved again first.
The runner checks expiry on every 30-second tick, before the sending window, so
the alert follows the expiry by about a minute at any hour, on any day. The mini
must be awake; CXMail's window needn't be open.

**Mail to your other addresses.** An address forwarded into a mailbox gets its name
at the front of the alert ("Shop · Question about pricing"). The addresses are the
desktop's inbox groups whose every rule reads `to_list` (`address_groups.py`), with no
second list. That mail skips the importance filter and inference: it alerts when a
person wrote it and never when software did, urgent or not, unless you trust the
sender or watch the thread. `from_a_person` judges by the sender and the headers that
only sending software adds. It waits up to five minutes for those headers, then
decides without them. A phishing verdict that is already in stops it, as for any
alert, but it never waits for one: that check runs when something opens the email.

`address-tabs.json` beside `cxmail.db` places their tabs on the phone:
`{"folder": "Shops", "after": "you@example.org"}` puts them in one closed folder after
that account. Without it they are loose tabs at the end. It is read on every refresh,
so moving them needs no new build.

Trusted addresses notify without inference. Other mail reuses current Luna
Decisions `v2` verdicts or invokes `remote notification-verdict` on the signed
helper for a cached plain-text body. It uses the existing Rust triage gate
(financial/sensitive exclusions and redaction), provider credentials and prompt;
it changes no desktop triage settings. No second provider or model key is added.
The initial policy alerts for urgency ≥3, or Primary mail with reply probability
≥0.1 / action probability ≥0.7. These are initial thresholds, not a newly
measured notification classifier. Mail awaiting its cached body waits for normal
sync; missing/withheld verdicts are never treated as important.

State lives in the private `com.cxmail.remote/notifications.sqlite`, separate
from the read-only mailbox. Verdicts and attempts are cached by account and
Message-ID (UID/mailbox generation fallback). Inference is bounded to five
attempts per pass and 400 candidate attempts per rolling day. An ambiguous model
failure is recorded rather than repeatedly billed. Delivery is bounded to five
per pass; APNs 429/5xx responses retry with backoff up to five attempts. Ambiguous
push outcomes are terminal to prevent duplicate banners; dead tokens disable
the registration. APNs delivery itself is best effort. State expires after seven
days, beyond the one-day eligible-mail window.

Apple Push receives the sender, subject, and a bounded plain-text inbox
snippet when available, along with the device token and exact message
reference. iOS Show Previews controls Lock Screen visibility. Tapping opens
the message and keeps the existing Open in Session action available.
The mini must be awake with CXMail syncing; Tailscale is needed to register,
configure, and open mail, while Apple delivers alerts over the phone's internet.

Setup (existing team key; never place it in the repository):

```sh
remote/configure-push.sh /absolute/path/AuthKey_ID.p8 KEY_ID TEAM_ID
# Build cxmail-mcp with the existing secret-run Google credentials per ship.md.
remote/install-notification-helper.sh
remote/install.sh
/usr/bin/python3 -m unittest discover -s remote -p test_notifications.py
```

The transport is a small compiled Swift/CryptoKit HTTP/2 helper. `apns.json`
(mode 0600) references the external key path, key ID and team ID. Notification
inference uses the separately signed `cxmail-notifications` helper in the same
private directory, falling back to the installed app helper; an explicit
`CXMAIL_NOTIFICATION_BIN` can override it. Its designated requirement must match
the existing app helper. This install leaves the running desktop app untouched.
Enable Push Notifications for `app.cxmail.remote` and regenerate its iOS signing
profile. The iOS `aps-environment` entitlement and embedded profile determine the
correct sandbox/production APNs host; a development-signed Release install still
uses sandbox. No public listener or inbound APNs callback endpoint is needed.

## Agent Mode

Background T3 Code / CX Code sessions for allowlisted senders/domains
(`dana@kestrel.example`, `@kestrel.example`), replied-to threads, or per-thread overrides. See
`../specs/agent-mode.md` for the full contract.

- Shared configuration lives beside `cxmail.db` in `agent-mode.json` (`0600`), written
  under a flock by Desktop Settings → Integrations → Agent Mode, Remote's
  `/api/agent-mode/*` endpoints and the MCP tools, with identical validation.
  `runtime_mode` is `approval-required`, the most a per-run T3 bearer can hold;
  `auto-accept-edits`, `auto` and `full-access` are refused. `revision` and `start_id` are server-managed.
- Runtime state lives in `com.cxmail.remote/agent-mode.sqlite` (`0600`), separate
  from the read-only mailbox.
- **Runner.** `t3_runner.py` talks to the running T3 server's MCP endpoint (origin from
  `~/.t3/userdata/server-runtime.json`, loopback only, read-only). Each run mints a
  scoped token with `t3 auth session issue … --label cxmail-agent-mode-<run>-<nonce>`,
  keeps it in memory only, and revokes it on every exit. The label (never the token) is
  journaled in `com.cxmail.remote/agent-mode-t3-sessions.json` first (no journal, no
  token), and cleanup revokes only journaled credentials. Launches use `approval-required`; follow-ups are queued
  (`mode: "queue"`), and a follow-up to a thread that is busy or waiting on you is held.
  An uncertain launch or send is retried once with the same `clientRequestId`, then
  fails without stopping anything; interrupts name the exact thread and run, and a launch
  that names no run is never waited on or interrupted.
- **Gates.** An automatic run needs an authenticated sender (the image policy's
  `passed` result for the From domain; Gmail only today) and a rated low-risk report
  from `cxmail-mcp remote risk-check`. A missing report means "check again later"; until
  the installed CXMail app includes that subcommand, nothing auto-launches.
- **Startup and isolation.** Remote serves HTTP and starts notifications first; Agent Mode
  starts on its own thread and attaches to notifications only after its storage recovers.
  With Agent Mode off, broken, locked or busy, ordinary pushes behave as if it did not
  exist (2-second caps on its lock and database, any error delivers normally and skips
  Agent Mode for the rest of that pass). `agent_mode` is imported lazily, so a broken
  module never stops Remote.
- **Notifications fail open.** While Agent Mode verifies or works on an eligible email,
  `notifications.py` holds back the initial new-mail push (a claim expires after
  10 minutes). The single `CXMAIL_AGENT_READY` or `CXMAIL_AGENT_INPUT` alert goes through
  a per-device outbox with retries. Failures, timeouts, cancellations, held follow-ups,
  `skipped` verdicts and undeliverable outcome pushes release the hold, so the normal
  Smart Notification still fires; an outcome reservation that never became a send
  expires after 2 hours on the ordinary pass.
- A development server (`CXMAIL_REMOTE_DEV=1`) refuses Agent Mode unless
  `CXMAIL_AGENT_MODE_DEV_DIR` names an isolated directory.
- After updating `remote/apns.swift`, recompile `cxmail-apns` (`xcrun swiftc -O remote/apns.swift -o ~/Library/Application\ Support/com.cxmail.remote/cxmail-apns`) and restart `com.cx.cxmail-remote` (`remote/install.sh`).
- Tests: `/usr/bin/python3 remote/test_agent_mode.py` (a fake T3 runner, plus the real
  `T3Runner`/`T3Client` against a local HTTP server and a stub `t3` CLI; no real T3
  server, APNs or mailbox).

## Desks

An always-on agent for one client: named people's mail starts a T3 Code thread in a folder with its
own job description and guard. `desks.py` runs it on its own thread, with its own settings
(`desks.json`, no API) and storage (`com.cxmail.remote/desks.sqlite`). Off unless `desks.json` exists.
Full contract: `../specs/desks.md`. Tests: `/usr/bin/python3 remote/test_desks.py`.
