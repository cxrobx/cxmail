import json
from pathlib import Path
import sqlite3
import sys
import tempfile
import unittest
from contextlib import closing

import needs_you_sync as sync


class FeedbackSync(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name)
        self.home = self.base / "laptop"
        self.a = self.base / "mini"
        self.b = self.home / "Library/Application Support/com.cxmail.app"
        rust = (Path(__file__).resolve().parents[1] /
                "src-tauri/crates/cxmail-db/src/db/needs_you/feedback.rs").read_text()
        feedback = rust.split('c.execute_batch(\n        "', 1)[1].split('",', 1)[0]
        for i, root in enumerate([self.a, self.b]):
            root.mkdir(parents=True)
            db = sqlite3.connect(root / "cxmail.db", isolation_level=None)
            self.addCleanup(db.close)
            db.executescript("""
                PRAGMA foreign_keys=ON;
                CREATE TABLE accounts(id TEXT PRIMARY KEY,email TEXT,hidden_from_aggregates INTEGER);
                CREATE TABLE folders(account_id TEXT,name TEXT,folder_type TEXT,uidvalidity INTEGER);
                CREATE TABLE messages(id INTEGER PRIMARY KEY,account_id TEXT,folder_name TEXT,
                                      message_id TEXT,uid INTEGER,from_email TEXT,date TEXT,subject TEXT);
            """ + feedback)
            aid = "A" if i == 0 else "B"
            db.execute("INSERT INTO accounts VALUES(?,?,0)", (aid, "Me@Example.org" if i else "me@example.org"))
            db.execute("INSERT INTO folders VALUES(?,'INBOX','inbox',500)", (aid,))
            db.execute("INSERT INTO accounts VALUES('hidden','hidden@example.org',1)")
            db.execute("INSERT INTO accounts VALUES('only',?,0)", (aid + "@example.org",))
            self.mail(db, aid, 1 + i * 100, 12, "<mail-1>" if i else "mail-1")
            self.mail(db, aid, 2 + i * 100, 13, "mail-2")
            if i:
                self.right = db
            else:
                self.left = db

    def mail(self, db, aid, source, uid, mid):
        db.execute("""INSERT INTO messages VALUES(?,?,'INBOX',?,?,'alerts@example.org',
                      date('now')||'T04:00:00Z','Alert 1')""", (source, aid, mid, uid))

    def mark(self, db, aid, key, *sources, kind="false_positive", minute="01"):
        db.execute("""INSERT INTO needs_you_feedback VALUES (?,?,?,?, 'alerts@example.org',NULL,
                      'Alert 1',?,1)""", (key, aid, kind, "2026-12-02T04:" + minute, max(1, len(sources))))
        db.executemany("INSERT INTO needs_you_feedback_members VALUES (?,?)",
                       [(source, key) for source in sources])

    def rule(self, db, aid, state):
        db.execute("INSERT OR REPLACE INTO needs_you_alert_rules VALUES(?, 'alerts@example.org','Alert 1',?)",
                   (aid, state))

    def command(self, loader):
        return ["/usr/bin/env", "HOME=" + str(self.home), sys.executable, "-I", "-c", loader, "--peer"]

    def round_trip(self):
        return sync.sync(self.a, self.command)

    def members(self, db):
        return db.execute("SELECT * FROM needs_you_feedback_members ORDER BY 1").fetchall()

    def test_both_directions_and_restores(self):
        self.mark(self.left, "A", "m", 1)
        self.mark(self.right, "B", "n", 102)
        self.mark(self.left, "hidden", "hidden")
        self.mark(self.right, "only", "private")
        self.assertEqual(self.round_trip(), {"accounts": 1, "marks": 2, "rules": 0})
        self.assertEqual(self.members(self.left), [(1, "m"), (2, "n")])
        self.assertEqual(self.members(self.right), [(101, "m"), (102, "n")])
        self.assertEqual(self.right.execute("SELECT account_id FROM needs_you_feedback WHERE id='m'").fetchone(), ("B",))
        self.left.execute("DELETE FROM needs_you_feedback WHERE id='n'")
        self.right.execute("DELETE FROM needs_you_feedback WHERE id='m'")
        self.round_trip()
        self.round_trip()
        for db in [self.left, self.right]:
            self.assertEqual(self.members(db), [])
            self.assertEqual(db.execute("SELECT count(*) FROM needs_you_feedback").fetchone(), (1,))
            self.assertEqual(db.execute("PRAGMA foreign_key_check").fetchall(), [])

    def test_late_delivery_group_and_ambiguous_match(self):
        self.right.execute("DELETE FROM messages WHERE id=102")
        self.mark(self.left, "A", "m", 1, 2)
        self.round_trip()
        self.assertEqual(self.members(self.right), [(101, "m")])
        self.mail(self.right, "B", 103, 14, "mail-2")
        self.mail(self.right, "B", 104, 15, "mail-2")
        self.round_trip()
        self.assertEqual(self.members(self.right), [(101, "m")])
        self.right.execute("DELETE FROM messages WHERE id=104")
        self.round_trip()
        self.assertEqual(self.members(self.right), [(101, "m"), (103, "m")])

    def test_no_message_id_requires_uidvalidity_and_metadata(self):
        for db in [self.left, self.right]:
            db.execute("UPDATE messages SET message_id=NULL")
        self.right.execute("UPDATE folders SET uidvalidity=501")
        self.right.execute("UPDATE messages SET subject='Alert 2' WHERE id=102")
        self.mark(self.left, "A", "m", 1, 2)
        self.round_trip()
        self.assertEqual(self.members(self.right), [])
        self.right.execute("UPDATE folders SET uidvalidity=500")
        self.round_trip()
        self.assertEqual(self.members(self.right), [(101, "m")])

    def test_overlapping_decisions_are_one_vote(self):
        self.mark(self.left, "A", "m", 1, 2)
        self.mark(self.right, "B", "n", 101, kind="not_important", minute="02")
        self.assertEqual(self.round_trip()["marks"], 1)
        self.round_trip()
        for db in [self.left, self.right]:
            self.assertEqual(db.execute("SELECT id,kind,member_count FROM needs_you_feedback").fetchall(),
                             [("n", "not_important", 2)])
            self.assertEqual([key for _, key in self.members(db)], ["n", "n"])

    def test_rule_conflict_removal_and_reapply(self):
        self.rule(self.left, "A", "active")
        self.rule(self.right, "B", "dismissed")
        self.round_trip()
        self.assertEqual(self.left.execute("SELECT state FROM needs_you_alert_rules").fetchone(), ("dismissed",))
        self.left.execute("DELETE FROM needs_you_alert_rules")
        self.round_trip()
        self.assertEqual(self.right.execute("SELECT * FROM needs_you_alert_rules").fetchall(), [])
        self.rule(self.right, "B", "active")
        self.round_trip()
        self.assertEqual(self.left.execute("SELECT state FROM needs_you_alert_rules").fetchone(), ("active",))
        self.right.execute("DELETE FROM needs_you_alert_rules")
        self.round_trip()
        self.assertEqual(self.left.execute("SELECT * FROM needs_you_alert_rules").fetchall(), [])

    def test_unavailable_account_is_not_a_restore(self):
        self.mark(self.left, "A", "m", 1)
        self.round_trip()
        self.right.execute("UPDATE accounts SET hidden_from_aggregates=1 WHERE id='B'")
        self.right.execute("DELETE FROM needs_you_feedback")
        with self.assertRaises(RuntimeError):
            self.round_trip()
        self.assertEqual(self.members(self.left), [(1, "m")])
        self.right.execute("UPDATE accounts SET id='new',hidden_from_aggregates=0 WHERE id='B'")
        self.round_trip()
        self.assertEqual(self.right.execute("SELECT account_id FROM needs_you_feedback").fetchall(), [("new",)])

    def test_lost_response_and_concurrent_restore(self):
        self.mark(self.left, "A", "m", 1)
        with closing(sync.database(self.a)) as db:
            offered = sync.exchange(self.a, sync.accounts(db))
        answer = sync.exchange(self.b, offered, offered)
        self.left.execute("DELETE FROM needs_you_feedback")
        sync.exchange(self.a, answer, answer)
        self.round_trip()
        self.assertEqual(self.members(self.right), [])
        self.mark(self.right, "B", "n", 101)
        self.round_trip()
        self.assertEqual(self.members(self.left), [(1, "n")])

    def test_offline_retry_and_metadata_privacy(self):
        self.mark(self.left, "A", "m", 1)
        self.rule(self.left, "A", "dismissed")
        self.assertEqual(sync.run(self.a, lambda _: ["/usr/bin/false"]), 1)
        self.assertEqual(self.members(self.right), [])
        self.assertEqual(sync.run(self.a, self.command), 0)
        private = self.a / sync.PRIVATE
        self.assertEqual(json.loads((private / "status.json").read_text())["result"], "ok")
        for path in private.iterdir():
            data = path.read_bytes()
            for content in [b"Alert 1", b"example.org", b"mail-1"]:
                self.assertNotIn(content, data)

    def test_deployed_peer_command_and_idle_poll(self):
        self.mark(self.left, "A", "m", 1)
        self.mark(self.right, "B", "n", 102)

        def shell_peer(loader):
            # Exercise the quoting SSH's remote login shell receives.
            return ["/usr/bin/env", "HOME=" + str(self.home), "/bin/sh", "-c", sync.laptop(loader)[-1]]

        self.assertEqual(sync.run(self.a, shell_peer), 0)
        self.assertEqual(self.members(self.right), [(101, "m"), (102, "n")])
        self.assertEqual(self.members(self.left), [(1, "m"), (2, "n")])
        versions = [db.execute("PRAGMA data_version").fetchone() for db in (self.left, self.right)]
        self.assertEqual(sync.run(self.a, shell_peer), 0)
        self.assertEqual(versions, [db.execute("PRAGMA data_version").fetchone()
                                    for db in (self.left, self.right)])

    def test_simultaneous_rule_change_favors_removal(self):
        self.rule(self.left, "A", "active")
        self.round_trip()
        self.left.execute("DELETE FROM needs_you_alert_rules")
        self.rule(self.right, "B", "dismissed")
        self.assertEqual(self.round_trip()["rules"], 0)
        self.assertEqual(self.right.execute("SELECT count(*) FROM needs_you_alert_rules").fetchone(), (0,))

    def test_bad_rule_rolls_back_whole_batch(self):
        self.mark(self.left, "A", "m", 1)
        self.rule(self.left, "A", "active")
        with closing(sync.database(self.a)) as db:
            outgoing = sync.exchange(self.a, sync.accounts(db))
        rule = next(iter(next(iter(outgoing.values()))["rules"].values()))
        rule[3] = "wrong scope"
        with self.assertRaises(ValueError):
            sync.exchange(self.b, outgoing, outgoing)
        self.assertEqual(self.members(self.right), [])
        self.assertEqual(self.round_trip()["marks"], 1)


if __name__ == "__main__":
    unittest.main()
