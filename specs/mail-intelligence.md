# Mail intelligence

Proactive replies, hybrid semantic/document search, and the Needs You action queue
share local message identities and respect hidden-account/search scope.

## Proactive replies

Per-account opt-in, off by default. A bounded background worker prepares plain-text
suggestions for actionable, unanswered inbound threads, using recipient voice and
pinned rules. Suggestions are stored locally, linked to the message and a snapshot
of its thread. No SMTP or IMAP draft write occurs until the user opens the suggestion
in compose; normal autosave, quote, signature and send behavior then applies.
New replies invalidate suggestions. Human-edited drafts are independent and cannot
be replaced by the worker. Unknown facts remain placeholders. Background payloads
use the existing privacy gate; opted-out accounts never reach inference.

## Search

Local, trigger-maintained document chunks cover cached email bodies and supported
attachments (text, PDF text, DOCX). Extractors have input/output bounds, do not
execute content, and do not write attachment filenames to disk. PDF passages retain
physical page numbers, including gaps for pages with no selectable text. Legacy
binary Office files are unsupported. Older attachments can be indexed explicitly
by fetching their original message. New downloads and parses index locally.

File history reads cached metadata from up to 200 thread members in the same
account. It groups files by SHA-256 of decoded bytes, keeping identical names
with different content separate. Check copy verifies an older file on demand.
Quick Look opens a temporary private file with an extension inferred from its
bytes. The preview file is removed when the viewer closes or times out.

Index scan explicitly requests local macOS Vision recognition of a JPEG, PNG
or the first six pages of a PDF, up to 5 MiB, in the sandboxed extraction helper.
Every recognized source is marked for verification. Recognized passages use
the same search and AI settings as other indexed text, including any enabled
remote embeddings. Ordinary parsing never runs OCR.

Semantic indexing is a separate per-account opt-in. An OpenAI-compatible embeddings
endpoint supplies real vectors. Local endpoints: Ollama or the existing loopback-only vault EmbeddingGemma 2 service; alternatively use
the configured OpenAI/compatible AI provider. Vectors are keyed by endpoint and
model so incompatible indices cannot mix; only their fingerprint is stored in SQLite.
Indexing never holds a DB lock across network I/O. A remote endpoint has a daily
cap; local embedding is free and uncapped. Turning meaning search on starts a pass
immediately, and passes work the backlog newest mail first in batches of 32, each
pass time-boxed below the two-minute tick. Settings shows indexed / pending counts
over exactly the chunks the indexer will pick up.
Hidden accounts are excluded from background generation and indexing. Nomic models
receive their documented `search_document` / `search_query` task prefixes.
Disabling an account excludes its vectors, including semantic-only hits in cached native pagination.
Native search fuses ranked keyword, document and semantic candidates with RRF,
deduplicates mailbox copies within each account, and keeps immutable ranked cursors.
Model-specific similarity gates reject weak matches; the local fiction-only live
probe covers paraphrases and null queries. “Most recent” is explicit date-ordering
intent. The local companion indexer is bounded, newest-first, and independent of
the desktop window. It never uses a remote embedding provider.
Keyword and semantic hits share all metadata/account filters. Keyword results remain
available without an embeddings provider and appear before semantic results on Mac
and iOS. Quoted metadata values such as `from:"Sam Smith"` keep meaning search
available. Quoted keyword phrases and exclusions use whole-message keyword search.
The indexer packs existing vectors locally into a disposable binary cache. JSON
vectors remain readable by older helpers and are used while the cache catches up.
Ask Mail fuses scoped whole-message, document and semantic results, reserves
room for an independent semantic hit, and numbers the exact retrieved passages.
Each citation links to its passage, source message, date and document page when
available. The app validates citation IDs against the retrieved passages.
A citation outside the results is an error; an answer that cites nothing (the
evidence was insufficient) is shown and marked unverified.

## Writing

Review keeps revisions in the open writing panel. Compare changes by paragraph,
keep or accept individual changes, and restore the original while the editor
still matches the reviewed draft. Switching draft context or editing the body
invalidates stale operations. Writing voice shows provider and sample scope
before building a profile. Pin or remove account and contact rules independently.
A rule is followed in every email. A style suggestion is a preference the writer
weighs for each email and may set aside; it is never reported as broken, and one
step turns it into a rule or back. Resetting a profile keeps both. Excluding a contact removes their learned
profile and prevents future sampling of their mail. Existing account profiles
remain until separately reset or rebuilt.

## Needs You

Needs my response surfaces inbound work with request text and evidence from
cached mail. A newer sent response clears the request. Waiting on them shows
outstanding sent requests to prior correspondents and explicitly tracked
follow-ups. A newer message in the conversation clears the old request. A
follow-up opens a draft for review. Done is local, grouped by account and
reversible. Deadline corrections and queue snoozes stay on this device.

On macOS, More offers **Not important** for a genuine request you can skip
and **False positive** when there was no request. Each decision removes the
current group from Needs You, including its briefing, without changing mail
flags. The database checks group membership again before saving the mark.
If a new message joined the group, refresh and review it first.

**Settings → Needs You** lists marks, current recommendations with reasons,
and active or dismissed alert rules. Undo and Restore remove one decision.
Only messages still eligible for the queue return. Previous Wrong reason
overrides can be restored while their source is still in the underlying queue.

Two separate marks on a system alert can suggest a rule. Apply rule affects
current and future alerts for that account, sender address and exact trimmed
subject. Starred messages and recognized replies to sent mail bypass the rule.
Removing a rule preserves individual marks. Dismissing a suggestion leaves mail
visible and can be reversed in Rules. Feedback stays in the local database
(schema 77). It includes sender, subject, decision, date, group size and links
to the source rows. It does not copy message bodies or contact a model.

The desktop briefing includes new requests since yesterday, overdue and due
items, waits of at least three weekdays and personal promises. It can omit
selected senders or reasons. The optional notification shows a count once a day
while the app is running, within 30 minutes of the chosen local time.

Personal promises use the first explicit English commitment in the cached
authored text of a recent sent message. Tracking a promise requires choosing a
time. Replies from other people leave these personal reminders open. Neither
suggestions nor reminders send mail. Mobile retains the two conversation lanes.

## Personal rules

Three consistent manual category moves or snoozes on distinct inbox messages
from one address on one account in 30 days can suggest a rule. New manual moves
no longer create domain-wide defaults. Existing saved defaults are preserved.
Automatic actions never supply training examples.

Review the dry run and exclusions before enabling a local category change or
24-hour snooze. By default, rules affect future mail and skip starred mail and
attachments. With attachment protection enabled, classification waits for
attachment metadata. Manual decisions, pinned, muted, junk and already snoozed
mail are protected. Applying to the previous 30 days requires explicit opt-in
and an unchanged preview of up to 200 matching messages.

Disable and undo reverts only changes still owned by that rule. Later edits and
replacement snoozes survive rollback. Dismissed patterns stay hidden for 30 days.

## Verification

Cover fresh/v64 migrations, trigger updates and deletion, account scope (including
empty and hidden scopes), vector validation/model changes, attachment extraction,
reply resolution, stale suggestions, deadline parsing and citation validation.
Frontend checks cover queue lanes, suggestion-to-compose, settings and source links.
Run npm tests/build and cargo test --workspace with the Cargo environment loaded.
