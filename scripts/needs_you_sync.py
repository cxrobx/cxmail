#!/usr/bin/env python3
"""Two-way Needs You feedback sync. Run on the mini as its logged-in user."""

import fcntl
import hashlib
import json
import os
from pathlib import Path
import shlex
import signal
import sqlite3
import subprocess
import sys
import time
from contextlib import closing

ROOT = Path.home() / "Library/Application Support/com.cxmail.app"
PRIVATE = "NeedsYouSync"
MARK_FIELDS = "kind,marked_at,sender,sender_name,subject,member_count,alert"
MAIL_FIELDS = "m.message_id,m.from_email,m.date,m.subject,m.folder_name,f.uidvalidity,m.uid"
# Concurrent changes should leave more mail visible. A later explicit choice wins.
PRIORITY = {"active": 0, "dismissed": 1, None: 2}


def digest(*fields):
    return hashlib.sha256(json.dumps(fields, ensure_ascii=False).encode()).hexdigest()


def accounts(db):
    visible = {}
    for aid, email, hidden in db.execute("SELECT id,email,hidden_from_aggregates FROM accounts"):
        if email and email.strip():
            key = digest(email.strip().casefold())
            # Exclude ambiguous addresses even if only one copy is visible.
            visible[key] = None if hidden or key in visible else aid
    return {key: aid for key, aid in visible.items() if aid is not None}


def message_key(mid, sender, date, subject, folder, validity, uid):
    mid = (mid or "").strip().strip("<>").strip()
    guard = ((sender or "").strip().casefold(), date, subject)
    if mid:
        return digest("mid", mid, *guard)
    if validity and uid:
        return digest("imap", folder.casefold(), validity, uid, *guard)
    return None


def database(root):
    path = root / "cxmail.db"
    db = sqlite3.connect(path.as_uri() + "?mode=rw", uri=True, timeout=3)
    db.execute("PRAGMA foreign_keys=ON")
    db.execute("PRAGMA trusted_schema=OFF")
    return db


def ledger(db, root):
    private = root / PRIVATE
    private.mkdir(mode=0o700, exist_ok=True)
    path = private / "observed.sqlite3"
    if not path.exists():
        path.touch(mode=0o600, exist_ok=True)
    db.execute("ATTACH DATABASE ? AS observations", (str(path),))
    db.execute("CREATE TABLE IF NOT EXISTS observations.seen(scope TEXT PRIMARY KEY, data TEXT NOT NULL)")


def observe(db, aid, previous):
    marks = {key: None for key in previous.get("marks", {})}
    for key, *row in db.execute(
        f"SELECT id,{MARK_FIELDS} FROM needs_you_feedback WHERE account_id=?", (aid,)
    ):
        marks[key] = {"row": row, "keys": set(previous.get("marks", {}).get(key) or [])}
    bound = {}
    for key, source, *identity in db.execute(
        f"""SELECT b.feedback_id,m.id,{MAIL_FIELDS}
            FROM needs_you_feedback_members b JOIN messages m ON m.id=b.source_id
            JOIN needs_you_feedback n ON n.id=b.feedback_id
            LEFT JOIN folders f ON f.account_id=m.account_id AND f.name=m.folder_name
            WHERE n.account_id=? AND m.account_id=n.account_id""", (aid,)
    ):
        fingerprint = message_key(*identity)
        bound[source] = (key, fingerprint)
        if fingerprint:
            marks[key]["keys"].add(fingerprint)
    for mark in marks.values():
        if mark:
            mark["keys"] = sorted(mark["keys"])

    # A missing previously observed row means Restore or Remove. Keep that
    # decision across disconnections rather than treating absence as unknown.
    rules = {}
    old = previous.get("rules", {})
    for sender, subject, state in db.execute(
        "SELECT sender,subject,state FROM needs_you_alert_rules WHERE account_id=?", (aid,)
    ):
        key = digest(sender, subject)
        version, before = old.get(key, [0, None])
        rules[key] = [version + (state != before), state, sender, subject]
    for key, (version, before) in old.items():
        if key not in rules:
            rules[key] = [version + (before is not None), None]
    return {"marks": marks, "rules": rules}, bound


