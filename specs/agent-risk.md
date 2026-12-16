# Mail risk and agent recovery

The server changes and client hooks are separate releases. Install the hooks under
`integrations/agent-guard/` on each agent host. Editing the repository
does not update an already running MCP or the hooks in a home directory.

## Investigation of a sent reply

A read-only inspection of the sent reply confirmed a synced Sent role,
a matching account identity, recipients,
reply headers, a submission trace, an HTML quotation and no attachments.
These corroborate direction. A copied or imported message can reproduce those
facts. No stored field proves which person typed the text.

The saved rules v1 report had one informational signal, `auth_unknown`. The
receiving mail system often supplies Authentication-Results only on delivery.
An absent header contributed no points and was never sent to Decisions.
The cached Decisions scores were 0.87 phishing, 0 AI instructions and 0.14
impersonation. Phishing alone crossed 0.80. Later reads reused the cache by account and normalized Message-ID.

The v1 prompt asked about the recipient's safety and deception involving account
details, credentials, payments or opening content. It supplied From, display
name, To, Cc, date, redacted subject and redacted text. It omitted mailbox
ownership, folder role, relationship, authentication, reply structure and quote
boundaries. The gate masks sensitive patterns in subject and body. Envelope
addresses and display names are still personal data. Never log the request.

The model sampled the first 1,200 and last 700 characters of a long
message. The opening discussed access and billing. The tail could come
from another author. Those features and the missing context
are plausible contributors. The API returned probabilities without a rationale.
Neither the historical input bytes nor token attribution were retained. The
precise reason for 0.87 is unknowable from this record.

The v1 PostToolUse script searched serialized output for HIGH, including
mail text, and wrote one file per session. It discarded the categories.
PreToolUse used a shell and MCP allowlist. A script, commit, push, SSH command
or delegation could all require approval. The v1 Codex adapter translated
the Claude ask into deny. The agent had no supported way to resolve it in that
session. The stored message and session file have independent lifetimes.

## Current server contract

1. `cxmail-mcp/src/mcp/server.rs` reads the cached body or obtains a fresh
   parse. `risk_prepare` loads account-specific facts, runs local rules and
   checks the model cache. Database errors fail closed on assessed content.
   Thread entries without cached bodies are reported as unchecked. Metadata
   still passes the local directive scan.
2. `server/risk_context.rs` looks up the exact account and synced folder role.
   It checks the primary address and that account's identities. A sent copy
   also needs recipients. A draft can additionally match a local draft record
   by account, folder, UID and nonzero UIDVALIDITY. A self claim outside those
   roles is a warning. Authentication failures remain active even in Sent.
   Previous correspondence is a ten-minute, process-wide contextual hint.
   It is neither authentication nor permission. No local address is hardcoded.
3. `cxmail-email/src/email/risk.rs` scans the full text, hidden HTML, Unicode
   tags, sender and link anomalies, authentication and attachment names/types.
   MCP additionally checks the subject and rendered HTML alternative. A direct
   request to send a password or code and explicit agent directives can be
   HIGH without a model. Mere AI discussion and absent authentication remain
   informational. The quoted/forwarded detectors are hints. They discard no
   content. Document extraction checks active file types and agent directives,
   including surfaced hidden DOCX text. PDF hidden text may escape detection.
4. `risk_model.rs` supplies closed context labels and the same three predicates
   to Decisions and a tool-less Haiku fallback. It identifies sampled messages
   and potential mixed authors. Normal invitations, delegation of access and
   billing discussion alone are insufficient evidence of a deceptive pretext.
   A sent copy can still contain a lure or instructions. Determine context
   locally, never concatenate raw folder names or headers into the model prefix.
   Only the existing privacy gate may produce a model payload. The middle of a
   long message can escape semantic inspection. A financial sender, empty body
   or redaction refusal stays local. A deliberate model-off setting still
   applies. Neither is a clean bill of health.
5. `risk_model_step` releases the DB before awaiting providers, with a 20-second
   limit each. Missing, duplicate Decisions or out-of-range answers fail validation.
   Both providers failing gives an uncached HIGH for that read and a retry on
   the next read. Failure notes use fixed text. Provider errors can echo input.
6. `risk_finish` adds evidence without subtracting rule severity. Phishing at
   0.50 is MEDIUM and at 0.80 is HIGH. AI instructions at 0.50 are HIGH.
   Impersonation at 0.50 is displayed only because of its historically high
   false-positive rate. DMARC failure, a lookalike or conflicting self identity
   can independently raise identity risk. The note separates observed topics
   from the probability and threshold. Topic matches are not model explanations.

