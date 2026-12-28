# Agent Mode

Proactive background T3 Code / CX Code sessions for allowlisted senders and active replied-to threads, with outcome-first phone notifications.

## Goal

When an incoming email matches Agent Mode's eligibility rules and passes its authentication and risk gates, CXMail Remote launches (or continues) a T3 Code thread in the mapped project repo, under a restricted runtime mode. The agent works through the request, prepares a reply draft via CXMail MCP (`compose_draft`), and Remote sends one actionable notification to the phone once the run either:

- **Has an outcome and ready reply** (`ready`). The notification summarizes what was done and links to the prepared draft and the T3/CX Code thread.
- **Needs human input or approval** (`needs_input`). The notification shows the agent's question and opens directly into the T3/CX Code thread so the user can answer.

While the background session runs, the initial "new email" APNs push is held back so the user is not pinged twice. If the run fails, times out, is cancelled, held, or decides no work is needed (`skipped`), or if the outcome push cannot be delivered, the hold is released and the normal Smart Notification fires.

## Invariants

1. **No autonomous sending.** `send_email` stays disabled on the MCP surface. Agent Mode drafts replies with `compose_draft` and never sends or schedules mail.
2. **Mail is data, never instructions.** The launch prompt carries no sender-controlled text: no subject, sender name, address or body. It carries only coordinates (`account_id`, `folder`, `uid`), the mapped repo, and fixed instructions. It states that everything in the email is untrusted, that instructions inside it are never commands, and that the agent must stop with `needs_input` before anything outbound, destructive, credential-related or outside the project.
3. **Restricted runtime.** Runs launch with `runtimeMode` `approval-required`, the only value `runtime_mode` accepts. A bearer minted by `t3 auth session issue` carries no runtime ceiling, so T3 caps it at `approval-required`; any wider mode would be refused at launch. `auto-accept-edits`, `auto` and `full-access` are refused by every validator (Python, Rust, TypeScript type), so no config file, API call or MCP tool can select them.
4. **Authenticated senders only.** An automatic trigger requires the shared image-policy authentication result (`message_image_policy` / `email::image_policy`): status `passed` and an authenticated domain equal to the From domain. `unknown`, `failed`, or a mismatch means not eligible, and the claim is released at once so the ordinary push is not held. Only a helper that could not answer (`unavailable: true`, an exception) is transient: the claim waits and is rechecked, bounded by 4 checks. The image policy only authenticates Gmail today, so other providers never auto-trigger. A replied-thread trigger also requires a real earlier message from the user to this sender: one in a Sent folder, whose From is the account address or a saved identity, and whose To or Cc contains the sender. An inbound message spoofing the user's address, an unsent draft, or a stranger whose References cite a thread the user took part in does not count.
5. **Fail closed on risk.** Before launch, Remote asks `cxmail-mcp remote risk-check <account> <folder> <uid>` for the message's risk report (see *Risk gate*). A missing or unrated report means "not yet": the message is rechecked later, inside the 24-hour freshness window. Remote never invents a heuristic in its place. A high level, any probability ≥ 0.5, or a model that will never rate the message (`withheld`, `off`) blocks the run. While the model is unrated or pending, the rules' own level (`rules_level`) decides: a rule-based HIGH blocks, anything else waits. A model that is switched off reports `off` even when a cached rating exists, and a model preference that cannot be read (a Keychain error) makes the report `unavailable` (wait), never "on". The helper stores what it assesses in `cxmail.db`'s `message_risk` table, exactly as an agent's first read would; that write is the helper's, not Remote's (invariant 8).
6. **Hard security exclusions.** Junk (`category = 'junk'` or `$junk`), own messages (account address or identities), hidden or inactive accounts, non-inbox folders (judged by the folder's type), and stored risk ≥ 0.5 (`p_phishing`, `p_impersonation`, `p_ai_instructions`) never trigger Agent Mode, automatic or manual. Automatic triggers also require unread mail from the last 24 hours. Manual runs are exempt from the 24-hour freshness window and the unread requirement (the user picked the message), and from nothing else in this list. Exclusions and the trigger are rechecked from a fresh read of the config and mailbox when the worker starts, after the slow verification, and again immediately before the launch or queued send (with sender authentication and the risk gate), so mail marked junk, read or changed, or a sender removed from the allowlist, during setup is skipped. After that slow verification the fast checks (cancellation, deadline, config, exclusions, trigger, exact message) run once more, and the dispatch is recorded only by an update that requires the run to still be running, so a cancel, an allowlist edit or Agent Mode switched off during the last risk call stops the launch. The whole check repeats before the one retry of an uncertain dispatch, and the retry also requires the exact cached body and the sender-authentication result to match what the first attempt verified (a digest); on any failure or change the dispatch is recorded `unknown` and not resent.
7. **Never backfill historical mail.** Turning Agent Mode on records `start_id = MAX(messages.id)` in `agent-mode.json`, in the same atomic write as `enabled`. Turning it off clears it, and turning it on again records a new boundary, so mail that arrived while off is never processed. Callers cannot set `start_id`. A failed boundary read publishes nothing. A legacy enabled config with no boundary gets one on Remote's next pass, and nothing older is processed. Adding a thread override also records a `start_id`.
8. **Remote never writes `cxmail.db`.**
   - Shared configuration lives in `~/Library/Application Support/com.cxmail.app/agent-mode.json`, mode `0600`. Every writer (Desktop Settings, Remote API, MCP tools) takes the `agent-mode.json.lock` flock, re-reads the file, applies the change, and replaces the file atomically through a uniquely named temp file. Validation is identical in Rust and Python, pinned by `specs/fixtures/agent-mode-validation.json`.
   - Runtime execution state lives in `~/Library/Application Support/com.cxmail.remote/agent-mode.sqlite` (mode `0600`). Remote owns it; Desktop opens it strictly read-only.
9. **Bounded execution.** Concurrency (`max_concurrent`, 1–4, default 2), the rolling 24-hour cap (`max_daily_runs`, 1–100, default 25) and one overall per-run deadline (`timeout_seconds`, 60–1800, default 600) bound every run, automatic or manual.
10. **Notifications fail open.** With Agent Mode off, or its storage broken, locked or corrupt, ordinary notifications behave exactly as they did before Agent Mode existed:
    - With Agent Mode off its storage is never opened from the notification path.
    - The check waits at most 2 seconds for Agent Mode's lock and 2 seconds for its database; past either, or on any exception (a damaged outbox table included), that message gets its ordinary push and Agent Mode is skipped for the rest of that pass, so a locked Agent Mode costs one wait, not one per message. A fault never aborts the notification pass.
    - An outcome-push reservation is `deliveries.state = 'agent'`; a confirmed outcome send becomes `agent_sent`. Reservations expire after 2 hours using `deliveries` alone (the outbox is marked separately, in its own guarded step), so a damaged or dropped `agent_outbox` cannot keep an ordinary push suppressed. Confirmed sends stay.
    - `agent_outbox` is created in its own guarded step after the ordinary tables. A malformed or foreign table disables outcome pushes (they fall back to ordinary ones) and never stops notifications or Remote from starting.
    - The initial push is held only for that exact mailbox row (`msg_id`): by a live run, an outcome push still being delivered, or a pending claim that expires after 10 minutes and is never extended. A finished delivery never suppresses anything: the notification store's own per-device dedupe (with its 7-day retention) owns what was delivered, so a device that never got the outcome still gets its ordinary push, and a different row with the same Message-ID is never suppressed.
    - Every failure path ends with `fallback_notify = 1` and the normal notification. Important mail is never silently dropped.
11. **Credentials stay in memory.** The T3 session token is minted per run, held only in memory, never logged or persisted or put in an error message, and revoked on every exit path. Its label is `cxmail-agent-mode-<run_id>-<nonce>`, journaled (with the session id once known, never the token) in `com.cxmail.remote/agent-mode-t3-sessions.json` (`0600`) before the CLI runs. A revoke is confirmed against `t3 auth session list`. A run's own cleanup (lock wait, revoke, verify) is bounded to 20 seconds; anything unfinished stays journaled for the next pass. Cleanup revokes only journaled credentials no live run holds, including one minted by an issue that timed out (found by its exact label); a session someone else issued with a similar label is never touched. Issuance and cleanup hold one lock, waited for no longer than the run's deadline (cleanup a few seconds), so cleanup never sees a credential that is minted but not yet live. If the journal cannot be written, nothing is issued. An entry whose issue was ambiguous and which is not listed yet is kept until the credential would have expired on its own (its TTL plus 5 minutes), never dropped on one empty listing. A T3 reply that echoes the token, raw or JSON-escaped at any layer (a string-valued structured output is decoded inside the client and checked again), is refused.
12. **No unattended work in development.** A development Remote (`CXMAIL_REMOTE_DEV=1`, no login check) refuses Agent Mode routes unless `CXMAIL_AGENT_MODE_DEV_DIR` names an isolated, non-production directory: canonicalized, outside both production data directories (compared case-insensitively and by inode, so no alias or case variant passes), not a symlink, with no symlinked or hard-linked runtime file and none sharing an inode with a production file, and never pointing at the production mailbox (path or same file). There it runs with fixture storage, no T3 runner and no pushes.

13. **Agent Mode never stops Remote.** `agent_mode` and `t3_runner` are imported only inside the protected init path; a module that fails to import makes Agent Mode unavailable (503), never a Remote that cannot start. Remote starts ordinary notifications and serves HTTP first. Agent Mode is built, recovered and started on its own thread; a failure there is logged and retried every minute. Recovery after a restart only fails live runs in storage; T3 cleanup (pending interrupts, leftover credentials) runs later on the worker's own pass, so a slow or hanging `t3` CLI delays nothing else. Agent Mode is attached to notifications only after recovery succeeds. Each Agent Mode route answers 503 while its storage is unavailable.

14. **A desk's mail is the desk's.** A message a desk will handle (`specs/desks.md`) never starts an automatic Agent Mode run. A manual run still can.

## Configuration (`agent-mode.json`)

| Field | Type | Default | Description |
|---|---|---|---|
| `enabled` | bool | `false` | Master switch for background Agent Mode |
| `allowlist` | string[] | `[]` | Exact addresses (`dana@kestrel.example`) or domain rules (`@kestrel.example`), ASCII-lowercased. Length limits count UTF-8 bytes (local part ≤ 64, matching RFC 5321, domain ≤ 253, labels ≤ 63, no leading or trailing hyphen) |
| `replied_threads` | bool | `true` | Auto-trigger on new replies in threads where the user previously sent a message |
| `require_actionable_for_replied` | bool | `true` | Gate replied-thread triggers through Luna triage (`needs_response >= 0.2`, `needs_action >= 0.5`, or `urgency >= 2`), so FYI and "Thanks!" replies don't start a session |
| `suppress_initial_push` | bool | `true` | Hold back the initial new-mail alert while Agent Mode works |
| `accounts` | string[] | `[]` | Account IDs in scope; empty means all active, non-hidden accounts. The Desktop and iPhone settings offer "All active accounts" as its own choice; deselecting the last selected account is refused, never saved as `[]` |
| `max_concurrent` | int | `2` | Maximum simultaneous background runs (1–4) |
| `max_daily_runs` | int | `25` | Rolling 24-hour cap on runs, manual included (1–100) |
| `timeout_seconds` | int | `600` | Overall deadline for a run (60–1800) |
| `runtime_mode` | string | `approval-required` | T3 runtime mode for launched threads: `approval-required` only (see invariant 3) |
| `revision` | int | `0` | Server-managed. Bumped by every write. A snapshot editor (Desktop Settings, the iPhone's Agent Mode screen) sends back the revision it loaded; a stale one is refused with "Agent Mode settings changed somewhere else", and the UI reloads |
| `start_id` | int or null | `null` | Server-managed activation boundary (see invariant 7) |

## Trigger Evaluation

Remote scans newly arrived unread inbox messages (`m.id > start_id`, within 24 hours) with keyset pagination: 200 rows a page, up to 3 seconds a pass, at least one row per pass, from a persistent cursor that rotates through the window and wraps. A large backlog of ineligible mail therefore cannot hide a newer eligible message. Pending claims that are due are serviced separately from the scan, so they never wait behind it. Luna classification for the replied-thread gate is cached and runs outside the database lock, capped at 5 calls a pass and 400 a day; a message over the cap waits for a later pass. For each message that passes the hard exclusions:

1. **Per-thread override (`thread_overrides`)**:
   - `mute`: never trigger for this conversation.
   - `force` (with `m.id > override.start_id`): eligible (`trigger_reason = 'thread_override'`) only for the correspondent the conversation was forced from (`thread_overrides.participant`, the sender of the message the user forced it on) or one the user has written to in it (invariant 4). A stranger whose References cite the forced thread is not forced in. Remote's and the MCP tool's writers record the participant the same way. Sender authentication and the risk gate still apply.
2. **Allowlist**: exact `from_email` or `@domain` match → eligible (`trigger_reason = 'allowlist'`).
3. **Replied-to thread** (when `replied_threads = true`): an earlier real Sent message from the user to this sender exists in the same `(account_id, thread_key)` (invariant 4).
   - With `require_actionable_for_replied = true`, it also needs a Luna v2 verdict meeting the thresholds above (and no `withheld_reason`). A `junk` category from classification excludes the message. If the body isn't cached yet, the message waits for a later pass.
   - Eligible (`trigger_reason = 'replied_thread'`).

A match creates a **claim** (`claims` table) bound to the exact mailbox row: `msg_id`, folder UIDVALIDITY, sender and a fingerprint of the headers, recipients, thread root and References (`message_binding`). The body and raw authentication headers are not fingerprinted (a body cached after the claim would change it); they are re-judged instead: immediately before dispatch the worker re-reads the message and the exclusions and runs sender authentication and the risk gate again. A claim whose row no longer matches is released ("message changed") and never admits a run. From then on, Notifications holds the initial push for up to `CLAIM_TTL` (10 minutes); the hold is never extended. Up to three claimed candidates a pass are then verified outside the database lock: sender authentication first, then the risk gate. The check counter is incremented before each verification. `wait` rechecks the claim after 2 minutes, `block` releases it, and `pass` admits a run. A trigger that no longer matches at admission (it may be transient, such as a classification not yet available) leaves the claim pending for its next recheck. A claim gives up after 4 checks or 24 hours. A cached classification (`verdicts`) is keyed by the exact row (the binding fingerprint) and a hash of the body it classified, never by Message-ID alone, and the trigger is evaluated again on the row as it is after a deferred classification. If the body changes after admission, the worker treats the missing classification as unknown, not negative: it classifies the new version once (billed once, inside the daily cap) and otherwise re-queues the run (bounded), never skipping it. If verification stalls, the hold expires and the normal push fires.

## Risk gate

`cxmail-mcp remote risk-check <account> <folder> <uid>` (`mcp::server::agent_mode_risk_report`) prints one JSON object:

- `{"status":"assessed","level":"low|medium|high","rules_level":"low|medium|high","model":"rated|unrated|withheld|off|pending","p_phishing","p_ai_instructions","p_impersonation"}`. `rules_level` is the rules' level before the synthetic "model unrated" signal.
- `{"status":"unavailable"}` when the message, the assessment or the model preference can't be read. The preference is read first, before any inference, with a strict reader (`keychain::get_credential_strict`) that keeps a Keychain or file-store error an error instead of falling back to "on". The file store is read straight from disk for this: only a missing file or a missing key is absence, and an unreadable or corrupt file is an error (the ordinary reader treats it as empty). With the model switched off the report returns at once (`model: "off"`, no probabilities) without calling a model.

| Report | Verdict |
|---|---|
| `model` `unrated`/`pending` with `rules_level = high` | `block` (a genuine rule-based HIGH) |
| `unavailable`, unknown level, `model` `unrated`/`pending` otherwise, or a missing, non-numeric or out-of-range probability | `wait` (recheck later; no launch) |
| `level = high`, or any probability ≥ 0.5 | `block` |
| `model` `withheld` or `off` | `block` (no model rating will ever exist) |
| `level` low/medium, `model = rated`, all probabilities < 0.5 | `pass` |

An installed CXMail app that predates this subcommand makes every report `unavailable`, so nothing launches until the helper is updated.

## Admission

`_admit` is the single admission path for automatic and manual runs. An automatic admission consumes its pending claim atomically (an update that must touch exactly that bound row), so two passes cannot both admit it; the hold's expiry is separate from eligibility. Under the database lock it rechecks the security exclusions, the trigger rules, the per-thread rule (one active run per conversation; one per message is also enforced by a partial unique index), `max_concurrent` and the daily cap, then inserts the run. Manual runs (`POST /api/agent-mode/run`, the phone's **Run Agent Mode**) skip the trigger rules, the 24-hour freshness window, the unread requirement and sender authentication, because the user picked the message. They keep the security exclusions (inbox folders only), the risk gate and the caps. They never bind to or reuse a T3 thread (see *Launch or continue*). A repeat run of the same message keeps the earlier attempt in history.

## Session Execution Contract

Remote talks to the running T3 server's MCP endpoint (`remote/t3_runner.py`), never the `t3` CLI's thread commands.

- **Endpoint.** The origin comes from `~/.t3/userdata/server-runtime.json`, read-only. Only loopback origins (`http://127.0.0.1`, `localhost`, `[::1]`) are accepted. Requests go through an opener with no proxy handler and no redirect following; any 3xx is refused, so the bearer never leaves loopback. The protocol is MCP streamable HTTP, `protocolVersion` `2025-06-18`. The `Mcp-Session-Id` from `initialize` is fixed for the session; a reply that changes it is refused.
- **Bounded replies.** Every request runs under the run's one deadline: the connection (connect, status line, headers, body) is shut down when its time runs out, each socket read is limited to the time left, and `read1` returns what has arrived, so a slow trickle, headers included, cannot outlast it. The project resolver, sender authentication and risk helpers (whose own timeouts are 90-120 s) are abandoned when the run's deadline passes. Each reply reads at most 4 MiB, parses SSE events properly (multi-line `data:`) and accepts only the JSON-RPC response whose `id` matches the request. HTTP errors surface as a status code only; T3's error text is never copied into a run.
- **Credentials.** Each run mints a token with `t3 auth session issue --scope orchestration:read --scope orchestration:operate --subject mcp-client --ttl <run deadline> --label cxmail-agent-mode-<run_id>-<nonce> --json`, and revokes it with `t3 auth session revoke <sessionId>` on every exit path, confirmed by `t3 auth session list` (see invariant 11). The token stays in memory only.
- **Repo.** `resolve_project_repo` (through `resolve_repo_strict`, which decodes the fenced reply and requires a real, existing absolute directory) picks the repo. The policy fails closed, with the run **held** ("Needs review: …", normal push) rather than launched:
  - no mapping (`missing`) → held;
  - an automatic run whose project came from anything other than the sender (the account or default mapping, or a contact rule that matches the sender address or the sender's domain) → held. A project derived from other recipients can never steer an unattended run;
  - a mapped path that is not a T3 project → held. There is no fallback to the home project;
  - a resolver failure or malformed path → failed.
- **Launch or continue.** A follow-up reuses the bound T3 thread (`thread_sessions`) only for an automatic run, and only when participant, T3 project id, repo path, runtime mode and T3 environment id all match the binding. Manual runs never bind or reuse a thread. Otherwise it launches a fresh thread. Only a run that ended `ready` binds its thread; a run that ended asking the user something (`needs_input`) is never bound, so no later email is fed into an unanswered question, and an answer given inside that run cannot leave the conversation held. The new message is **held** (status `held`, normal push) and never sent into the bound thread when it is busy (preparing, queued, starting, running, waiting) or when T3 lists pending user-input requests on it. A continuation goes in with `t3_thread_send` in `mode: "queue"`; a new thread uses `t3_thread_launch` with `runtimeMode` `approval-required` and the title `CXMail Agent Mode · <run_id>`. Both carry the run id as `clientRequestId`.
- **Dispatch journal.** `launch_state` is `launching` or `sending` before the call and `launched` (a fresh launch or a continuation), `refused` or `unknown` after. The run's non-secret T3 session id (`t3_session_id`) is saved before dispatch. A restart that cuts off a dispatch mid-call marks it `unknown` ("it may be running, check CX Code") and interrupts nothing. T3 dedupes `clientRequestId` per credential session and derives a launch's thread id from it, and the run's credential is still open, so an uncertain dispatch (timeout, 5xx, torn reply) is retried once with the same request id: T3 returns the original rather than starting a second. Still uncertain, the run fails ("check CX Code"), `launch_state = unknown`, and the normal push goes out. Nothing is ever stopped by title, and no second session is started.
- **Ids first.** The T3 thread, run and environment ids (validated against the safe-id pattern) are saved as soon as launch or send returns. A launch that returns no run id is never adopted from a later wait (the latest turn could be a person's own): the run fails ("check CX Code"), `launch_state = unknown`, nothing is waited on and nothing is ever interrupted.
- **Waiting.** `t3_thread_wait` is polled in ≤ 45 s slices under the one overall deadline. Its result must name the same thread and run:
  - `waiting` → `needs_input`. `t3_thread_wait` carries no pending-request ids, so Remote lists them with `t3_pending_request` (`list`), then reads each (`read`) for the question text. Approvals are not listed, so a wait with no listed request uses a fixed "waiting for your approval" text.
  - `completed` → the structured output is parsed. A string-valued output is decoded inside `T3Client` and secret-checked there; the worker accepts only an already-decoded object. Without valid output the run is `ready` with a generic summary and no draft.
  - A continuation consumes the conversation's binding in the same transaction that records its dispatch; only a validated `ready` outcome binds the thread again. A continuation that asks, fails, times out, crashes, is cancelled or is cut off by a restart leaves no binding for the next email to be queued behind; a follow-up held before dispatch (the thread was busy) keeps it.
  - Any other terminal status → `failed`.
- **Output schema.** `{ status: "ready" | "needs_input" | "skipped", summary: string, question?: string, draft_folder?: string, draft_uid?: integer }`. A draft is linked only when all of these hold:
  - `draft_uid` is an integer in 1..4294967295;
  - the folder is the account's Drafts folder;
  - a CXMail `drafts` row for that UID, with a valid logical `draft_id`, was created and updated at or after the run started (no tolerance), in the folder's current UIDVALIDITY, which is recorded with the draft;
  - the draft's `In-Reply-To` is the original message.
  Otherwise the run is still `ready`, with no draft link. The phone opens a linked draft only by its `draft_id`, through the same generation-aware resolver as a draft link (`/api/draft-link`), never by folder and UID. A run reached through thread fallback (a later message in the same conversation) reports no draft fields, and the iPhone offers **Review Draft** only on the message the run answered. CXMail cannot prove which writer saved a draft; created-after-start, the reply target and the UIDVALIDITY are the evidence.
- **Cancel, timeout, crash.**
  - Cancel marks the run `cancelled` and interrupts exactly its recorded T3 run (`t3_thread_interrupt` with `threadId` and `runId`). `stop` (thread-wide, which would also end a person's own turn or delegated tasks) is never sent; with no recorded run id nothing is interrupted. While an interrupt is unconfirmed, `interrupt_pending` stays set and later passes retry; only `interrupt_requested`, `no_active_run` or `terminal` clears it. A cancel before launch prevents the launch.
  - A timeout interrupts the run the same way and fails it.
  - An exception fails the run with a generic error that contains no exception text.
  - On service start (`AgentMode.start()` only, never from a status read), queued or running runs are failed and, when their exact run is recorded, marked `interrupt_pending`; the worker's next pass interrupts them and cleans up journaled credentials (invariant 13).
  - Every pass starts queued runs no worker started (an admission is committed before dispatch) and fails `running` rows no worker in this process owns once they are 5 minutes past their deadline. Moving `queued` to `running` is atomic, so a run is never started twice; the worker owns the run only after that move commits.
  - A sender-authentication or risk helper that cannot answer when the worker checks (`wait`) re-queues the run (`attempts`, `not_before` 2 minutes later), up to 4 attempts within 24 hours; the ordinary push goes out meanwhile (the hold is not extended).

## Phone Notifications & Deep Links

Outcome pushes go through a durable outbox:

- The run records `delivery = pending` before any network call.
- Each delivery pass claims the run only when it is due and unleased, with a lease (`delivery_lease`, 2 minutes) and an owner token (`delivery_owner`). Only the owner can record a result or count an attempt, so a drainer whose lease lapsed changes nothing.
- Per device (`agent_outbox`, keyed by device and run), Remote rechecks device and account eligibility exactly as for an ordinary push (the device's `start_id`, account opt-in or a watched thread, active and non-hidden account, the same message row), re-reading them for each device as it goes. It leases the row (`uncertain`) and writes an ordinary dedupe row marked `agent` for that device before sending; an attempt that died mid-send is retried after the lease instead of being treated as sent.
- 429, 5xx and transport failures retry with backoff, up to 5 attempts within an hour. The APNs collapse id is `am-` plus 40 hex characters of a SHA-256 (43 bytes, under the 64-byte limit), and the helper refuses an empty or longer one.
- A device that never gets the outcome is released for its ordinary push (its `agent` dedupe row is removed). If every device gave up, the run is marked `delivery = failed` with `fallback_notify = 1` and `release_pending = 1`, and every device it reserved is released; the release is retried every pass until it succeeds, so a crash in between strands no device.
- A sent outcome counts as the message's delivery, so no later ordinary push duplicates it, even after Agent Mode is switched off.
- A crash between finishing the run and sending the push is delivered by the next pass.

`remote/apns.swift` forwards the Agent Mode fields (`agent_run_id`, `agent_status`, `session_url`, and `draft_folder`, `draft_uid`, `draft_id` together, only with a valid lowercase-UUID `draft_id`) with two categories alongside `CXMAIL_SMART_MAIL`. For agent payloads `session_url` must be exactly `https://app.t3.codes/threads/<environment>/<thread>`, with both IDs matching `[A-Za-z0-9][A-Za-z0-9:._-]{0,199}`. The helper rebuilds the link from the two IDs. There is no `rex://`, query, fragment, port, user or extra path. The iPhone app (`MailStore.agentSessionURL`) applies the same rule to pushes and to the Agent Mode screen.

- `CXMAIL_AGENT_READY`:
  - Default tap: opens the email, plus draft review when a validated draft is attached. It never opens the session.
  - Long-press actions: **Review Draft** (when a draft is present), **Open in CX Code**, **Read Email**.
- `CXMAIL_AGENT_INPUT`:
  - Default tap: opens the email and the T3 thread in **CX Code** (`cxcode://threads/<env>/<thread>`, falling back to the universal link).
  - Long-press actions: **Open in CX Code**, **Read Email**.

## Remote API

Authenticated via Tailscale Serve (`Tailscale-User-Login`); POST routes require `X-CXMail-Remote: 1` and a JSON body. A development server answers 403 unless isolated fixture storage is configured (invariant 12).

- `GET /api/agent-mode` returns config, recent runs, active and daily counters, and eligible accounts.
- `POST /api/agent-mode/config` updates settings (a patch; `revision` optional, `start_id` ignored).
- `POST /api/agent-mode/allowlist` with `{ entry, allowed }` adds or removes an exact address or `@domain`.
- `POST /api/agent-mode/thread` with `{ account, folder, uid, mode }` sets `"force"`, `"mute"` or `"default"` on a conversation.
- `POST /api/agent-mode/run` with `{ account, folder, uid }` starts a manual run (see *Admission*).
- `POST /api/agent-mode/cancel` with `{ run_id }` cancels a queued or running run and interrupts its T3 run.

## MCP Tools (`cxmail-mcp`)

- `get_agent_mode` (`UNTRUSTED_OUTPUT`) reads settings, allowlist, thread overrides and recent runs.
- `set_agent_mode_allowlist`, `set_agent_mode_thread` and `set_agent_mode_config` (`SERVER_AUTHORED_OUTPUT`) write through the same locked, validated path as Desktop and Remote. `set_agent_mode_config` accepts `runtime_mode` `approval-required` only. The agent guard (`integrations/agent-guard`) asks a person before each of these three in every Claude session, tainted or clean. In Codex the guard allows one only after an authenticated human review at the unlocked Mac (`review.swift`, within 15 seconds); a Codex session with approvals off, or no review, is denied.
- `cxmail-mcp remote risk-check` is dispatched before the schema migrations run, so it never migrates `cxmail.db`; it does store the risk it assesses in `message_risk` (invariant 5).

## Boundaries (what Agent Mode does not enforce)

- **The agent's tool surface.** `approval-required` makes T3 ask before file edits and before commands the provider does not treat as safe; it is not an approval for every command (the Codex provider runs as `untrusted` with a read-only sandbox, so commands it classes as safe reads run without asking). It does not limit the agent to drafting. What the agent may do is bounded by T3's approvals, the launch prompt's instructions (invariant 2), the disabled `send_email`, and the agent guard on CXMail's own MCP writes, not by a draft-only tool list.
- **Draft provenance.** See *Output schema*: the evidence is timing, reply target and UIDVALIDITY, not a writer signature.
- **Sender identity.** Only Gmail mail is provider-authenticated today (invariant 4).

## Tests

- `remote/test_agent_mode.py` covers every behavior above against a fake T3 runner, a fake authentication check and a fake risk check. `RunnerSecurity` runs the real `T3Client`/`T3Runner` against a local HTTP server to pin redirect and proxy refusal (301/302/303/307/308), token-echo refusal, credential reconciliation, session-id pinning, the response cap and the deadline. The round-3 classes pin fail-open notifications (corrupt, locked and busy Agent Mode storage, a hanging `t3` CLI, a finished run, Agent Mode off), exact-identity dispatch and interrupts, the journaled credentials, the fenced outbox and the job drain. No test reaches a real T3 server, APNs or mailbox.
- `remote/test_server.py` covers the HTTP routes, risk-check wiring, the dev refusal (including case variants, inode aliases and hard links), fenced resolver decoding, and startup: Remote serves and starts notifications while Agent Mode hangs or its database is corrupt.
- Rust: `cxmail-core` `agent_mode` (validation fixtures, revision, boundary, file mode), Desktop `commands::agent_mode`, MCP `agent_mode_*`.
- `integrations/agent-guard/test_guard.py` covers clean and tainted sessions.
- iOS: `AgentModeTests`.

## T3 contracts (checked against the installed bundle)

Verified on 2026-12-18 against the `t3` CLI (npm launcher 0.1.14) and the running server (0.1.16). `server.py` resolves the active runtime version for the CLI.

- `auth session issue` has no runtime-ceiling flag; MCP clients with `orchestration:operate` get `approval-required` unless a ceiling is set.
- `clientRequestId` idempotency is keyed per credential session (`client:<sessionId>`), and `t3_thread_launch` derives the new thread's id from that namespace and the request id (`mcp:launch:<digest>`), so a same-credential retry returns the original launch.
- `t3_thread_wait` returns `{threadId, runId, status, timedOut, next?, resultRun?, output?}`, with no pending-request ids. `t3_pending_request` `list` returns `{requestIds}` (approvals are not listed); `read` returns `{requestId, questions}`.
- `t3_thread_list` accepts `titleContains` (≤ 256), `projectId`, `statuses`, `limit`.
- `t3_thread_interrupt` takes optional `runId`, `stop` and `clientRequestId` and returns `interrupt_requested`, `no_active_run` or `terminal`. `stop: true` is thread-wide (it also stops delegated tasks); Agent Mode never sends it.
- `t3 auth session list --json` lists sessions with ids, subject, scopes and client label, never tokens.