def merge(local, peer):
    marks = dict(local["marks"])
    for key, other in peer["marks"].items():
        here = marks.get(key, other)
        if not here or not other:
            marks[key] = None
            continue
        row = here["row"][:]
        row[5] = max(row[5], other["row"][5])
        marks[key] = {"row": row, "keys": sorted(set(here["keys"] + other["keys"]))}

    # Both Macs can mark the same queue item while offline. Collapse overlapping
    # groups once, retaining all explicitly marked members and the latest kind.
    owners = {}
    for key in sorted(marks, key=lambda k: (marks[k]["row"][1] if marks[k] else "", k)):
        if not marks[key]:
            continue
        mark = marks[key]
        members = set(mark["keys"])
        for old in {owners[m] for m in members if m in owners}:
            members.update(marks[old]["keys"])
            marks[old] = None
        mark = {"row": mark["row"][:], "keys": sorted(members)}
        mark["row"][5] = max(mark["row"][5], len(members))
        marks[key] = mark
        for member in members:
            owners[member] = key

    rules = dict(local["rules"])
    for key, rule in peer["rules"].items():
        rules[key] = max(rules.get(key, rule), rule, key=lambda r: (r[0], PRIORITY[r[1]]))
    return {"marks": marks, "rules": rules}, owners


def apply(db, aid, local, bound, merged, owners):
    for key, mark in local["marks"].items():
        if mark and not merged["marks"][key]:
            db.execute("DELETE FROM needs_you_feedback WHERE id=? AND account_id=?", (key, aid))
    for key, mark in merged["marks"].items():
        if not mark:
            continue
        before = local["marks"].get(key)
        if not before:
            db.execute(f"INSERT INTO needs_you_feedback(id,account_id,{MARK_FIELDS}) "
                       "VALUES(?,?,?,?,?,?,?,?,?)", (key, aid, *mark["row"]))
        elif before["row"][5] != mark["row"][5]:
            db.execute("UPDATE needs_you_feedback SET member_count=? WHERE id=? AND account_id=?",
                       (mark["row"][5], key, aid))

    # Only unresolved fingerprints need a local lookup. Never copy source_id,
    # match on subject alone, or mark an ambiguous duplicate. The app's queue
    # only considers the last 21 days of inbox mail.
    missing = set(owners) - {m for key, m in bound.values() if owners.get(m) == key}
    if missing:
        candidates = {}
        for source, *identity in db.execute(
            f"""SELECT m.id,{MAIL_FIELDS} FROM folders f JOIN messages m
                ON m.account_id=f.account_id AND m.folder_name=f.name
                WHERE f.account_id=? AND f.folder_type='inbox'
                AND m.date>=date('now','-22 days') AND datetime(m.date)>=datetime('now','-21 days')""", (aid,)
        ):
            fingerprint = message_key(*identity)
            if fingerprint in missing:
                candidates[fingerprint] = None if fingerprint in candidates else source
        for fingerprint, source in candidates.items():
            if source is not None:
                db.execute("INSERT INTO needs_you_feedback_members(source_id,feedback_id) VALUES(?,?)",
                           (source, owners[fingerprint]))

    for key, rule in merged["rules"].items():
        before = local["rules"].get(key, [0, None])
        if rule[1] == before[1]:
            continue
        if rule[1] is None:
            db.execute("DELETE FROM needs_you_alert_rules WHERE account_id=? AND sender=? AND subject=?",
                       (aid, *before[2:]))
        else:
            if digest(*rule[2:]) != key:
                raise ValueError("Invalid rule scope")
            db.execute("""INSERT INTO needs_you_alert_rules(account_id,sender,subject,state)
                          VALUES(?,?,?,?) ON CONFLICT(account_id,sender,subject)
                          DO UPDATE SET state=excluded.state""", (aid, *rule[2:], rule[1]))