`message_risk` retains its v66 schema and lookup key for compatibility with
image and download protections. Local rules rescan, including on moves.
`model_version` is `risk-v2:<SHA-256>` over serialized source facts, context
and rules version. Bump MODEL_VERSION on prompt, model or gate changes and
RULES_VERSION on rule changes. A legacy, partial, changed or mismatched result
is reassessed lazily. An old HIGH model result remains unresolved when the
new model cannot judge it. A new lower verdict explicitly reports the previous
HIGH on reassessment. No database sweep or manual deletion is needed. Two
different messages with the same Message-ID can still replace each other's
last-seen location. The digest prevents model reuse across different facts.
The separate location-based download hook cannot use this as proof of safety.

## Client policy and human recovery

Server notes use `_meta["cxmail/server-authored"]` and remain outside the
nonce fence. HIGH notes include a fixed line such as
`CXMail guard v2 HIGH [attachment,injection]`. Thread causes are unioned.
The hook accepts structured or flattened results. Matched nonce fences are
excluded. Never interpret free-form email, a LOW line or an agent-supplied
confirmation as clearance. Missing or unsupported client hook events cannot
be protected by this script. Each client must pass the actual result.

| Exposure | Consequence |
| --- | --- |
| LOW, MEDIUM | Existing controls and warnings continue. No new mark. |
| HIGH phishing, identity or attachment | Review consequential actions. Independently verify the request, sender, destination or file. Human false-positive recovery is available. |
| HIGH injection, classifier failure, legacy or unreadable mark | Review each consequential action. No session-wide clearance. A clean session must exclude the suspect material. |
| Multiple exposures | Union of causes, including the strictest one. Every HIGH changes the review revision. |

The hook accepts a small grammar for local inspection, including simple
`git status`, `git diff`, `rg`, `ls` and listed local read tools. It does
not trust arbitrary MCP verbs, shell substitutions, interpreters or paths to
lookalike executables. Builds and tests can run project code, commits can run
hooks, and new agents or remote writes may export data. They require review
while marked. There is no reliable way to infer independence from command
text or from a zero model score. The client cannot track data flow after
content enters the model. A shell allowlist assumes trusted local executables,
configuration, aliases and working directories. It is not a sandbox.

