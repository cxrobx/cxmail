# Needs You feedback sync

The Duo reads and writes the mini's CXMail feedback through the existing companion. A per-user job on the mini exchanges feedback with the laptop at login and roughly every minute while both Macs are reachable. A sleeping laptop catches up on a subsequent run. Refresh Needs You or reopen its settings to see incoming decisions.

## Install and check

Run `./scripts/install-needs-you-sync.sh` from the project on the mini, as the logged-in user. Rerun after editing the worker. Both Macs need the feedback tables, system Python 3 and the existing trusted `ssh laptop` connection from the mini. The mini runs a private installed copy and streams the same code through SSH standard input on each run. The laptop needs no persistent service. Neither Mac needs a running CXMail window.

```sh
launchctl print "gui/$(id -u)/com.cx.cxmail-needs-you-sync"
cat "$HOME/Library/Application Support/com.cxmail.app/NeedsYouSync/status.json"
```

A successful round trip records `result` as `ok`, `last_success` in Unix seconds, and the counts of shared accounts, decisions and explicit rules. A failed attempt keeps the previous successful counts and time. A missing `last_success` means no round trip has completed. If `ConnectionError` persists with the laptop awake, check `ssh -o BatchMode=yes -o ConnectTimeout=8 laptop /usr/bin/python3 --version`. After fixing connectivity, run `launchctl kickstart "gui/$(id -u)/com.cx.cxmail-needs-you-sync"` or wait one interval.

## Scope and conflicts

- Only unique, visible accounts with the same normalized email on both Macs participate. Each keeps its local account and message IDs. Removing, hiding or disconnecting an account suspends its exchange.
- Sync covers Not important, False positive, Restore, and applying, dismissing or removing alert rules. Suggestions are computed by CXMail from the resulting history. An active rule still requires an explicit choice.
- Decisions carry their history fields and member fingerprints. Matching uses Message-ID, sender, date and subject. Missing Message-ID requires the same IMAP folder, UIDVALIDITY, UID and metadata. Ambiguous or missing local matches stay unbound. The worker retries against the same 21-day inbox window used by Needs You.
- The initial exchange combines both histories. Overlapping decisions count once with the latest kind. Restoring a synced decision wins over a stale copy. A fresh mark has a new ID. Rule revisions advance on observed changes. Equal revisions favor removal, then dismissal, then activation.
- Only feedback tables are mutated in CXMail. Each Mac keeps a private `NeedsYouSync/observed.sqlite3` sidecar with hashed identities, decision IDs, prior rule states and revision numbers. Keep both sidecars when reinstalling. Erasing one can make old decisions reappear. Mail bodies, credentials and unrelated settings never enter the exchange.

## Test or stop

Run `/usr/bin/python3 -B scripts/test_needs_you_sync.py` with a scratch directory in `TMPDIR`. The tests launch a separate Python peer against fictional databases with distinct IDs.

To stop future exchanges on the mini while retaining decisions and sync history, run

```sh
launchctl bootout "gui/$(id -u)/com.cx.cxmail-needs-you-sync"
rm "$HOME/Library/LaunchAgents/com.cx.cxmail-needs-you-sync.plist"
```