def exchange(root, requested, incoming=None):
    # No network I/O with a transaction open. Re-read local actions under the
    # write lock, including changes made during the SSH round trip.
    with closing(database(root)) as db, db:
        ledger(db, root)
        db.execute("BEGIN IMMEDIATE")
        visible = accounts(db)
        result = {}
        for account in sorted(visible.keys() & set(requested)):
            aid = visible[account]
            scope = digest(account, aid)
            saved = db.execute("SELECT data FROM observations.seen WHERE scope=?", (scope,)).fetchone()
            previous = json.loads(saved[0]) if saved else {}
            local, bound = observe(db, aid, previous)
            state = local
            if incoming is not None:
                state, owners = merge(local, incoming[account])
                apply(db, aid, local, bound, state, owners)
            # Never persist names, message IDs, subject lines or addresses here.
            compact = {"marks": {k: v and v["keys"] for k, v in state["marks"].items()},
                       "rules": {k: v[:2] for k, v in state["rules"].items()}}
            if compact != previous:
                db.execute("INSERT OR REPLACE INTO observations.seen VALUES(?,?)",
                           (scope, json.dumps(compact)))
            result[account] = state
        return result


def send(stream, data):
    stream.write(json.dumps(data, separators=(",", ":")).encode() + b"\n")
    stream.flush()


def receive(stream):
    line = stream.readline()
    if not line:
        raise ConnectionError()
    return json.loads(line)


def peer(root):
    with closing(database(root)) as db:
        send(sys.stdout.buffer, sorted(accounts(db)))
    offered = receive(sys.stdin.buffer)
    send(sys.stdout.buffer, exchange(root, offered, offered))


def sync(root, command):
    # Transport the exact same program on stdin, then exchange JSON lines on
    # that channel. No install on the laptop, shell interpolation of mail,
    # listener, port forwarding, or Keychain access.
    source = Path(__file__).read_bytes()
    loader = f"import sys; exec(compile(sys.stdin.buffer.read({len(source)}), 'needs_you_sync', 'exec'))"
    with subprocess.Popen(command(loader), stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.DEVNULL) as proc:
        try:
            proc.stdin.write(source)
            proc.stdin.flush()
            shared = receive(proc.stdout)
            offered = exchange(root, shared)
            send(proc.stdin, offered)
            answer = receive(proc.stdout)
            if proc.wait(timeout=4) != 0 or not answer or not answer.keys() <= offered.keys():
                raise RuntimeError("Incomplete exchange")
            merged = exchange(root, answer, answer)
            if merged != answer:
                # A local action raced with the exchange. It's preserved and
                # the next poll will carry it back to the laptop.
                raise RuntimeError("Retry after concurrent change")
            return {"accounts": len(merged),
                    "marks": sum(bool(m) for v in merged.values() for m in v["marks"].values()),
                    "rules": sum(bool(r[1]) for v in merged.values() for r in v["rules"].values())}
        finally:
            if proc.poll() is None:
                proc.kill()


def laptop(loader):
    return ["/usr/bin/ssh", "-T", "-oBatchMode=yes", "-oStrictHostKeyChecking=yes",
            "-oConnectTimeout=8", "-oClearAllForwardings=yes", "-oForwardAgent=no",
            "laptop", "/usr/bin/python3 -I -c " + shlex.quote(loader) + " --peer"]


def timeout(*_):
    raise TimeoutError()


def run(root, command):
    folder = root / PRIVATE
    folder.mkdir(mode=0o700, exist_ok=True)
    with (folder / "lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        status = folder / "status.json"
        report = json.loads(status.read_text()) if status.exists() else {}
        report["attempt"] = int(time.time())
        try:
            report.update(sync(root, command))
            report.update(result="ok", last_success=int(time.time()))
        except Exception as error:
            # No SQL values, SSH diagnostics or mail metadata in logs.
            report["result"] = type(error).__name__
        temp = folder / "status.tmp"
        temp.write_text(json.dumps(report) + "\n")
        temp.replace(status)
        return int(report["result"] != "ok")


if __name__ == "__main__":
    os.umask(0o077)
    signal.signal(signal.SIGALRM, timeout)
    signal.alarm(35)
    if sys.argv[1:] == ["--peer"]:
        peer(ROOT)
    elif len(sys.argv) == 1:
        sys.exit(run(ROOT, laptop))
    else:
        sys.exit(2)
