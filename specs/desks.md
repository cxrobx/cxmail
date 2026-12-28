# Desks

An always-on agent for one client or body of work. When one of the desk's people emails, CXMail Remote starts a T3 Code thread in the desk's folder, or continues the one that conversation already has. The agent does what it safely can and leaves options and a draft. The user gets one alert.

Agent Mode (`specs/agent-mode.md`) answers "may a background session look at this message?" for any allowlisted sender. A desk is narrower and goes further: named people, one folder with a job description, a guard that decides what the agent may do, and work that carries on after the reply. They share the mailbox reads, the sender authentication and the risk check. Mail a desk handles never starts Agent Mode.

## What each part does

| Part | Where | Job |
|---|---|---|
| Worker | `remote/desks.py`, its own thread in CXMail Remote | Finds the work, starts and watches threads, sends the alert |
| Settings | `desks.json` beside `cxmail.db` | Which people, folder and commands |
| Job description | the folder's `CLAUDE.md` | What to do. The prompts name three sections: "A new email", "After an email is sent", "The daily check" |
| Guard | a command the desk supplies, also wired as a tool hook in the folder | What the agent may do before the user replies |

## Rules that must hold

1. **Only named people.** An automatic start needs an exact address in `senders`, in the desk's own `account`, in an inbox, less than 24 hours old, not yet answered, with sender authentication `passed` for the From domain and a rated low-risk report. Mail already read still counts: reading it on the Mac first shouldn't cost the help. Notices from a calendar or an auto-responder don't.
2. **Nothing the sender wrote reaches the prompt.** Only the message's coordinates, its `cx-` code and the job id do. The thread's title carries the subject, cut to 90 characters, for the user's list.
3. **No desk without a guard.** `guard` must exit 0 before every start. `guard_seen <thread> <since>` must confirm that every tool call went through the guard: 90 seconds in, at a question, and however the turn ends, including a deleted thread, a T3 that stopped answering and an error in the desk itself. If it can't, the desk is paused and the user is told. The command used is the one the turn started with, so editing or removing `desks.json` doesn't skip it. `desks.py resume <desk>` turns it back on.
4. **The settings are local.** `desks.json` has no API, app screen or MCP tool. A file that others can write to is ignored. Unknown keys are refused.
5. **Never into a waiting thread.** T3 Code takes a message sent to a thread with an open question as the answer. New mail for such a thread waits 30 minutes, then gets a new thread. The thread is looked at just before sending; T3 has no send that refuses a waiting thread, so a question opened in that instant by the user's own turn could still get the message.
6. **At most one start.** A job is written down before the call and its id opens the prompt. After a crash or an unclear answer the thread is looked for by that opening; forks copy it, so they never count. A start that can't be found in 2 minutes is given back as the ordinary alert and never repeated: T3 may still have it. T3 is asked for its thread list first, so a T3 that is down costs a delay, not the start.
7. **Alerts fail open.** The ordinary alert is held up to 10 minutes for the checks and 30 minutes for the work, a little longer while a question is open, and never past the point where the mail is too old for an ordinary alert. Any refusal, error or delay lets it go. An outcome and the alert it owes are saved in one write. If an outcome can't be delivered and the mail has become too old for an ordinary alert, `notify` says it instead. A question that was answered, or whose thread is gone, never rings. Other people's mail never waits on a desk's storage: the journal is in WAL mode, so reading it never waits for the worker.
8. **No backfill.** Switching a desk on, resuming it, or adding a person records the newest message; older mail never starts anything.
9. **Bounded.** One worker at a time across all processes (a file lock held for the whole pass), one job at a time per desk, at most one start per pass, `max_daily_runs` starts in 24 hours counting ones that failed or were run again by hand, and 4 hours of work per turn, not counting time spent waiting for an answer. The limits and the settings are read again in the same transaction that takes the start.
10. **Its own turn only.** The outcome is the desk's run, by run id. T3 shows only the newest run, so once the user has gone on in the thread the desk reports nothing about it, waits for nothing and settles nothing: the ordinary alert goes out if it hasn't yet.
11. **One owner per email.** Agent Mode asks before every automatic run whether a desk has the message or ever worked on it, by the same key Notifications uses, so moving the mail changes nothing. Until desks are up it reads `desks.json` and the journal itself.
12. **The real mailbox only.** Remote starts desks only when it runs on this Mac's own `cxmail.db`, never on a test's.

## Jobs

| Kind | Starts when | Ends with |
|---|---|---|
| `mail` | Mail from one of `senders` passes the checks | One alert: the first line of the agent's last message, with the draft if there is one. If that line starts with "Nothing needed" and no draft was saved, the alert's title says so instead of "Agent ready", and the thread is settled too, unless it was already open: something in it may still wait for the user |
| `sent` | The user's own message appears in Sent, in a conversation the desk has a thread for (`follow_sent`). Skipped if that thread was archived or deleted | Nothing, and the thread is settled, unless the last message starts with "For you:" |
| `daily` | `daily.time` on `daily.weekdays`, before 20:00 that day, if `daily.check` prints `{"run": true, "reasons": [...]}` | As above, in one reused thread |

States: `waiting → launching → running → asked → done`, or `failed` / `skipped`. The journal is `com.cxmail.remote/desks.sqlite`; finished jobs go after 90 days.

## `desks.json`

```json
{"version": 1, "desks": [{
  "id": "kestrel", "name": "Kestrel desk", "enabled": true,
  "account": "<account id>", "senders": ["dana@kestrel.example"],
  "project": "/absolute/path/registered/in/t3", "provider": "claudeAgent", "model": "<model>",
  "guard": ["/usr/bin/python3", "/path/guard.py", "--selftest"],
  "guard_seen": ["/usr/bin/python3", "/path/guard.py", "--seen"],
  "notify": ["/path/notify"],
  "daily": {"time": "08:30", "weekdays": [0, 1, 2, 3, 4], "check": ["/path/check"]},
  "follow_sent": true, "max_daily_runs": 20
}]}
```

Mode `0600`. Changes are picked up within 15 seconds. `notify` is required: it is how a desk says something is wrong. It gets `{"title", "body", "threadId"}` on stdin and also carries `sent` and `daily` results. If a `For you:` stands on its own line, the next line is the message.

## Running it by hand

```sh
python3 remote/desks.py status
python3 remote/desks.py run <desk> <account> <folder> <uid>   # one message, even an old or read one
python3 remote/desks.py resume <desk>                         # after a pause
```

## What it does not do

- It can't stop a thread that is already running. Switching a desk off stops new work; press Stop in T3 Code for the rest.
- It doesn't judge the agent's work. The guard limits actions, and the user reads the result before anything is sent.
- The guard limits an unattended turn. Once the user writes in the thread, that turn has the user's own reach, apart from what the guard always refuses.

Tests: `/usr/bin/python3 remote/test_desks.py`, with a stand-in for the `t3` command. No real T3 server, alert or mailbox.
