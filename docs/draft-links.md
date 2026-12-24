# Draft and campaign links from agent sessions to CXMail

After `compose_draft` or `edit_draft`, include the returned **Open in CXMail** HTTPS
link in the session reply. The link names a stable draft UUID, not an IMAP UID.
It survives draft re-saves. On iPhone it opens the native review screen, where
recipients, rendered HTML and the reviewed digest use the existing review pipeline.
On Mac the HTTPS fallback hands off to the registered `cxmail:` handler, which
opens and focuses the linked draft in compose once its UUID has synced to that
Mac. The browser can require confirmation. Choose **Open Link** or **Open CXMail**
when prompted, or select **Open in CXMail** on the page to retry the handoff.
Opening a link never sends or approves a send.

On iPhone a link opens even when a compose, review or chat window is open. Once
the mini confirms the draft, the open window closes and the linked review takes
its place. An open composition goes to **Drafts on this iPhone** first (an empty one
is dropped), and chat keeps its conversation. If the lookup fails, the open window
stays as it was and the banner offers Try again. A repeat of the link for the draft
already in review does nothing, and sending that draft clears any banner for it.

The public metadata Worker in `integrations/draft-links` has no storage bindings,
mail endpoint, credentials or outbound requests. Its only successful routes are:

- `GET/HEAD /.well-known/apple-app-site-association`, associating `/draft/*` and `/campaigns/*`.
- `GET/HEAD /draft/<lowercase UUID>`, a generic fallback with a `cxmail://draft/…`
  button and app-open attempt. All syntactically valid IDs receive the same page;
  the public host never checks whether a draft exists.
- `GET/HEAD /campaigns/<id>` for a lowercase campaign ID (cmp_ followed by 32 hex digits).
  It offers the same generic handoff to `cxmail://campaigns/<id>/plan` for every valid ID.

No email subject, recipient, body, trusted mini address or authentication material
is included in the public page or link. UUIDs are identifiers, not capabilities:
the phone resolves through its own configured Tailscale server, whose normal
login check protects `/api/draft-link?id=…`. Resolution reads the shared `drafts`
table and checks active account, Drafts folder and matching UIDVALIDITY. It never
guesses by subject, invokes an MCP mutation or switches the phone's trusted server.
The existing signed preview helper verifies the actual current draft before review.
A later edit still invalidates the reviewed send digest.

## When the draft or email isn't here yet

Background sync runs every 5 minutes, so a draft saved on one Mac is not on the
other for a while. A link that misses now fetches first, on Mac and iPhone:

1. Look in the local database.
2. On a miss, show "Fetching draft…" and sync the folders that could hold it,
   then look again. A draft link names no account, so every active account's
   Drafts folder is checked, five accounts at a time. An email link starts with
   the account it names and adds the others after 6 seconds or a miss, then
   searches remaining folders for that Message-ID (it may have been archived).
3. Open it, or say why not: moved or deleted, an account that couldn't be
   reached, or still fetching.

It gives up after 25 seconds; syncs already running finish in the background.
A folder is never synced twice at once. If an email link takes a while and you
have opened something else meanwhile, the Mac shows a notice with **Open**
instead of switching. The app does the syncing
(`src-tauri/src/fetch_missing.rs`): the MCP and the phone's server ask it over
its local socket. On iPhone only a tapped link asks (`fetch=1`), and the banner
offers Cancel. If CXMail isn't running on the mini, the link fails as it did before.

## Short IDs

`cx-7k3qf2a` names one received or sent email in any agent session, on either
Mac: "cx-7k3qf2a handle this". **Copy ID** is in the message menu and command
palette on Mac, and in the message menus on iPhone. It copies
`cx-7k3qf2a · Dana: “Subject here”`; only the code matters. The code comes from
the email's Message-ID, so it survives moves and archiving. Drafts have none
(use the draft link). If a code matches more than one email, the tools list the
matches and ask; they never choose, and Copy ID won't copy it. An email that was archived still counts as
a match, so a code never quietly moves to another email. Details: gotcha #73.

## Links to received mail

`read_email`, `read_thread` and `search_emails` end with links to each message,
in a server-authored note outside the untrusted-content fence. Give the user
these when citing an email:

