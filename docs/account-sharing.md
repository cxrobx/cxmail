# Sharing sign-ins between two Macs

Sign in to a mail account on one Mac and it appears on the other. When a sign-in stops working on one Mac, that Mac asks the other for a copy that works. Off until you pair the Macs and turn it on in Settings on each.

It covers Gmail with its Google Calendar connection, iCloud, and other IMAP accounts that use TLS from the start. Outlook isn't covered. Only the sign-in, server settings and display name travel. Mail, signatures, aliases and rules don't.

## Pair the Macs

Both need the installed, signed CXMail app, the same Google client built in, and at least one account already signed in, because Settings opens only then. The Mac that runs the delivery job needs a working `ssh laptop` with no password prompt.

1. Make a key and put it on both Macs without printing it. It has to be 64 hex characters, as `openssl rand -hex 32` makes.
2. On each Mac, from a logged-in desktop session, run the helper inside the app with the key in `CXMAIL_SHARE_KEY`:

   ```sh
   secret run -k CXMAIL_SHARE_KEY -- /Applications/cxmail.app/Contents/MacOS/cxmail-helper --share-pair
   ```

   It stores the key in the Keychain and prints a six-character check code. Nothing is shared yet.
3. Delete the key from wherever you kept it for step 2. Anything that can read it can open a sealed file.
4. On the Mac that delivers, run `./scripts/install-account-share-courier.sh`.
5. On each Mac, open Settings → Accounts, check that both show the same code, and press Turn on.

The helper refuses to replace a pairing that is in use. Turn sharing off first. If another key arrives after Settings showed a code, Turn on refuses until you've seen the new one.

## Use it

- **New account:** leave "Also add to my other Mac" ticked when you sign in. Untick it for an outreach account. The answer stays with that sign-in, even if you close the screen before Google finishes. If every other account at its domain is hidden, CXMail keeps it here anyway and says so.
- **An account you already have:** press Send beside it in Settings → Accounts. The line under it says how it went on the other Mac, a minute or two later. If that Mac is away for more than two weeks, the line says so, and you press Send again.
- **Signed in again, or connected a calendar:** the other Mac gets it by itself if it has told this one that it has the account. After Send or a repair, it has. Turning sharing off and on forgets that, so press Send once more.
- **A dead sign-in:** nothing to do. The Mac asks within one sync, and again every hour while it stays dead. Hidden accounts are repaired this way too. If neither Mac's sign-in works, sign in on either one.
- **Turn it off:** Settings → Accounts → Turn off deletes this Mac's key and everything still sealed. Accounts already on both Macs stay. Do it on both.

A newly added account syncs every five minutes. Instant new-mail alerts for it start the next time CXMail opens, as with any account you add by hand.

## What it will not do

These are tested one by one in `email/account_share/tests.rs`.

1. Replace a sign-in that works.
2. Save one it hasn't tried, or one that turns out to be for another address. Google says whose a sign-in is. A mail server only says that the login name and password are right, so for iCloud and IMAP those have to be the account's own, and a repair also needs both servers set up the same on the two Macs.
3. Write a sign-in unsealed to a file, a log or the mail database. If the Keychain can't take it, it isn't saved. This is about the password or Google's lasting token. As for any account, CXMail's command-line tools may keep a one-hour access token in their own scrambled file.
4. Act on a file that was altered, sealed with another key, or used before. Messages expire after 14 days.
5. Add a hidden or outreach account to the other Mac, or send its sign-in there unasked. One that is on both can still be repaired.
6. Remove an account from the other Mac because you removed it here, or bring one back by itself. Pressing Send beside it does, from five minutes after the removal: the two Macs' clocks may differ by that much.
7. Treat a network problem, a busy server or a badly built CXMail as a dead sign-in. Dead is a clear refusal, or Google saying the sign-in lacks a permission CXMail needs.
8. Let an agent start a share, open a sealed file or change the pairing. No MCP tool, link or phone request reaches it. An agent that makes CXMail sync can get a dead sign-in noticed sooner, as the next sync would have.

## How it works

The app seals a message with a key only the two Macs hold (ChaCha20-Poly1305, key from HKDF-SHA256) and leaves it in `AccountShare/outbox` in its data folder. `scripts/account_share_courier.py` runs every minute on one Mac and moves files between each outbox and the other Mac's inbox over SSH. It can't open them. The receiving app tries the sign-in with Google or the mail server, checks whose it is, saves it, and sends back a sealed note of the outcome.

Gmail's refresh token travels, never an access token: the receiving Mac gets its own, and that is the test.

A message is marked used only after it was acted on and answered, so one that was cut short is read again. That is harmless: a Mac that gets the same answer twice uses it only while its own sign-in is dead.

## Check or stop the delivery job

```sh
launchctl print "gui/$(id -u)/com.cx.cxmail-account-share"
cat "$HOME/Library/Application Support/com.cxmail.app/AccountShareCourier/status.json"
```

`other_mac` is `off` when the other Mac hasn't turned sharing on. A failed run records only the kind of failure and tries again a minute later. Files stay in the outbox until the other Mac confirms them.

Test it with `/usr/bin/python3 -B scripts/test_account_share_courier.py`. To remove it:

```sh
launchctl bootout "gui/$(id -u)/com.cx.cxmail-account-share"
rm "$HOME/Library/LaunchAgents/com.cx.cxmail-account-share.plist"
```
