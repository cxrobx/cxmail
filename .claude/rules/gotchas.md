# Known Gotchas — summary (always loaded)

One rule per gotcha. **The full entry — symptom, why, every guard, the test that pins it — is
in [`docs/gotchas.md`](../../docs/gotchas.md) under the same number. Read it before changing
code a rule names.** Numbers are permanent; gaps are intentional. New gotcha: write the full
entry there, then add its one line here.

## Environment
- **#1** `source "$HOME/.cargo/env"` before cargo/tauri — and *outside* wrappers like `secret run` (dies as `failed to run 'cargo metadata'`).
- **#5/#6** Dev builds use the encrypted `credentials.dat` file store; Keychain is production only.
- **#12** Never run two CXMail instances on one SQLite file — `pkill -f target/debug/cxmail` before restarting dev.
- **#19** Production builds have no DevTools; debug UI in `tauri dev`.
- **#28** Owner builds need `CXMAIL_OWNER_LICENSE=owner`; `strings | grep OWNER` reads 0 on a working build; owner builds skip update checks on purpose.
- **#31** Keychain prompts are gated by the item's ACL trusted-app list (set only at creation), not the partition list. Use `scripts/dev-signed.sh` (`--identifier com.cxmail.app`); sign `cxmail-mcp` after every rebuild (copy + `mv`); the mini's HTTP agent and the laptop's stdio launcher start it via `scripts/run-mcp-signed.sh`, which re-signs it (or refuses; the laptop warns and runs). Audit with `scripts/audit-keychain-acls.sh` (it can truncate — check the count).
- **#42** vitest "21 errors, no tests" = Node 20. Use `~/.nvm/versions/node/v24.11.1/bin`.