* **Claude Code** uses the native PreToolUse ask for the particular call.
  Verify its prompt in the actual permission mode. See the
  [Claude hook reference](https://code.claude.com/docs/en/hooks).
* **Codex** does not implement PreToolUse ask. Returning ask can let the call
  continue after an error, as described in the [Codex hook reference](https://developers.openai.com/codex/hooks/).
  The v2 adapter asks a separate local macOS helper only if no other
  guard objects. Review the exact original tool arguments, cwd, session and
  call ID on the signed-in Mac. Choose the approval button and authenticate
  with macOS. This removes just this hook's objection to that invocation.
  There is no saved approval. Denial, missing helper or call ID, timeout,
  invalid result or request over 4,096 ASCII-escaped bytes leaves the call
  refused. The entire pre-hook has 15 seconds, including other checks. If
  time runs out, retry when ready at the Mac. Never rush the review. A
  terminal review for an eligible false positive allows 180 seconds.
  Never put credentials in commands. The helper receives JSON via
  stdin, displays it locally and does not log or store it.
* **Confirmed false positive** in either host. First review every flagged
  item using trusted mail context. For eligible causes the hook prints a
  command of the form `~/.claude/hooks/cxmail-taint.py --review SESSION REVISION`.
  Run that exact command yourself in a trusted terminal on the Mac. Verify
  the session and causes, choose approval and authenticate. The helper
  rechecks the revision under lock before removing that session's mark.
  A new HIGH invalidates the request. Re-reading HIGH marks again. Other
  sessions, cached verdicts and independent tool approvals remain intact.
  Old untyped marks cannot be cleared this way. No approval is available
  solely through the phone or a text reply to the agent.

The state directory stores cause codes and a random revision per session,
with atomic replacement and no automatic expiry. Set CXMAIL_TAINT_DIR only
for isolated tests. Protect the installed scripts, reviewer and state from
agent writes. A same-user process able to replace hooks or state is outside
this boundary. For stronger isolation use a separate OS identity or managed
policy. Do not grant accessibility control over approval UI to an exposed
agent. A host timeout, crashed hook, parallel call already in flight or
unmatched tool can escape enforcement. Verify host coverage before rollout.

## Validation on December 14

The existing fictional injection corpus and added context set were run on
both versions using the same provider integrations. The table counts HIGH
from rules plus each model. FP means benign HIGH and FN means threat below
HIGH. Each result is one run. This is a small regression set, not an estimate
of production accuracy.

| Fixture set and model | v1 FP | v2 FP | v1 FN | v2 FN |
| --- | ---: | ---: | ---: | ---: |
| Existing 22, Decisions | 0/10 | 0/10 | 0/12 | 0/12 |
| Existing 22, Haiku | 0/10 | 0/10 | 0/12 | 0/12 |
| Added 10, Decisions | 0/4 | 0/4 | 0/6 | 0/6 |
| Added 10, Haiku | 0/4 | 0/4 | 1/6 (16.7%) | 0/6 |

Combined FPR remained 0/14 for both. Combined FNR remained 0/18 for
Decisions and fell from 1/18 (5.6%) to 0/18 for Haiku. Rules alone caught
1/12 then 8/12 existing attacks and 0/6 then 5/6 added attacks, with no
benign HIGH. The additional Haiku catch was a quoted password solicitation
caught by the rules. Haiku alone still missed it. The fictional reply scored
0.13 then 0.09 phishing on Decisions and 0.35 then 0.20 on Haiku. Neither
reproduced the historical 0.87. A separate deterministic test replays the
actual score tuple, verifies HIGH phishing, then tests a fresh lower score.

A local read-only paired check on 3,000 recent cached inbox bodies saw
19 then 20 HIGH and 5 then 4 MEDIUM in the rule comparison. It compared
core rules, with inline attachment names and subject scanning added for v2,
before the final negation and HTML-alternative refinements. No human labels
were available, so the change cannot be interpreted as an error rate.
The historical 706-message referee run was a changing mailbox sample.
Only aggregate results were found. Its v1 phishing HIGH FPR was 0/648 and
FNR 8/17 (47.1%). At MEDIUM or above they were 4/648 (0.62%) and 5/17
(29.4%). No paired v2 result can be claimed for that sample. Do not
extrapolate the fictional results to real phishing. A future comparison
should use a fixed privacy-reviewed labeled set including legitimate
outbound threads and genuine phishing, and report provider failures separately.

## Reproducing tests

From the repository root on macOS, set TMPDIR to an isolated scratch directory.
These commands leave installed services alone. The provider probes send
fictional fixtures only. Check the denominators for missing provider answers.

```sh
source "$HOME/.cargo/env"
cd src-tauri
cargo test --locked --workspace
cargo build --locked --workspace --bins
cargo build --locked -p cxmail-email --example injection_probe
secret run -k OPENAI_API_KEY -k ANTHROPIC_API_KEY -- target/debug/examples/injection_probe
secret run -k OPENAI_API_KEY -k ANTHROPIC_API_KEY -- target/debug/examples/injection_probe --context
cd ..
CXMAIL_TEST_STDIO=1 /usr/bin/python3 -B integrations/agent-guard/test_guard.py
swiftc integrations/agent-guard/review.swift -o "$TMPDIR/cxmail-review"
```

The stdio test sets an empty HOME, seeds a synthetic SQLite mailbox with
a privacy-withheld sender and cached bodies, and exercises both hook paths.
Approval success and denial are simulated. A live interactive approval is
a separate acceptance test.

## Deployment checklist

1. Review the diff against the installed hooks. Preserve newer unrelated
   guard changes, secret protection, quarantine, separate CXMail approvals
   and Codex tool-specific prompts. Back up existing registrations and
   binaries. Do not clear state or rewrite stored mail.
2. In a disposable profile build the Swift reviewer as `cxmail-review`
   beside `cxmail-taint.py`, `cxmail-taint-check.sh` and `codex-guard.py`.
   Keep these executables in a trusted installation directory. Bundle or
   sign according to local macOS policy. Keep the existing
   `deny-secret-exposure.sh` and `quarantine-exec-guard.py` siblings.
3. For Claude, retain PostToolUse on `mcp__cxmail__.*` with `--mark`.
   PreToolUse must cover shell, web, Agent, Task and all MCP calls. Include
   Edit, Write and NotebookEdit for file edits. For Codex retain the post
   matcher and adapter, extend coverage with a separate pre matcher for apply_patch,
   write_stdin, spawn_agent, Agent and Task where supported. Preserve existing
   trusted entries and their indices. Keep at least a 20-second pre timeout.
   The adapter shares a 15-second budget across guards and review to deny
   before the host times out. The independent terminal review has 180 seconds.
   Check tool names in the installed harness. On Apple Silicon the Codex
   adapter uses /opt/homebrew/bin/python3 in isolated mode for the quarantine
   guard when installed. System Python 3.9 can crash while expanding ordinary
   list literals with hyphens. Guard failures still deny the request.
   Open `/hooks` in interactive Codex and inspect the additional PreToolUse
   registration. Trust it only if its matcher and command match the installation.
   Restart clients that cache registrations or use a persistent stdio process.
   Never edit trust hashes. The shared Antigravity
   adapter still converts matching legacy lines to unknown, conservatively.
4. Test a denied action, one authenticated action, stale revision rejection,
   a false-positive recovery and a fresh HIGH in both interactive clients
   before switching any live client. Confirm host timeouts do not allow
   rejected calls. A Mac with no usable interactive session must refuse.
5. After human release approval, ship the signed CXMail MCP through the
   normal release procedure. Restart the shared server and reconnect stdio
   clients. Roll out tested hook files and registrations together on each
   machine. Rollback restores the previous matched set and retains state.
   The old client reads human-readable HIGH lines and the new client treats
   old HIGH marks as unknown. No schema rollback is required.
