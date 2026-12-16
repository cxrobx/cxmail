# Scheduled-Send Proposals

**Status:** Shipped (2026-12-05) — MCP tool, desktop approval, CXMail Remote API. iPhone UI not built.
**Related:** `specs/mcp-send-approval-bridge.md` (why the MCP never sends), `specs/mcp.md`
(agent boundary), `specs/scheduled-send-reliability.md` (who fires scheduled rows),
`specs/campaigns.md` (the digest-bound approval precedent)

## Problem

An agent should be able to line up existing drafts for a send time ("send these 8 drafts
Monday 9am ET") and have the person approve them once, as a batch. The core invariant
must still hold: **no MCP or automated path delivers mail without an explicit human
approval made against the exact recipients and content.** `send_email` stays disabled;
there is no auto-approve or trusted mode.

## Shape

| Step | Who | What happens |
|---|---|---|
| Propose | Agent, MCP `propose_scheduled_send` | Each draft is fetched fresh from IMAP and snapshotted into `send_proposals` / `send_proposal_items` (schema v73): every To/Cc/Bcc, From, subject, the full text of the email (proposals before 2026-12-06 kept 600 characters), a hash of the body, and the SHA-256 of the stored draft. **Nothing is scheduled.** Returns `proposal_id`, `cxmail://send-proposal/<id>`, and the items. A macOS notification is posted. |
| Review | Person, desktop Scheduled → *Awaiting your approval* (or CXMail Remote) | Every item is listed with its full recipient set (never truncated), subject, the whole email (desktop: *Show full email*) and the send time in local time with zone. Opening a pending proposal re-reads each draft live (`with_live_bodies`): a draft whose bytes still match the snapshot fills in a legacy 600-character preview, and one that changed or vanished is flagged `draft_changed`, because approving will refuse it as stale. If the mail server is unreachable the snapshot is shown. Each item has a checkbox; buttons are *Approve all* / *Approve N* and *Reject all*. When every undecided item is `draft_changed`, the proposal says nothing in it can send and offers only *Reject all* (desktop and iPhone). |
| Withdraw | Agent, MCP `withdraw_send_proposal` | An agent withdraws a pending proposal an agent made, e.g. after editing its drafts and proposing again. Same end state as *Reject*: `status = 'rejected'`, items `rejected`, nothing scheduled. `decided_by` is left NULL: its v73 CHECK admits only `desktop` / `remote` / `expiry`, all set by a person or by expiry, so `rejected` + NULL marks an agent's withdrawal without a table rebuild. It can only stop sends. |
| Approve | Person only | Desktop IPC `approve_send_proposal` or Remote `POST /api/send-proposals/approve` → helper `cxmail-mcp remote send-proposal-approve <id> <proposal_sha256> [positions]`. The approver echoes `proposal_sha256` (account + send time + each draft's digest, in order); a mismatch refuses. Each kept draft is re-fetched: a changed or vanished draft is marked `stale` and **not** scheduled; unchanged ones go through `email::scheduling::schedule_outgoing` into `scheduled_emails`. |
| Fire | The CXMail app's 30 s loop | `db::scheduled::list_due` (the shared, `datetime()`-wrapped comparison), unchanged. |

### MCP tool

```
propose_scheduled_send(
  account_id: string,
  drafts: [{ folder: string, uid: number }],   // 1-50, all in the account's Drafts folder
  send_at: string,                              // ISO-8601 WITH offset, e.g. 2026-12-07T09:00:00-05:00
  note?: string                                 // shown to the approver
) → { proposal_id, status: "pending", scheduled: false, send_at_utc, send_at_requested,
      expires_at_utc, items: [{position, folder, uid, from, to, cc, bcc, subject}],
      approve_link: "cxmail://send-proposal/<id>", next_step }
```

Output is fenced (`UNTRUSTED_OUTPUT`: subjects and names can carry stranger text). The
digest is deliberately not returned to the agent.

```
withdraw_send_proposal(proposal_id: string)
  → { proposal_id, status: "rejected", withdrawn_items, scheduled: false }
```

Server-authored output. Refuses a proposal that is not pending or was not made by an agent.

### Refusals at propose time (all-or-nothing)

A proposal is refused as a whole, listing every problem, when any draft: is not in the
account's Drafts folder; is gone (an edit saves under a new UID); has no recipients or no
body; fails `reviewed_draft_mime`; **has attachments** (the scheduled path sends a rebuilt
`OutgoingEmail`, which `outgoing_from_draft` builds without them — schedule those from the
compose window); sends From an address the account can't send as; or is listed twice.
`send_at` must carry an offset, be ≥ 2 minutes ahead and ≤ 1 year.

## Invariants

1. **The MCP cannot schedule.** `mcp/server.rs` names no scheduling writer and no approval
   function; `send_proposals::tests::the_mcp_server_cannot_schedule_or_approve` checks the
   source, and that inside the crate `schedule_outgoing` is called once, after
   `claim_for_approval`. The tool-list test still forbids any tool named `*approve*`.
2. **Approval is bound to what was shown.** `proposal_sha256` must match; each item is
   re-read and compared by raw digest *and* by recipients, subject and body hash.
3. **Single use.** `claim_for_approval` is one conditional UPDATE (`pending` → `approved`,
   and only while `datetime(expires_at) > datetime('now')`) inside an IMMEDIATE
   transaction, so desktop and phone cannot both schedule a proposal.
4. **Default deny.** A proposal expires at `min(send_at, created + 48h)`. Expiry is applied
   lazily on every read (`expire_due`), with the gotcha #23 wrapped comparison.
5. **One writer for `scheduled_emails`.** The compose window's `schedule_send` and the
   approval both call `email::scheduling::schedule_outgoing` (From resolution,
   validation and a new immutable payload). Matching recipients and subject never
   replace a previous send. Both workers use `list_due`.
6. **Agent shells can't approve.** `~/.claude/hooks/deny-secret-exposure.sh` denies
   `send-proposal-approve` / `send-proposal-reject` on `cxmail-mcp` *and* on Remote's
   installed copy `cxmail-remote-send`.

## What it does not do

- **Drafts stay in Drafts.** The scheduled row carries its own copy of the message;
  the draft is not retired. Sending the draft by hand as well would send it twice.
- **iPhone UI.** Remote exposes `GET /api/send-proposals`, `GET /api/send-proposal?id=`,
  `POST /api/send-proposals/approve` and `/reject`; the iOS app has no screen for them yet.
- **Durability.** Approved rows are fired only by the CXMail **desktop app** process on
  the Mac that holds the database, and only while it runs and the Mac is awake
  (`specs/scheduled-send-reliability.md`). CXMail Remote's own phone schedule queue
  (`remote/scheduled.py`) is a separate queue and does not fire these rows.

## Tests

- `cxmail-mcp` `send_proposals::tests`: propose snapshots every recipient and schedules
  nothing; propose is all-or-nothing; approve writes `scheduled_emails` rows at the
  proposed time with Bcc intact and is single-use; approved rows are found by the shared
  `list_due`; a changed draft is `stale` and rejected items are skipped; a vanished draft is
  `stale`; a wrong digest or an expired proposal schedules nothing; a rejected proposal
  can't be approved; the MCP source can't schedule or approve.
- `cxmail-db` `send_proposals::tests`: recipient round-trip, wrapped-datetime expiry,
  single-use claim.
- `remote/test_server.py` `test_send_proposal_endpoints_need_auth_csrf_and_the_digest`.