## Backend
- **#2** XOAUTH2 SASL string goes raw; async-imap base64s it.
- **#3** async-imap needs the tokio-util compat layer.
- **#4** URL-decode the OAuth callback code.
- **#7** Decode RFC 2047 encoded-words at parse time.
- **#9** Never add `style` to ammonia `tags`; wrap `sanitize_html`/`parse_message` in `catch_unwind`.
- **#10** Every IMAP op needs a timeout (15 s connect, 45 s per account).
- **#11** Keep DB mutex scopes small; never hold a transaction across IMAP awaits.
- **#13** Old MCP drafts with collapsed paragraphs: regenerate through `compose_draft`/`edit_draft`.
- **#14** `insert_body` is INSERT OR REPLACE and nulls six columns — use the targeted UPDATE/upsert helpers on existing rows.
- **#15** `normalize_unstructured_header` unescapes `\"` in `subject` only.
- **#20** AppKit calls go through `run_on_main_thread` (sync commands run on Tokio workers).
- **#21/#21b** Detected meeting join URL goes in `description`, never `location`; dtstart Z-contract; read tz from the time's own line; use `s.get(..n)`, never a length-guarded slice; detector fixes need a refresh-only migration probed on a `.backup` copy.
- **#22** Don't use `layout="card"` for correspondence — Gmail folds it.
- **#23** Compare ISO timestamps as `datetime(col) <= datetime('now')`; don't change the stored format.
- **#24/#35** "Open in Claude": AppleScript `new window with configuration` first (shell-quote `command`, cwd raw), `open -na --window-save-state=never` fallback; needs both Apple Events grants.
- **#66** With a Herdr host a handoff runs on another Mac: bare `claude`, no local existence check, no Ghostty fallback, and Continue in terminal must carry its transcript in its own folder (never `claude-chat`, which holds `mcp.json`).
- **#25** Drafts carry attachment metadata only — reopen must reload bytes or the next save drops them.
- **#33/#34** Designed MCP HTML needs `layout` to survive compose-open; don't build bullets from table rows; don't use `rich` for plain prose.
- **#36** `MailRule` validation lives in Rust and `mailRuleValidation.ts` (change both); empty conditions match everything; one matcher (`scan_rule_matches`); `apply_mail_rule` dry-runs by default; keep stdin open when probing over stdio.
- **#37** Raw headers live in `message_headers`, never on `message_bodies` (the body-cache flag); use `BODY.PEEK`; no backfill.
- **#38** Draining an async-imap stream never shows a tagged NO/BAD — use `run_command_and_check_ok`; grep `uid_store` itself.
- **#39** `Re:` drafts need a reply target (`validate_reply_threading`); `buildDraftComposeProps` is the single reopen-props builder.
- **#41** No IMAP STARTTLS (`BufReader::into_inner` drops bytes); no `TlsMode::Plain`; folder heuristics match the last segment whole; `folder_of_type` is the single accessor.
- **#44** Zoom links live in `zoom_meetings` (no FKs, remote-triple key), never a `gcal_events` column; never delete a Zoom meeting on absence; `start_url` is unrepresentable.
- **#45** `u8 as char` is a Latin-1 decode — accumulate bytes, decode once; grep `as char` after touching any decoder.
- **#46** `believed_open` is not a socket count; trust `lsof`. Test the protocol, not ICMP.
- **#47** Dash rule is enforced at the write boundary (`enforce_dash_rule`, `call_inference_prose`) on authored text only, before quote/signature; never touch tag interiors, URLs or unspaced en-dashes.
- **#48** `normalize_cell_text` wraps bare `<td>` text in a `<p>` whose four `inherit` declarations are load-bearing; it is layout-neutral, not a rendering fix.
- **#49** `--add-dir` is variadic: prompt first, `--add-dir` last; read the prompt file by absolute path.
- **#56** Draft attachment bytes are cached in `draft_attachment_blobs` (empty = not cached); spawn the LOGOUT, don't await it.
- **#57** `edit_draft` order: claim → preflight → APPEND → retire old UID with `UID EXPUNGE`. Drafts are addressed by `draft_id` + `expected_uid`; `drafts.link` is forward-only per `(uidvalidity, folder)`.
- **#58** MCP draft prose comes from the calling agent; `instruction` → `agy` is a separate authorship path with a test-pinned containment argv. Sign `cxmail-mcp` with its default identifier.
- **#68** A draft's current revision is the server's to say: writers `draft_revisions::scan` + `resolve` before the APPEND and `retire` older revisions after; cross-Mac live updates go through `draft_watch` (held session, NOOP every 3 s, never IDLE on Gmail Drafts, which arrives ~30 s late, and never a login per check).
- **#67** Send never writes a `Bcc:` header (mail-send writes the builder verbatim): Bcc goes in the envelope only via `smtp::envelope_rcpts`; drafts keep theirs.
- **#69** Every full-message fetch stores through `body_store`; a body row is a cache hit only with `attachment_metadata_checked` (the image policy judges nothing less); phone body misses and actions (flag/archive/move/trash) go through `body_fetch::shared()` (one held session per account), never a fresh login per call. A held session must drain every response; only a BAD falls back to COPY, and nothing after a COPY is retried.
- **#70** Any binary that refreshes Gmail must be built under `secret run -k CXMAIL_GOOGLE_CLIENT_ID -k CXMAIL_GOOGLE_CLIENT_SECRET`; the phone's send helper (`CXMAIL_SEND_BIN`) goes in only through `remote/install-send-helper.sh`, which `/ship` step 4c runs.
- **#72** An `approval_expired`, `fingerprint_mismatch` or past-expiry paused campaign can only be **approved** again; `resume_campaign` refuses it, so no client may offer Resume (iOS `approvalLapsed`). The phone alert reads the runner's `campaign_paused` event: keep its `actor` and `reason`.
- **#73** `cx-` codes: one hash (`mail::short_id`) and one resolver (`db::short_ids`), never ported; a clash (departed emails count) refuses and nobody picks; IMAP calls in `server.rs` pass `codes::expected()`, stored reads end with `codes::confirm_row`; new message tools go in `mcp/codes.rs` `TOOLS`/`NO_CODES`; clash/miss errors are unfenced, so no subject or sender; a sender's words reach a prompt only through `email::email_id`; only the app fetches missing mail (`fetch_missing`), and only `fetch=1` links ask it to from the phone.
- **#74** Account sharing between two Macs: "dead" is only `invalid_grant` or `imap::login_refused`, never `ReauthRequired`; check-then-save under `keychain::sign_in_turn()`; a person's sign-in is saved by `save_sign_in` (with its account, both or neither), never stored to be tested; the secret that proves a sign-in is saved last; an answer sends exactly the copy it tried; shared secrets go through `store_in_keychain_only`; only `Add` adds an account, and `Repair` goes only to a Mac known to have it; `credentials.dat` is never written when it can't be read; no MCP tool, bridge kind, link or phone route may name it; the eight rules are pinned by `rule_N_…` tests.
- **#75** A replaced mailbox can keep its UIDVALIDITY (Gmail account deleted and made again): every sync starts through `sync::start_folder_sync`, which compares stored Message-IDs with the server and moves a replaced folder's mail to a local `old` folder. Rows are deleted only on proof; a refused question or half an answer fails the sync; a tie is no proof; never wind `sync_state` back before the check or store search finds without `sync::headers_to_store`. Old folders never reach a server (`old_mail::check_on_server`); `sync_state.id` is the folder's generation, so anything decided earlier must check it or the Message-ID before acting; outside a sync, never drop a synced folder's row because its UID is another email now, or any row the server lacks unless `is_same_mailbox` says yes; a UID with no stored row is a stranger, and nothing is sent for one the server no longer has (`is_there`, not `other_emails`); a saved draft is stored only if `may_store` says yes; a draft's number is retired only when `is_same_draft` says yes, and its row only by Message-ID (`evict`); an action delayed by Undo carries `chosen_messages` rows; window caches key by `messageKey`; a new column that names a folder must be handled in `old_mail.rs` (a test fails until it is).
- **#76** "A person wrote this" (`remote/address_groups.py`, phone alerts for forwarded addresses): Cloudflare Email Routing stamps its own `Feedback-ID` on every forwarded message, so only another sender's counts as bulk; the word lists mirror `needs_you.rs` (a test pins them); address tabs come from inbox groups whose rules are all `to_list`.
- **#77** Mail from a Gmail address on another domain goes through the Gmail API (`email/gmail_alias.rs`): `smtp.gmail.com` ignores the address's own mail server and fails DMARC. An unanswered route check refuses the send, never falls back; Bcc is a header on that route only; the sent Message-ID is Gmail's, not ours.
- **#71** Phone draft edits carry the prose as `edit_html`/`body_html`, re-sanitized and restyled on the mini; `edit_text` alone flattens formatting on save.
- **#64** In-app chat security is `--tools` + `--permission-mode manual` + `--strict-mcp-config`; `--allowedTools` is additive; CXTasks writes always ask.