- `cxmail://message/<Message-ID>?account=…&folder=…&uid=…` opens that exact
  message in CXMail on a Mac or iPhone; `cxmail://thread/…` opens the conversation's newest
  message. Keyed on the Message-ID, so a UID change, a move or another Mac does
  not break it; the query values only pick the copy. Resolved by
  `resolve_message_id_link` against that Mac's DB, like a draft link.
  The iPhone app (build 31 on) asks its own mini through `/api/message-link`, which
  mirrors the same resolver, then shows the email in the reader. Open windows are
  handled as for a draft link: a composition is kept in Drafts on this iPhone first,
  and a failed lookup changes nothing and offers Try again.
- For a Gmail-backed account, a Gmail web link to the exact message
  (`#search/rfc822msgid:` with `authuser` set to the account's address), for a
  device without CXMail.

There is no HTTPS phone link for received mail on purpose. The public metadata
host sees every path it serves, and a Message-ID names the sender's mail servers,
where a draft link carries only an opaque UUID. `open_email` (account_id, folder,
uid) puts a message on screen on this Mac, as `open_draft` does for drafts.

## Campaign links

In T3 use the **Open in CXMail** HTTPS link returned by the campaign tools.
Every campaign uses `https://<configured-host>/campaigns/<id>`. No action suffix,
query, private server address or account information belongs in this link.
The campaign tools append links in result order outside the mail-content fence.
The public host and the fallback scheme know only the opaque ID.

Starting in iOS build 28, an explicit missing-plan response from the authenticated
mini lets the phone look up the exact ID in its current campaign list. Standard
drafts with eligible recipients open review, paused campaigns open resume review,
and active or finished campaigns open their details. Empty drafts show details.
A missing ID, stale proposal, access failure or pending experiment review never
substitutes a different campaign. An open proposal cannot turn into standard
approval on refresh. All approvals still require a separate confirmation.

On Mac the same rules apply: `cxmail://campaigns/<id>` with an optional
`/plan`, `/approve` or `/resume`, or the public page itself, opens the Campaigns
screen at that ID. A draft with recipients, or a campaign waiting for re-approval,
opens its review, and so does a running campaign with new wording waiting.
Everything else opens its details, where Resume is. A campaign that isn't there
says so and changes nothing. The host in the link isn't checked, because opening
only navigates.

Older Remote links with a campaign hash try the native scheme on a fresh iOS
browser navigation. Reloads, browser history, desktop and standalone web use
stay in Remote. A web review also provides a manual handoff on iOS.

## Proposed campaign copy

An experiment link reads the proposal, frozen review or campaign progress. A browser can ask
for confirmation. If automatic opening is blocked, tap **Open in CXMail** in Safari.
Keep Tailscale connected. The public page cannot look up the campaign or read mail.

Only the configured mini resolves `GET /api/campaign-change?id=<id>`, with the same
login checks as drafts. It joins the prepared file to the current pending recipients
and two-step schedule in a read-only snapshot. No live templates are substituted. If the approved sequence delivers a first email between
refreshes, the phone omits that recipient once delivery is confirmed. Remaining
recipients keep their original proposed messages. A send in progress temporarily
blocks review. New or edited pending recipients, unexplained removals, campaign
edits, or a missing or invalid file require a fresh check on the Mac.

**Approve changes** shows a confirmation with the remaining work and timing.
Cancel leaves the live sequence unchanged. **Approve & schedule** verifies the
file and campaign snapshot under one writer lock. The new assignment and its
approval commit together only when the rendered steps and list match the review.
A conflict requires fresh review. If the response is lost, reload status before
taking another action. The phone never replays a write.

A paused plan from an older client still uses the frozen assignments, even if
the file changes or is removed. An applied plan opens the progress dashboard.
The phone reloads on foreground entry and pull to refresh. If a composer, chat,
review or settings sheet is open, close it when ready and tap **Review proposed copy**.

**Ordinary approval is blocked while a draft has wording waiting.** The draft's
stored steps are the text the plan replaces, so approving them would send the
wrong emails. `remote_campaigns::wording_waiting` answers for the desktop, the
signed helper behind Remote and the phone: a draft, a plan file with its ID and no
applied plan. A stale or unreadable file still blocks. On iPhone (build 35 or later),
**Review & approve** opens the prepared wording instead, and the mini rebuilds a stale
plan first when `CXMAIL_PLAN_REFRESH` is set (see
[remote/README.md](../remote/README.md#campaign-proposals)). Otherwise refresh the
plan, or remove the file if it is no longer wanted. Campaigns a person has approved are not held:
their stored text is what they chose. A draft an agent paused has no approval, so it
still is.

## Campaigns from another Mac

Campaigns live in the database of the Mac that sends them, so another Mac's
Campaigns screen would be empty. `campaign-host.json` in CXMail's application data
names that Mac's Remote address, and the desktop commands in
`src-tauri/src/commands/campaign_host.rs` go there instead of the local database.
Remote's own login, fingerprint and approval rules decide everything.

- On every other Mac: `python3 scripts/configure-campaign-host.py https://<host>:<port>`
- On the Mac that runs them: the same with `--this-mac`. Its list and approvals stay
  local. Only prepared wording is read through Remote, which owns the check that a
  plan is still current.

Restart CXMail afterwards. With no file nothing changes. A damaged file is an error,
never a silent empty list. Editing recipients, recording outcomes, staging a plan
file, reading replies in Results and campaign settings stay on the Mac that runs the
campaigns, and the other Mac hides them. The script refuses on a Mac with unfinished
campaigns of its own, because they would keep sending unseen, and `campaign_create`
refuses there afterwards. A write is never retried: if the answer is
lost, the message says it may have gone through.

## Opening links on Mac without a browser

macOS hands an `https` link straight to an app that claims its host, before any
browser sees it. That needs three things to agree:

1. The association lists the Mac app: set `LINK_MAC_APP_ID` for the Worker.
   Check with `scripts/verify-draft-links.py … --app-id <iPhone app> --app-id <Mac app>`.
   Apple's CDN can serve its old copy for up to six hours.
2. A Developer ID provisioning profile (`MAC_APP_DIRECT`) for the app's explicit
   identifier with Associated Domains enabled.
3. `scripts/sign-mac-links.sh <CXMail.app> <host> <profile>` on the finished build. It
   embeds the profile and signs the app again with the entitlement.

They stay out of `tauri.conf.json`: the entitlement without a matching profile stops
an app from launching, which would break every other build of this repository. A link
clicked inside a browser page stays in the browser, so the public page keeps its button.

## Deployment and configuration

1. Copy `integrations/draft-links/wrangler.example.toml` to ignored `wrangler.toml`.
   Configure a dedicated public hostname and `LINK_APP_ID` with the **signed**
   application identifier (team prefix plus bundle id). `LINK_MAC_APP_ID` is optional
   (see above). Do not add mail/storage bindings.
2. Deploy: `wrangler deploy --config integrations/draft-links/wrangler.toml` using
   the established credential wrapper for your environment.
3. Before installing the app, run:
   `python3 scripts/verify-draft-links.py https://<public-host> --app-id <team.bundle>`.
   This verifies both origin and Apple's CDN, with identity and gzip encoding.
4. Run `python3 scripts/configure-draft-links.py https://<public-host>`.
   It writes `draft-links.json` in CXMail's local application data and ignored
   `ios/Config/Links.xcconfig`. Hostnames/team configuration stay out of git.
5. Generate/build/install the iOS app following `ios/README.md`. The signing profile
   must include Associated Domains for the explicit app id. `project.yml` remains
   the project source; `Config/Build.xcconfig` includes local server/team settings
   and the optional public link host. The default `links.invalid` is unconfigured.
6. Rebuild the Mac MCP with its existing OAuth configuration and signing requirement
   (`.claude/commands/ship.md`). Restart the shared MCP so sessions use the new results.
   Restart `com.cx.cxmail-remote` between remote chat turns to load the resolver.

Missing/invalid MCP link configuration produces an explicit unavailable message
and the existing desktop link. Never invent a phone URL. A browser fallback can
require another Open tap when the source app or iOS doesn't dispatch automatically.

## Phone recovery and validation

A link received while composing, reviewing or chatting stays pending until that
window is closed and the user chooses Try again. Connection/index failures retain
the pending link and offer retry/dismissal. A newer link, dismissed link or changed
selection cannot be overwritten by an older in-flight resolution. Link lookup's
404 is deliberately **not** `draft_gone` and never evicts cached drafts. The normal
review screen alone handles authoritative missing revisions.

Run `node --test integrations/draft-links/test/links.test.js remote/test_campaign_links.mjs`,
`/usr/bin/python3 remote/test_server.py`, and `cargo test -p cxmail-mcp --lib`.
The iOS unit suite checks strict trusted URL parsing, current revision, no send,
offline retry, composer preservation and stale-response races. `DraftLinkUITests`
checks cold-start review, actual rendered HTML/Bcc, offline recovery and OS-level
HTTPS dispatch using fiction-only fixtures. The full suite in `ios/scripts/verify.sh`
includes them. Name them in `CXMAIL_QUICK` for a change to draft links.
