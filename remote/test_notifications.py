import contextlib
import datetime
import json
import os
import sqlite3
import tempfile
import time
import unittest
import uuid
from notifications import Notifications, alert_text, important

class NotificationTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.mailpath = os.path.join(self.tmp.name, 'mail.sqlite')
        c = sqlite3.connect(self.mailpath)
        c.executescript('''CREATE TABLE accounts(id TEXT, email TEXT, is_active INTEGER, hidden_from_aggregates INTEGER);
            INSERT INTO accounts VALUES ('a','work@example.org',1,0), ('b','personal@example.org',1,0);
            CREATE TABLE folders(account_id TEXT,name TEXT,folder_type TEXT,uidvalidity INTEGER);
            INSERT INTO folders VALUES ('a','INBOX','inbox',1);
            INSERT INTO folders VALUES ('b','INBOX','inbox',1);
            CREATE TABLE messages(id INTEGER PRIMARY KEY,account_id TEXT,folder_name TEXT,uid INTEGER,
                message_id TEXT,from_email TEXT,is_read INTEGER,date TEXT,flags TEXT,category TEXT DEFAULT 'updates',
                from_name TEXT DEFAULT 'Jordan', subject TEXT DEFAULT 'Tuesday plan', snippet TEXT DEFAULT 'Can we meet?',
                thread_root_id TEXT);
            CREATE TABLE message_bodies(account_id TEXT,folder_name TEXT,uid INTEGER,plain_text TEXT);
            CREATE TABLE triage_verdicts(account_id TEXT,folder_name TEXT,uid INTEGER,needs_response REAL,
                needs_action REAL,category TEXT,urgency INTEGER,model TEXT,prompt_version TEXT,withheld_reason TEXT);
            CREATE TABLE message_risk(account_id TEXT,message_key TEXT,p_phishing REAL,p_impersonation REAL);
        ''')
        c.commit(); c.close()
        self.calls = []
        self.result = (200, '')
        def sender(*args):
            self.calls.append(args)
            if isinstance(self.result, Exception): raise self.result
            return self.result
        self.worker = Notifications(self.mailbox, os.path.join(self.tmp.name, 'push.sqlite'), sender)
        self.worker.set_account({'account':'a','enabled':True})
        self.device = {'device': str(uuid.uuid4()), 'token': 'ab' * 32, 'environment': 'development', 'enabled': True}
        self.worker.trust({'email':'trusted@example.org','trusted':True})

    def tearDown(self): self.tmp.cleanup()

    @contextlib.contextmanager
    def mailbox(self):
        c = sqlite3.connect(self.mailpath); c.row_factory = sqlite3.Row
        try:
            with c: yield c
        finally: c.close()

    def mail(self, uid=1, sender='trusted@example.org', date=None, account='a', thread=None):
        date = date or datetime.datetime.now(datetime.timezone.utc).isoformat()
        with self.mailbox() as c:
            c.execute('INSERT INTO messages(id,account_id,folder_name,uid,message_id,from_email,is_read,date,flags,thread_root_id) VALUES (?,?,?,?,?,?,?,?,?,?)',
                      (uid, account,'INBOX',uid,'<m{}@example.org>'.format(uid),sender,0,date,'',thread))
            c.execute("INSERT INTO message_bodies VALUES (?,'INBOX',?,'fictional body')", (account, uid))

    def verdict(self, uid=1, category='primary', urgency=1, model='decisions:gpt-6-luna', withheld=None):
        with self.mailbox() as c:
            c.execute('INSERT INTO triage_verdicts VALUES (?,?,?,?,?,?,?,?,?,?)',
                      ('a','INBOX',uid,.2,.01,category,urgency,model,'v2',withheld))

    def test_new_mail_only_and_restart_dedupe(self):
        self.mail(1); self.worker.register(self.device); self.mail(2)
        self.worker.tick(); self.worker.tick()
        other = Notifications(self.mailbox, self.worker.path, self.worker.sender); other.tick()
        self.assertEqual(len(self.calls),1)
        self.assertEqual(self.calls[0][2]['uid'],2)
        self.assertNotIn('trusted@example.org', str(self.calls[0][2]))
        self.assertEqual(self.calls[0][2]['aps']['alert'],
                         {'title':'Jordan','subtitle':'Tuesday plan','body':'Can we meet?'})

    def test_account_scope_precedes_trust_and_inference_and_never_backfills(self):
        self.worker.register(self.device)
        classified = []
        self.worker.classifier = lambda row: classified.append(row['uid']) or {}
        self.mail(1, account='b')
        self.mail(2, account='b', sender='unknown@example.org')
        self.worker.tick()
        self.assertEqual((self.calls, classified), ([], []))
        self.worker.set_account({'account':'b','enabled':True})
        self.mail(3, account='b')
        self.worker.tick()
        self.assertEqual([call[2]['uid'] for call in self.calls], [3])
        self.worker.set_account({'account':'b','enabled':False})
        self.mail(4, account='b')
        self.worker.tick()
        self.assertEqual([call[2]['uid'] for call in self.calls], [3])

    def watch(self, uid, enabled=True, account='b'):
        return self.worker.watch({'account': account, 'folder': 'INBOX', 'uid': uid, 'enabled': enabled})

    def test_watched_thread_notifies_every_later_reply_without_inference(self):
        # Account b has notifications off and nothing is important or trusted.
        self.worker.register(self.device)
        classified = []
        self.worker.classifier = lambda row: classified.append(row['uid']) or {}
        self.mail(1, account='b', sender='unknown@example.org', thread='<root@example.org>')
        self.mail(2, account='b', sender='unknown@example.org', thread='<root@example.org>')
        self.assertEqual(self.watch(1), {'ok': True, 'notify': True})
        self.assertIn(('b', '<root@example.org>'), self.worker.watched())
        self.worker.tick()
        self.assertEqual(self.calls, [], 'replies before Notify Me are never backfilled')
        self.mail(3, account='b', sender='unknown@example.org', thread='<root@example.org>')
        self.mail(4, account='b', sender='unknown@example.org', thread='<other@example.org>')
        self.mail(5, account='b', sender='personal@example.org', thread='<root@example.org>')
        self.worker.tick()
        self.assertEqual([call[2]['uid'] for call in self.calls], [3])
        self.assertEqual(classified, [], 'a watched reply skips inference; other mail stays out of scope')

    def test_single_message_thread_matches_by_message_id(self):
        self.worker.register(self.device)
        self.mail(1, account='b', sender='unknown@example.org')
        self.watch(1)
        self.mail(2, account='b', sender='unknown@example.org', thread='<m1@example.org>')
        self.worker.tick()
        self.assertEqual([call[2]['uid'] for call in self.calls], [2])

    def test_watched_thread_still_blocks_junk_and_phishing_and_stops_when_unwatched(self):
        self.worker.register(self.device)
        self.mail(1, account='b', sender='unknown@example.org', thread='<root@example.org>')
        self.watch(1)
        for uid in (2, 3, 4):
            self.mail(uid, account='b', sender='unknown@example.org', thread='<root@example.org>')
        with self.mailbox() as c:
            c.execute("UPDATE messages SET flags='$Junk' WHERE uid=2")
            c.execute("INSERT INTO message_risk VALUES ('b','m3@example.org',.9,0)")
            c.execute("INSERT INTO triage_verdicts VALUES ('b','INBOX',4,0,0,'junk',0,'decisions:gpt-6-luna','v2',NULL)")
        self.worker.tick()
        self.assertEqual(self.calls, [])
        self.assertEqual(self.watch(1, enabled=False), {'ok': True, 'notify': False})
        self.mail(5, account='b', sender='unknown@example.org', thread='<root@example.org>')
        self.worker.tick()
        self.assertEqual(self.calls, [])

    def test_watch_rejects_bad_input_and_unknown_mail(self):
        for bad in ({}, {'account': 'b', 'folder': 'INBOX', 'uid': '1', 'enabled': True},
                    {'account': 'b', 'folder': 'INBOX', 'uid': 1, 'enabled': 'yes'}):
            with self.assertRaises(ValueError): self.worker.watch(bad)
        with self.assertRaises(ValueError): self.watch(99)

    def test_account_disabled_during_inference_prevents_delivery(self):
        self.worker.register(self.device)
        self.mail(sender='unknown@example.org')
        def classify(_):
            self.worker.set_account({'account':'a','enabled':False})
            return {'model':'decisions:gpt-6-luna','category':'primary',
                    'needs_response':1,'needs_action':0,'urgency':3}
        self.worker.classifier = classify
        self.worker.tick()
        self.assertEqual(self.calls, [])

    def test_smart_waits_for_verdict(self):
        self.worker.register(self.device); self.mail(sender='other@example.org')
        self.worker.tick(); self.assertEqual(self.calls,[])
        self.verdict(); self.worker.tick(); self.assertEqual(len(self.calls),1)

    def test_junk_read_hidden_old_withheld_risky_are_suppressed(self):
        self.worker.register(self.device)
        for i in range(1,8): self.mail(i)
        self.verdict(1,category='junk'); self.verdict(2,withheld='privacy')
        with self.mailbox() as c: c.execute("UPDATE messages SET from_email='other@example.org' WHERE uid=2")
        with self.mailbox() as c:
            c.execute('UPDATE messages SET is_read=1 WHERE uid=3')
            c.execute("UPDATE messages SET date='2000-01-01' WHERE uid=4")
            c.execute("UPDATE messages SET flags='$Junk' WHERE uid=5")
            c.execute("INSERT INTO message_risk VALUES ('a','m6@example.org',.9,.01)")
        self.worker.tick(); self.assertEqual([r[2]['uid'] for r in self.calls],[7])
        self.calls.clear()
        self.mail(8)
        with self.mailbox() as c: c.execute('UPDATE accounts SET hidden_from_aggregates=1')
        self.worker.tick(); self.assertEqual(self.calls,[])

    def test_promotions_and_chat_model_do_not_trigger(self):
        self.worker.register(self.device)
        self.mail(1,'other@example.org'); self.verdict(1,category='promotions')
        self.mail(2,'other@example.org'); self.verdict(2,model='gpt-6-luna')
        self.worker.tick(); self.assertEqual(self.calls,[])
        self.mail(3,'other@example.org'); self.verdict(3,category='updates',urgency=4)
        self.worker.tick(); self.assertEqual(len(self.calls),1)

    def test_ambiguous_failure_is_not_retried(self):
        self.worker.register(self.device); self.mail(); self.result = OSError('timeout')
        self.worker.tick(); self.worker.tick(); self.assertEqual(len(self.calls),1)

    def test_definite_transient_failure_retries(self):
        self.worker.register(self.device); self.mail(); self.result = (503,'ServiceUnavailable')
        self.worker.tick(); self.worker.tick(); self.assertEqual(len(self.calls),1)
        with self.worker.connect() as c: c.execute('UPDATE deliveries SET retry_at=0')
        self.result = (200,''); self.worker.tick(); self.worker.tick(); self.assertEqual(len(self.calls),2)

    def test_dead_token_disabled_and_rotation_keeps_watermark(self):
        self.worker.register(self.device); self.mail(); self.result=(410,'Unregistered'); self.worker.tick()
        self.mail(2); self.worker.tick(); self.assertEqual(len(self.calls),1)
        self.worker.register(dict(self.device,token='cd'*32)); self.mail(3)
        self.result=(200,''); self.worker.tick(); self.assertEqual(self.calls[-1][2]['uid'],3)

    def test_disabled_and_reenabled_no_backfill(self):
        self.worker.register(self.device); self.mail()
        self.worker.register(dict(self.device, enabled=False)); self.worker.tick(); self.assertEqual(self.calls,[])
        self.worker.register(self.device); self.worker.tick(); self.assertEqual(self.calls,[])
        self.mail(2); self.worker.tick(); self.assertEqual(len(self.calls),1)

    def test_on_demand_classification_cached_and_budgeted(self):
        calls=[]
        def classify(r):
            calls.append(r['uid'])
            return dict(needs_response=.2, needs_action=.01, category='primary',urgency=1,model='decisions:gpt-6-luna')
        self.worker.classifier=classify
        self.worker.register(self.device)
        self.mail(sender='other@example.org')
        self.worker.tick(); self.worker.tick()
        self.assertEqual(calls,[1]); self.assertEqual(len(self.calls),1)
        self.worker.register(dict(self.device,token='cd'*32)); self.worker.tick()
        self.assertEqual(len(self.calls),1)

    def test_missing_body_pending_and_provider_failure_not_rebilled(self):
        calls=[]
        def classify(r):
            calls.append(r['uid'])
            return {'pending': True}
        self.worker.classifier=classify; self.worker.register(self.device)
        self.mail(sender='other@example.org'); self.worker.tick(); self.worker.tick()
        self.assertEqual(calls,[1,1]); self.assertEqual(len(self.calls),0)
        def failed(r):
            calls.append(r['uid']); raise ValueError('provider')
        self.worker.classifier=failed; self.worker.tick(); self.worker.tick()
        self.assertEqual(calls,[1,1,1])

    def test_disable_during_inference_prevents_delivery(self):
        def classify(r):
            self.worker.disable(self.device)
            return dict(needs_response=.5, needs_action=0, category='primary',urgency=3,model='decisions:gpt-6-luna')
        self.worker.classifier=classify; self.worker.register(self.device)
        self.mail(sender='other@example.org'); self.worker.tick(); self.assertEqual(self.calls,[])

    def test_cached_negative_is_not_reclassified(self):
        calls=[]
        self.worker.classifier=lambda r:calls.append(r)
        self.worker.register(self.device)
        self.mail(sender='other@example.org'); self.verdict(category='promotions')
        self.worker.tick(); self.assertEqual(calls,[]); self.assertEqual(self.calls,[])

    def test_daily_cap_survives_restart(self):
        calls=[]
        self.worker.classifier=lambda r:calls.append(r)
        self.worker.register(self.device); self.mail(sender='other@example.org')
        import time
        with self.worker.connect() as c:
            c.executemany('INSERT INTO verdicts VALUES (?,NULL,?)', [('key'+str(i),time.time()) for i in range(400)])
        self.worker.tick(); self.assertEqual(calls,[])

    def test_read_during_inference_prevents_push(self):
        def classify(r):
            with self.mailbox() as c: c.execute('UPDATE messages SET is_read=1')
            return dict(needs_response=.5,needs_action=0,category='primary',urgency=3,model='decisions:gpt-6-luna')
        self.worker.classifier=classify; self.worker.register(self.device)
        self.mail(sender='other@example.org'); self.worker.tick(); self.assertEqual(self.calls,[])

    def test_explicit_trust_not_blocked_by_inference_privacy_withholding(self):
        calls=[]
        self.worker.classifier=lambda r:calls.append(r)
        self.worker.register(self.device); self.mail(); self.verdict(withheld='financial sender')
        self.worker.tick()
        self.assertEqual(calls,[]); self.assertEqual(len(self.calls),1)

    def test_invalid_registration_and_trust(self):
        for field,value in [('device','oops'),('token','bad'),('environment','evil.example'),('enabled',1)]:
            with self.assertRaises(ValueError): self.worker.register(dict(self.device,**{field:value}))
        for email in ['Name <a@example.org>','*@example.org','a@example.org\n']:
            # wildcard is not a sender address
            with self.assertRaises(ValueError): self.worker.trust({'email':email,'trusted':True})
        with self.assertRaises(ValueError): self.worker.trust({'email':'a@example.org','trusted':'yes'})

    def add_campaign_tables(self):
        with self.mailbox() as c:
            c.executescript('''
                CREATE TABLE IF NOT EXISTS campaigns(
                    id TEXT PRIMARY KEY, name TEXT NOT NULL, account_id TEXT NOT NULL,
                    status TEXT NOT NULL DEFAULT 'sending', pause_reason TEXT);
                CREATE TABLE IF NOT EXISTS campaign_events(
                    id INTEGER PRIMARY KEY AUTOINCREMENT, campaign_id TEXT NOT NULL,
                    event_type TEXT NOT NULL, actor TEXT NOT NULL DEFAULT 'runner',
                    detail_json TEXT NOT NULL DEFAULT '{}',
                    created_at TEXT NOT NULL DEFAULT (datetime('now')));
            ''')

    def add_campaign(self, cid='c1', name='Q2 Outreach', account='b'):
        with self.mailbox() as c:
            c.execute('INSERT OR REPLACE INTO campaigns(id,name,account_id) VALUES (?,?,?)', (cid, name, account))

    def add_campaign_event(self, cid='c1', event_type='recipient_replied', detail=None, created_at=None):
        payload = json.dumps(detail or {})
        with self.mailbox() as c:
            if created_at is None:
                cur = c.execute('INSERT INTO campaign_events(campaign_id,event_type,detail_json) VALUES (?,?,?)',
                                (cid, event_type, payload))
            else:
                cur = c.execute('INSERT INTO campaign_events(campaign_id,event_type,detail_json,created_at) VALUES (?,?,?,?)',
                                (cid, event_type, payload, created_at))
            return cur.lastrowid

    def test_campaign_reply_first_run_sets_watermark_no_backfill(self):
        self.add_campaign_tables()
        self.add_campaign('c1', 'Spring Launch', account='b')
        self.worker.register(self.device)
        # Pre-existing reply event before first tick must never backfill.
        self.mail(1, account='b', sender='lead@example.org', thread='<camp-old@example.org>')
        ev1 = self.add_campaign_event('c1', 'recipient_replied',
            {'email': 'lead@example.org', 'account_id': 'b', 'folder': 'INBOX', 'uid': 1, 'thread_root_id': '<camp-old@example.org>'})
        self.worker.tick()
        self.assertEqual(self.calls, [])
        self.assertEqual(self.worker.watched(), set())
        with self.worker.connect() as c:
            wm = c.execute('SELECT last_event_id FROM campaign_reply_state WHERE id=1').fetchone()['last_event_id']
        self.assertEqual(wm, ev1)

    def test_campaign_reply_alerts_with_subtitle_and_watches_thread(self):
        self.add_campaign_tables()
        self.add_campaign('c1', 'Spring Launch', account='b')
        self.worker.register(self.device)
        classified = []
        self.worker.classifier = lambda row: classified.append(row['uid']) or {}
        # Initialize watermark at 0.
        self.worker.tick()
        # Non-reply event should not trigger anything.
        self.add_campaign_event('c1', 'step_sent', {'email': 'lead@example.org'})
        self.worker.tick()
        self.assertEqual(self.calls, [])

        # New campaign reply arrives on account b (notifications off, untrusted sender).
        self.mail(1, account='b', sender='lead@example.org', thread='<camp1@example.org>')
        self.add_campaign_event('c1', 'recipient_replied',
            {'email': 'lead@example.org', 'account_id': 'b', 'folder': 'INBOX', 'uid': 1, 'thread_root_id': '<camp1@example.org>'})
        self.worker.tick()
        self.assertEqual([call[2]['uid'] for call in self.calls], [1])
        self.assertEqual(self.calls[0][2]['aps']['alert']['subtitle'], 'Campaign reply \u00b7 Spring Launch: Tuesday plan')
        self.assertEqual(classified, [], 'campaign reply watch skips inference')

        # Later reply in the same thread alerts too, with the campaign subtitle.
        self.mail(2, account='b', sender='lead@example.org', thread='<camp1@example.org>')
        # Own message in the same thread must NOT alert.
        self.mail(3, account='b', sender='personal@example.org', thread='<camp1@example.org>')
        # Unrelated thread on account b must NOT alert.
        self.mail(4, account='b', sender='lead@example.org', thread='<other@example.org>')
        self.worker.tick()
        self.assertEqual([call[2]['uid'] for call in self.calls], [1, 2])
        self.assertEqual(self.calls[1][2]['aps']['alert']['subtitle'], 'Campaign reply \u00b7 Spring Launch: Tuesday plan')

    def test_campaign_reply_alerts_from_hidden_outreach_mailbox_only(self):
        # Real outreach senders are hidden from the combined inbox.
        self.add_campaign_tables()
        self.add_campaign('c1', 'Spring Launch', account='b')
        self.worker.register(self.device)
        self.worker.set_account({'account': 'b', 'enabled': True})
        with self.mailbox() as c:
            c.execute("UPDATE accounts SET hidden_from_aggregates=1 WHERE id='b'")
        self.worker.tick()
        self.mail(1, account='b', sender='lead@example.org', thread='<camp1@example.org>')
        self.add_campaign_event('c1', 'recipient_replied',
            {'email': 'lead@example.org', 'account_id': 'b', 'folder': 'INBOX', 'uid': 1, 'thread_root_id': '<camp1@example.org>'})
        # Warm-up mail there stays silent, even from a trusted sender.
        self.mail(2, account='b', thread='<warmup@example.org>')
        self.worker.tick()
        self.assertEqual([call[2]['uid'] for call in self.calls], [1])
        self.assertEqual(self.calls[0][2]['aps']['alert']['subtitle'], 'Campaign reply \u00b7 Spring Launch: Tuesday plan')
        # Later replies in the thread alert until the user turns Notify Me off.
        self.mail(3, account='b', sender='lead@example.org', thread='<camp1@example.org>')
        self.worker.tick()
        self.assertEqual([call[2]['uid'] for call in self.calls], [1, 3])
        self.watch(1, enabled=False)
        self.mail(4, account='b', sender='lead@example.org', thread='<camp1@example.org>')
        self.worker.tick()
        self.assertEqual([call[2]['uid'] for call in self.calls], [1, 3])

    def test_campaign_reply_read_and_junk_do_not_alert(self):
        self.add_campaign_tables()
        self.add_campaign('c1', 'Spring Launch', account='b')
        self.worker.register(self.device)
        self.worker.tick()
        self.mail(1, account='b', sender='lead@example.org', thread='<camp-read@example.org>')
        with self.mailbox() as c:
            c.execute('UPDATE messages SET is_read=1 WHERE uid=1')
        self.add_campaign_event('c1', 'recipient_replied',
            {'email': 'lead@example.org', 'account_id': 'b', 'folder': 'INBOX', 'uid': 1})
        self.worker.tick()
        self.assertEqual(self.calls, [], 'read reply must not alert')
        # A later unread junk reply in the same watched thread still stays blocked.
        self.mail(2, account='b', sender='lead@example.org', thread='<camp-read@example.org>')
        with self.mailbox() as c:
            c.execute("UPDATE messages SET flags='$Junk' WHERE uid=2")
        self.worker.tick()
        self.assertEqual(self.calls, [])

    def test_campaign_reply_retries_unsynced_message_and_abandons_stale_event(self):
        self.add_campaign_tables()
        self.add_campaign('c1', 'Spring Launch', account='b')
        self.worker.register(self.device)
        self.worker.tick()
        # Event logged before message row is synced in messages table.
        ev1 = self.add_campaign_event('c1', 'recipient_replied',
            {'email': 'lead@example.org', 'account_id': 'b', 'folder': 'INBOX', 'uid': 10})
        self.worker.tick()
        self.assertEqual(self.calls, [])
        with self.worker.connect() as c:
            wm = c.execute('SELECT last_event_id FROM campaign_reply_state WHERE id=1').fetchone()['last_event_id']
        self.assertEqual(wm, 0, 'watermark must not advance past unsynced message')

        # Now the message syncs; next tick imports and alerts.
        self.mail(10, account='b', sender='lead@example.org', thread='<synced@example.org>')
        self.worker.tick()
        self.assertEqual([call[2]['uid'] for call in self.calls], [10])
        with self.worker.connect() as c:
            wm = c.execute('SELECT last_event_id FROM campaign_reply_state WHERE id=1').fetchone()['last_event_id']
        self.assertEqual(wm, ev1)

        # An event older than 1 day with a permanently missing message is abandoned so later events proceed.
        stale_ts = (datetime.datetime.now(datetime.timezone.utc) - datetime.timedelta(days=2)).strftime('%Y-%m-%d %H:%M:%S')
        self.add_campaign_event('c1', 'recipient_replied',
            {'email': 'ghost@example.org', 'account_id': 'b', 'folder': 'INBOX', 'uid': 999}, created_at=stale_ts)
        self.mail(11, account='b', sender='lead2@example.org', thread='<after-stale@example.org>')
        ev3 = self.add_campaign_event('c1', 'recipient_replied',
            {'email': 'lead2@example.org', 'account_id': 'b', 'folder': 'INBOX', 'uid': 11})
        self.worker.tick()
        self.assertEqual([call[2]['uid'] for call in self.calls], [10, 11])
        with self.worker.connect() as c:
            wm = c.execute('SELECT last_event_id FROM campaign_reply_state WHERE id=1').fetchone()['last_event_id']
        self.assertEqual(wm, ev3)

    CID = 'cmp_' + 'a' * 32

    def pause_campaign(self, cid=CID, reason='approval_expired', actor='runner'):
        # The same two writes as cxmail-db `pause_in_tx`.
        with self.mailbox() as c:
            c.execute("UPDATE campaigns SET status='paused', pause_reason=? WHERE id=?", (reason, cid))
            c.execute('INSERT INTO campaign_events(campaign_id,event_type,actor,detail_json) VALUES (?,?,?,?)',
                      (cid, 'campaign_paused', actor, json.dumps({'reason': reason})))

    def approve_campaign(self, cid=CID):
        with self.mailbox() as c:
            c.execute("UPDATE campaigns SET status='sending', pause_reason=NULL WHERE id=?", (cid,))

    def campaign_worker(self, **device):
        self.add_campaign_tables()
        self.add_campaign(self.CID, 'Spring Launch')
        self.worker.register(dict(self.device, **device))

    def retry_now(self):
        with self.worker.connect() as c:
            c.execute('UPDATE deliveries SET retry_at=0')

    def test_expired_approval_alerts_once_across_ticks_and_restart(self):
        self.campaign_worker()
        self.pause_campaign()
        self.worker.tick()
        self.assertEqual(self.calls, [], 'a pause from before the first run is never alerted')
        self.approve_campaign(); self.pause_campaign()
        self.worker.tick(); self.worker.tick()
        Notifications(self.mailbox, self.worker.path, self.worker.sender).tick()
        self.assertEqual(len(self.calls), 1)
        _, collapse, payload = self.calls[0]
        self.assertLessEqual(len(collapse), 64)
        self.assertEqual(payload, {
            'aps': {'alert': {'title': 'Campaign approval expired',
                              'body': '\u201cSpring Launch\u201d is paused. Tap to approve it again.'},
                    'sound': 'default', 'thread-id': 'cxmail-campaigns'},
            'campaign_id': self.CID})
        # Approved again, then expired again: a new expiry, a new alert.
        self.approve_campaign(); self.worker.tick(); self.pause_campaign(); self.worker.tick()
        self.assertEqual(len(self.calls), 2)
        self.assertNotEqual(self.calls[1][1], collapse)

    def test_each_campaign_expiring_together_gets_its_own_alert(self):
        self.campaign_worker()
        ids = ['cmp_' + str(n) * 32 for n in range(6)]
        for n, cid in enumerate(ids): self.add_campaign(cid, 'Wave {}'.format(n))
        self.worker.tick()
        for cid in ids: self.pause_campaign(cid)
        self.worker.tick(); self.worker.tick()
        self.assertEqual([call[2]['campaign_id'] for call in self.calls], ids)

    def test_pauses_by_a_person_an_agent_or_a_stop_rule_never_alert(self):
        self.campaign_worker(); self.worker.tick()
        for actor, reason in [('mcp', 'Chris asked to pause'), ('remote', 'remote_pause'), ('desktop', 'manual'),
                              ('mcp', 'approval_expired'), ('runner', 'bounce_threshold'),
                              ('runner', 'sender_disabled')]:
            self.pause_campaign(actor=actor, reason=reason)
            self.worker.tick()
        self.assertEqual(self.calls, [])
        self.pause_campaign(reason='fingerprint_mismatch'); self.worker.tick()
        self.assertEqual(self.calls[0][2]['aps']['alert']['title'], 'Campaign changed after approval')

    def test_campaign_alert_respects_notification_opt_out_and_reapproval(self):
        self.campaign_worker(enabled=False); self.worker.tick()
        self.pause_campaign(); self.worker.tick()
        self.assertEqual(self.calls, [], 'notifications are off on this phone')
        self.approve_campaign(); self.worker.tick()
        self.worker.register(self.device); self.worker.tick()
        self.assertEqual(self.calls, [], 'already approved again')

    def test_campaign_alert_survives_an_outage_but_not_a_day(self):
        self.campaign_worker(); self.worker.tick()
        self.result = ValueError('offline')
        self.pause_campaign(); self.worker.tick(); self.worker.tick()
        self.assertEqual(len(self.calls), 1, 'backs off')
        for result in [(503, ''), (429, '')]:
            self.result = result; self.retry_now(); self.worker.tick()
        self.result = (200, ''); self.retry_now(); self.worker.tick()
        self.retry_now(); self.worker.tick()
        self.assertEqual(len(self.calls), 4)
        self.assertEqual(len({call[1] for call in self.calls}), 1, 'one collapse ID replaces any earlier copy')
        self.approve_campaign(); self.pause_campaign()
        self.result = ValueError('offline'); self.worker.tick()
        with self.worker.connect() as c:
            c.execute('UPDATE campaign_pause_alerts SET created=created-86401')
        self.result = (200, ''); self.retry_now(); self.worker.tick()
        self.assertEqual(len(self.calls), 5)

    def test_campaign_alert_waits_for_a_new_token(self):
        self.campaign_worker(); self.worker.tick()
        self.result = (410, 'Unregistered')
        self.pause_campaign(); self.worker.tick()
        self.result = (200, ''); self.retry_now(); self.worker.tick()
        self.assertEqual(len(self.calls), 1, 'the dead token is not used again')
        self.worker.register(dict(self.device, token='cd' * 32)); self.worker.tick()
        self.assertEqual(self.calls[-1][0]['token'], 'cd' * 32)

    def test_campaign_alert_failure_never_blocks_mail(self):
        self.campaign_worker(); self.worker.tick()
        with self.worker.connect() as c: c.execute('DROP TABLE campaign_pause_state')
        self.pause_campaign(); self.mail(1); self.worker.tick()
        self.assertEqual([call[2].get('uid') for call in self.calls], [1])

    def test_missing_campaign_tables_do_not_crash_tick(self):
        # Default fixture has no campaign tables; tick must succeed silently.
        self.worker.register(self.device)
        self.mail(1)
        self.worker.tick()
        self.assertEqual([call[2]['uid'] for call in self.calls], [1])
        with self.worker.connect() as c:
            self.assertIsNone(c.execute('SELECT last_event_id FROM campaign_reply_state WHERE id=1').fetchone())

    def test_campaign_watch_30_day_expiry_preserves_user_notify_me_watches(self):
        self.add_campaign_tables()
        self.add_campaign('c1', 'Spring Launch', account='b')
        self.worker.register(self.device)
        self.worker.tick()

        # 1) Standalone user Notify Me watch on thread <user-only@example.org>.
        self.mail(1, account='b', sender='friend@example.org', thread='<user-only@example.org>')
        self.watch(1)
        # 2) User Notify Me watch on thread <both@example.org> BEFORE campaign reply arrives.
        self.mail(2, account='b', sender='lead@example.org', thread='<both@example.org>')
        self.watch(2)
        self.mail(3, account='b', sender='lead@example.org', thread='<both@example.org>')
        self.add_campaign_event('c1', 'recipient_replied',
            {'email': 'lead@example.org', 'account_id': 'b', 'folder': 'INBOX', 'uid': 3})
        # 3) Pure campaign-created watch on thread <camp-only@example.org>.
        self.mail(4, account='b', sender='lead2@example.org', thread='<camp-only@example.org>')
        self.add_campaign_event('c1', 'recipient_replied',
            {'email': 'lead2@example.org', 'account_id': 'b', 'folder': 'INBOX', 'uid': 4})
        self.worker.tick()
        self.assertEqual([call[2]['uid'] for call in self.calls], [4, 3])
        self.assertEqual(self.worker.watched(), {
            ('b', '<user-only@example.org>'),
            ('b', '<both@example.org>'),
            ('b', '<camp-only@example.org>'),
        })

        # Age all campaign_threads and watched_threads past 30 days.
        old = time.time() - 31 * 86400
        with self.worker.connect() as c:
            c.execute('UPDATE campaign_threads SET created=?', (old,))
            c.execute('UPDATE watched_threads SET created=?', (old,))
        self.calls.clear()
        self.mail(5, account='b', sender='lead2@example.org', thread='<camp-only@example.org>')
        self.mail(6, account='b', sender='lead@example.org', thread='<both@example.org>')
        self.mail(7, account='b', sender='friend@example.org', thread='<user-only@example.org>')
        self.worker.tick()

        # Only campaign-created watch was removed; both user watches remain active.
        self.assertEqual(self.worker.watched(), {
            ('b', '<user-only@example.org>'),
            ('b', '<both@example.org>'),
        })
        self.assertEqual(sorted(call[2]['uid'] for call in self.calls), [6, 7])
        # Campaign metadata expired too, so <both@example.org> reverts to plain subject subtitle.
        by_uid = {call[2]['uid']: call[2]['aps']['alert']['subtitle'] for call in self.calls}
        self.assertEqual(by_uid[6], 'Tuesday plan')

    def test_campaign_alert_text_respects_byte_budget_and_no_dashes(self):
        row = {'from_name': 'Alex', 'from_email': 'alex@example.org',
               'subject': 'Re: ' + ('\u2603' * 150), 'snippet': 'Sounds good'}
        alert = alert_text(row, 'Q2 Launch')
        self.assertTrue(alert['subtitle'].startswith('Campaign reply \u00b7 Q2 Launch: Re: '))
        self.assertLessEqual(len(alert['subtitle'].encode('utf-8')), 320)
        self.assertNotIn('\u2014', alert['subtitle'])
        self.assertNotIn('\u2013', alert['subtitle'])

if __name__ == '__main__': unittest.main()