## Database
- **#26** FTS5 by triggers: never `recursive_triggers`, `messages` stays INSERT OR IGNORE, never write `messages_fts` directly, keywords through `build_match_expr`.
- **#30** `message_id` exists in three spellings — match `IN (variants)`, never `trim()` on the column; nothing fallible after the APPEND; don't touch `format_quoted_history`; check `EXPLAIN QUERY PLAN` uses the lookup's own key.
- **#40** Subject-fallback threading requires a reply prefix; verify with the GROUP BY top-10 query on real data.
- **#43** Pinned voice rules are separate from `profile_json` and have no FK to profiles. Voice learning compares the *first* draft with what was sent; a pattern needs 3 emails on 3 days and the user's yes, and only ever becomes a suggestion.
- **#50** Google has no "invitation sent" fact — `invite_notifications` records it after the 2xx; never label `sent` as "received"; cancellations need an explicit `notify`.
- **#54** Hidden accounts: every aggregate embeds `visible_in_aggregates_sql`; don't pre-filter ids in the frontend (`[]`→`undefined` means all).
- **#61** Thread members span folders: dedupe by rank (it orders, never filters); drafts counted separately (`thread_draft_count`).
- **#63** Send-as: Sent-folder `From:` is proof, delivery headers only suggest, `To:` is neither; removal tombstones in `send_as_hidden`.

## Frontend
- **Sender trust is not message authentication:** automatic images require the shared `image_policy` result (trusted exact address + current provider-authenticated From domain + no Medium/High/Junk flag). Never treat the old address-only `images_trusted` field or a bare `dmarc=pass` regex as permission; keep CSS images behind CSP too.
- **Human-reader MCP envelope leakage:** remote body fetches must decode the matching-nonce safety envelope and omit `_meta["cxmail/server-authored"]` notes before parsing preview/read headers. Otherwise HTML silently falls back to plain text with visible agent markers. `remote/test_server.py` pins fenced HTML, plain mail, invalid nonces and unchanged agent-tool output; desktop IPC reads stored bodies directly.
- **#8** Account-row click selects; chevron collapses.
- **#16/#17** Radix `Trigger asChild` may swallow your `onContextMenu` — use `onOpenChange`.
- **#18** HMR doesn't re-run module-level code — Cmd+R.
- **#27** Spellcheck squiggles need the `WebContinuousSpellCheckingEnabled` user default as well as the attribute.
- **#29** The email `srcdoc` iframe inherits the CSP — scripts load from `public/email-frame.js`, never inline or hash-allowed.
- **#32** A selection's own `account_id` wins over the view's.
- **#33** Editable ProseMirror node views need an uneditable root; flush `flushHtmlBlockEdits()` in `buildOutgoingEmail()`; verify in a real browser, not jsdom.
- **#51** Window drag needs `data-tauri-drag-region="deep"` and the `core:window:allow-start-dragging` grant; `-webkit-app-region` is inert.
- **#52/#59/#60** Glass: root element paints nothing; floating UI uses `-solid` tokens; `clampTransparency` guards NaN; the blur is CGS (window boots opaque, Reduce Transparency is ours); per-area transparency is a solved veil; verify with region `screencapture`, not Playwright.
- **#53** "Account is selected" needs all four terms, not `selectedAccountId` alone.
- **#55** Compose windows carry an identity `key` that follows the draft's UID; `openDraftForEdit` is single-flight.
- **#62** Drafts saved by another client lose CXMail's markers — `recoverForeignDraftHtml` + `placeSignature`.
- **#65** Vault theme: `AppLayout`'s root carries the preference (`"vault"`), not the resolved theme; palettes are validated as `[u8; 3]`.

## Recurring rules
- **Probe any data migration on a `.backup` copy of the real mailbox** (#21b, #45, #47, #56) — unit tests have passed against broken versions every time.
- **One matcher per question** (#36, #49, #50, #54, #61) — reuse the helper, don't write a second query.
- **Your own `mcp__cxmail__*` tools run the binary from session start** (#47) — test a rebuilt MCP over stdio.

- **Native fixed-width mail crops on closed Duo:** `max-width:100%` alone cannot contain a table’s minimum content width. Keep the WKWebView constrained to the proposed native width, fit overflowing HTML with constant isolated-world host code, and measure the scaled height including padding. Refit on width/content-size changes without enabling email JavaScript or relaxing CSP.
- **Native reader jitter on wide mail:** iOS text autosizing inflates text in content wider than the viewport, and recomputes it on every fitting pass, so heights flip and each refit triggers the next. Keep `text-size-adjust:100%` in `EmailHTMLView.document` and the old≠new guard on the contentSize observer.
