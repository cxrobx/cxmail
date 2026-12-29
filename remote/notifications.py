"""Durable native push outbox. Mailbox connections remain read-only.

The existing, privacy-gated Decisions triage pass owns inference. This consumer
never sends mail to another model or treats image permission as notification trust.
"""
import hashlib
import json
import math
import os
import re
import sqlite3
import subprocess
import threading
import time
import uuid
from contextlib import contextmanager

import address_groups

STATE = os.path.expanduser('~/Library/Application Support/com.cxmail.remote')
# Agent Mode outcome pushes: bounded per device, then the ordinary push.
AGENT_ATTEMPTS = 5
# An attempt recorded before the APNs call and never resolved (a crash) is
# retried after this lease. The collapse id is stable per message, so a resend
# replaces the first copy on the phone rather than adding one.
AGENT_LEASE = 120
# An outcome push not confirmed sent by then gives the device its ordinary
# push back, whether or not Agent Mode is still running to release it (the
# outcome retry window is one hour; this adds margin).
AGENT_RESERVATION_TTL = 2 * 3600
APNS_COLLAPSE_MAX = 64
# The runner paused a campaign that only a person can restart. Keep trying to
# deliver for a day: one missed alert leaves the rest of the campaign unsent.
CAMPAIGN_ALERT_TTL = 86400
# How long mail to one of your other addresses waits for its headers, which can
# land after the message row does. Not for a phishing check: that runs when
# something opens the email, so most mail would wait out the whole hold.
ADDRESS_HOLD = 300
CAMPAIGN_PAUSE_ALERTS = {
    'approval_expired': ('Campaign approval expired',
                         '\u201c{}\u201d is paused. Tap to approve it again.'),
    'fingerprint_mismatch': ('Campaign changed after approval',
                             '\u201c{}\u201d is paused. Tap to review and approve it again.'),
}


def campaign_pause_payload(campaign_id, name, reason):
    title, body = CAMPAIGN_PAUSE_ALERTS[reason]
    name = ' '.join((name or '').split()).encode('utf-8')[:240].decode('utf-8', errors='ignore')
    return {'aps': {'alert': {'title': title, 'body': body.format(name or 'Untitled campaign')},
                    'sound': 'default', 'thread-id': 'cxmail-campaigns'},
            'campaign_id': campaign_id}


def agent_collapse_id(message_key):
    """APNs `apns-collapse-id` for a message's Agent Mode outcome (<= 64 bytes)."""
    return 'am-' + hashlib.sha256(('agent:' + message_key).encode()).hexdigest()[:40]
# The desktop's conversation key (cxmail-db get_thread_uids_in_folder), so a
# watched thread matches the same replies the desktop groups together.
THREAD_KEY = "COALESCE(m.thread_root_id, m.message_id, 'uid:' || m.folder_name || ':' || m.uid)"


def thread_key(row):
    for column in ('thread_root_id', 'message_id'):
        if row[column] is not None:
            return row[column]
    return 'uid:{}:{}'.format(row['folder_name'], row['uid'])


def hard_excluded(row):
    # Exclusions no preference can override: junk, read, likely phishing/impersonation.
    return bool(row['is_read'] or row['category'] == 'junk'
                or '$junk' in (row['flags'] or '').lower()
                or (row['p_phishing'] or 0) >= .5 or (row['p_impersonation'] or 0) >= .5)


def alert_text(row, campaign_name=None, address=None):
    def preview(value, limit):
        # Single-line plain text, with a byte budget for APNs and Unicode intact.
        line = ' '.join((value or '').split())
        return line.encode('utf-8')[:limit].decode('utf-8', errors='ignore')

    subject = preview(row['subject'], 320) or '(No subject)'
    if campaign_name is not None:
        name = ' '.join(campaign_name.split())
        prefix = 'Campaign reply \u00b7 {}: '.format(name) if name else 'Campaign reply: '
        subtitle = preview(prefix + subject, 320)
    elif address:
        # Which of your addresses they wrote to comes first, so it survives truncation.
        subtitle = preview('{} \u00b7 {}'.format(address, subject), 320)
    else:
        subtitle = subject
    return {
        'title': preview(row['from_name'], 160) or preview(row['from_email'], 160) or 'CXMail',
        'subtitle': subtitle,
        'body': preview(row['snippet'], 480),
    }


def important(row, trusted):
    # Trust is an explicit exact-address preference, never a display-name match.
    if hard_excluded(row):
        return False
    if (row['from_email'] or '').strip().lower() in trusted:
        return True
    if row['withheld_reason']:
        return False
    if row['model'] != 'decisions:gpt-6-luna' or row['prompt_version'] != 'v2':
        return False
    values = [row['needs_response'], row['needs_action'], row['urgency']]
    if any(not isinstance(v, (int, float)) or not math.isfinite(v) for v in values):
        return False
    # Start conservatively: material deadline OR a primary message needing us.
    return (row['urgency'] >= 3 or (row['category'] == 'primary' and
            (row['needs_response'] >= .1 or row['needs_action'] >= .7)))


class Notifications:
    def __init__(self, mailbox, path=None, sender=None, classifier=None, agent_mode=None):
        self.mailbox = mailbox
        self.path = path or os.path.join(STATE, 'notifications.sqlite')
        self.sender = sender or self.send
        self.classifier = classifier
        self.agent_mode = agent_mode
        self.desks = None
        self.lock = threading.RLock()
        os.makedirs(os.path.dirname(self.path), mode=0o700, exist_ok=True)
        with self.connect() as c:
            c.executescript('''
                CREATE TABLE IF NOT EXISTS devices (
                    id TEXT PRIMARY KEY, token TEXT NOT NULL, environment TEXT NOT NULL,
                    enabled INTEGER NOT NULL, start_id INTEGER NOT NULL, updated REAL NOT NULL);
                CREATE TABLE IF NOT EXISTS trusted (email TEXT PRIMARY KEY);
                CREATE TABLE IF NOT EXISTS notification_accounts (
                    account_id TEXT PRIMARY KEY, start_id INTEGER NOT NULL);
                CREATE TABLE IF NOT EXISTS watched_threads (
                    account_id TEXT NOT NULL, thread TEXT NOT NULL, start_id INTEGER NOT NULL,
                    created REAL NOT NULL, PRIMARY KEY(account_id, thread));
                CREATE TABLE IF NOT EXISTS verdicts (
                    message TEXT PRIMARY KEY, result TEXT, attempted REAL NOT NULL);
                CREATE TABLE IF NOT EXISTS deliveries (
                    device TEXT NOT NULL, message TEXT NOT NULL, state TEXT NOT NULL,
                    attempts INTEGER NOT NULL, retry_at REAL NOT NULL, updated REAL NOT NULL,
                    PRIMARY KEY(device, message));
                CREATE TABLE IF NOT EXISTS campaign_reply_state (
                    id INTEGER PRIMARY KEY CHECK (id = 1),
                    last_event_id INTEGER NOT NULL);
                CREATE TABLE IF NOT EXISTS campaign_threads (
                    account_id TEXT NOT NULL, thread TEXT NOT NULL, campaign_name TEXT NOT NULL,
                    owns_watch INTEGER NOT NULL, created REAL NOT NULL,
                    PRIMARY KEY(account_id, thread));
                CREATE TABLE IF NOT EXISTS campaign_pause_state (
                    id INTEGER PRIMARY KEY CHECK (id = 1),
                    last_event_id INTEGER NOT NULL);
                CREATE TABLE IF NOT EXISTS campaign_pause_alerts (
                    event_id INTEGER PRIMARY KEY, campaign_id TEXT NOT NULL,
                    reason TEXT NOT NULL, created REAL NOT NULL);
            ''')
        os.chmod(self.path, 0o600)
        # Agent Mode's outcome outbox is optional: created in its own guarded
        # step, so a damaged or foreign table can never stop ordinary
        # notifications (or Remote) from starting. If it is unusable, outcome
        # pushes are disabled and Agent Mode runs fall back to ordinary ones.
        self.agent_outbox_ok = self._init_agent_outbox()

    AGENT_OUTBOX_COLUMNS = {'device', 'run_id', 'message', 'state', 'attempts', 'retry_at', 'created', 'updated'}

    def _init_agent_outbox(self):
        try:
            with self.connect() as c:
                c.execute('''CREATE TABLE IF NOT EXISTS agent_outbox (
                    device TEXT NOT NULL, run_id TEXT NOT NULL, message TEXT NOT NULL,
                    state TEXT NOT NULL, attempts INTEGER NOT NULL, retry_at REAL NOT NULL,
                    created REAL NOT NULL, updated REAL NOT NULL, PRIMARY KEY(device, run_id))''')
                cols = {r[1] for r in c.execute('PRAGMA table_info(agent_outbox)')}
                if not self.AGENT_OUTBOX_COLUMNS <= cols:
                    raise sqlite3.DatabaseError('agent_outbox has an unexpected shape')
                c.execute('CREATE INDEX IF NOT EXISTS idx_agent_outbox_message ON agent_outbox(device, message)')
                # Older rows marked a confirmed outcome send as 'agent' too.
                c.execute('''UPDATE deliveries SET state='agent_sent' WHERE state='agent' AND EXISTS (
                                 SELECT 1 FROM agent_outbox o WHERE o.device=deliveries.device
                                 AND o.message=deliveries.message AND o.state='sent')''')
            return True
        except sqlite3.Error:
            import sys
            sys.stderr.write('CXMail Agent Mode outcome pushes unavailable (outbox table); '
                             'ordinary notifications continue\n')
            return False

    @contextmanager
    def connect(self):
        c = sqlite3.connect(self.path, timeout=10)
        c.row_factory = sqlite3.Row
        try:
            with c:
                yield c
        finally:
            c.close()

    def configured(self):
        return all(os.path.isfile(p) for p in (
            os.path.join(STATE, 'apns.json'), os.path.join(STATE, 'cxmail-apns')))

    def settings(self):
        with self.connect() as c, self.mailbox() as m:
            enabled = {r[0] for r in c.execute('SELECT account_id FROM notification_accounts')}
            accounts = [{'id': r['id'], 'email': r['email'], 'enabled': r['id'] in enabled}
                        for r in m.execute('SELECT id,email FROM accounts '
                                           'WHERE is_active=1 AND hidden_from_aggregates=0 ORDER BY email')]
            return {'configured': self.configured(), 'trusted_senders': [r[0] for r in c.execute(
                'SELECT email FROM trusted ORDER BY email')], 'accounts': accounts}

    def set_account(self, data):
        account, enabled = data.get('account'), data.get('enabled')
        if not isinstance(account, str) or not account or type(enabled) is not bool:
            raise ValueError('An account ID and boolean enabled flag are required')
        with self.lock, self.mailbox() as m, self.connect() as c:
            if enabled:
                if not m.execute('SELECT 1 FROM accounts WHERE id=? AND is_active=1 AND hidden_from_aggregates=0',
                                 (account,)).fetchone():
                    raise ValueError('Account is unavailable for notifications')
                start = m.execute('SELECT coalesce(max(id),0) FROM messages').fetchone()[0]
                c.execute('INSERT OR IGNORE INTO notification_accounts VALUES (?,?)', (account, start))
            else:
                c.execute('DELETE FROM notification_accounts WHERE account_id=?', (account,))
        return self.settings()

    def account_allows(self, conn, row):
        account = conn.execute('SELECT start_id FROM notification_accounts WHERE account_id=?',
                               (row['account_id'],)).fetchone()
        return account is not None and row['id'] > account['start_id']

    def addressed_by_a_person(self, m, row, now=None):
        """For mail to one of your other addresses: True when a person wrote it,
        False when software did, None while that can't be told yet."""
        found = m.execute('SELECT raw_headers FROM message_headers WHERE account_id=? AND folder_name=? AND uid=?',
                          (row['account_id'], row['folder_name'], row['uid'])).fetchone()
        if not address_groups.from_a_person(row, found[0] if found else None):
            return False
        if found:
            return True
        age = m.execute("SELECT (julianday(coalesce(?,'now'))-julianday(?))*86400", (now, row['created_at'])).fetchone()[0]
        # Late or missing headers delay a person's mail; they never lose it.
        return True if age is None or age >= ADDRESS_HOLD else None

    def watch(self, data):
        """Notify Me: every later reply in this conversation alerts, like iOS Mail."""
        account, folder, uid, enabled = (data.get(k) for k in ('account', 'folder', 'uid', 'enabled'))
        if (not isinstance(account, str) or not account or not isinstance(folder, str) or not folder
                or type(uid) is not int or uid <= 0 or type(enabled) is not bool):
            raise ValueError('An account, folder, uid and boolean enabled flag are required')
        with self.lock, self.mailbox() as m, self.connect() as c:
            row = m.execute('SELECT m.thread_root_id, m.message_id, m.folder_name, m.uid FROM messages m '
                            'JOIN accounts a ON a.id=m.account_id '
                            'WHERE m.account_id=? AND m.folder_name=? AND m.uid=? AND a.is_active=1',
                            (account, folder, uid)).fetchone()
            if not row:
                raise ValueError('Message is unavailable for notifications')
            key = thread_key(row)
            if enabled:
                # Only replies that arrive from now on; never backfill the thread.
                start = m.execute('SELECT coalesce(max(id),0) FROM messages').fetchone()[0]
                c.execute('INSERT OR IGNORE INTO watched_threads VALUES (?,?,?,?)',
                          (account, key, start, time.time()))
                c.execute('UPDATE campaign_threads SET owns_watch=0 WHERE account_id=? AND thread=?',
                          (account, key))
            else:
                c.execute('DELETE FROM watched_threads WHERE account_id=? AND thread=?', (account, key))
                c.execute('DELETE FROM campaign_threads WHERE account_id=? AND thread=?', (account, key))
        return {'ok': True, 'notify': enabled}

    def watched(self):
        with self.connect() as c:
            return {(r[0], r[1]) for r in c.execute('SELECT account_id, thread FROM watched_threads')}

    def watch_allows(self, conn, row):
        watch = conn.execute('SELECT start_id FROM watched_threads WHERE account_id=? AND thread=?',
                             (row['account_id'], row['thread_key'])).fetchone()
        # Your own reply in the thread is never news.
        own = (row['from_email'] or '').strip().lower() == (row['account_email'] or '').strip().lower()
        return watch is not None and row['id'] > watch['start_id'] and not own

    def trust(self, data):
        email = data.get('email')
        if not isinstance(email, str) or '*' in email or not re.fullmatch(r'[^\s@<>]{1,100}@[^\s@<>]{1,150}\.[^\s@<>]{1,50}', email):
            raise ValueError('Use an exact sender email address')
        if type(data.get('trusted')) is not bool:
            raise ValueError('trusted must be a boolean')
        with self.connect() as c:
            if data['trusted']:
                c.execute('INSERT OR IGNORE INTO trusted VALUES (?)', (email.lower(),))
            else:
                c.execute('DELETE FROM trusted WHERE email=?', (email.lower(),))
        return self.settings()

    def disable(self, data):
        try:
            ident = str(uuid.UUID(data.get('device')))
        except (ValueError, TypeError, AttributeError):
            raise ValueError('Invalid device identity')
        with self.lock, self.connect() as c:
            c.execute('UPDATE devices SET enabled=0 WHERE id=?', (ident,))
        return self.settings()

    def register(self, data):
        ident, token, env, enabled = (data.get(k) for k in ('device', 'token', 'environment', 'enabled'))
        try:
            ident = str(uuid.UUID(ident))
        except (ValueError, TypeError, AttributeError):
            raise ValueError('Invalid device identity')
        if not isinstance(token, str) or not re.fullmatch('[0-9a-f]{32,512}', token):
            raise ValueError('Invalid APNs token')
        if env not in ('development', 'production') or type(enabled) is not bool:
            raise ValueError('Invalid push environment or enabled flag')
        with self.lock, self.mailbox() as m, self.connect() as c:
            start = m.execute('SELECT coalesce(max(id),0) FROM messages').fetchone()[0]
            old = c.execute('SELECT * FROM devices WHERE id=?', (ident,)).fetchone()
            if old and old['enabled'] and enabled:
                start = old['start_id']
            c.execute('INSERT OR REPLACE INTO devices VALUES (?,?,?,?,?,?)',
                      (ident, token, env, enabled, start, time.time()))
        return self.settings()

    def import_campaign_replies(self, c, m):
        """Import desktop campaign runner reply events as temporary thread watches."""
        cutoff = time.time() - 30 * 86400
        with self.lock:
            c.execute('''DELETE FROM watched_threads WHERE EXISTS (
                SELECT 1 FROM campaign_threads ct
                WHERE ct.account_id=watched_threads.account_id AND ct.thread=watched_threads.thread
                    AND ct.owns_watch=1 AND ct.created<?)''', (cutoff,))
            c.execute('DELETE FROM campaign_threads WHERE created<?', (cutoff,))
            c.commit()
        tables = {r[0] for r in m.execute(
            "SELECT name FROM sqlite_master WHERE type='table' AND name IN ('campaign_events','campaigns')")}
        if tables != {'campaign_events', 'campaigns'}:
            return
        max_id = m.execute('SELECT coalesce(max(id),0) FROM campaign_events').fetchone()[0]
        state = c.execute('SELECT last_event_id FROM campaign_reply_state WHERE id=1').fetchone()
        if state is None:
            # First run: start at current max event id so older replies are never backfilled.
            with self.lock:
                c.execute('INSERT OR IGNORE INTO campaign_reply_state VALUES (1,?)', (max_id,))
                c.commit()
            return
        watermark = state['last_event_id']
        if max_id <= watermark:
            return
        events = m.execute('''SELECT e.id, e.detail_json,
                coalesce(julianday(e.created_at)<=julianday('now','-1 day'), 1) AS expired,
                coalesce(cp.name, '') AS campaign_name
            FROM campaign_events e
            LEFT JOIN campaigns cp ON cp.id=e.campaign_id
            WHERE e.id>? AND e.id<=? AND e.event_type='recipient_replied'
            ORDER BY e.id ASC LIMIT 200''', (watermark, max_id)).fetchall()
        new_watermark = watermark
        stalled = False
        now = time.time()
        to_watch = []
        for ev in events:
            try:
                detail = json.loads(ev['detail_json'] or '{}')
            except ValueError:
                detail = {}
            account_id = detail.get('account_id') if isinstance(detail, dict) else None
            folder = detail.get('folder') if isinstance(detail, dict) else None
            uid = detail.get('uid') if isinstance(detail, dict) else None
            if (not isinstance(account_id, str) or not account_id
                    or not isinstance(folder, str) or not folder
                    or type(uid) is not int or uid <= 0):
                new_watermark = ev['id']
                continue
            msg = m.execute('''SELECT id, thread_root_id, message_id, folder_name, uid
                FROM messages WHERE account_id=? AND folder_name=? AND uid=?''',
                (account_id, folder, uid)).fetchone()
            if not msg:
                if ev['expired']:
                    new_watermark = ev['id']
                    continue
                stalled = True
                break
            to_watch.append((account_id, thread_key(msg), msg['id'] - 1, ev['campaign_name']))
            new_watermark = ev['id']
        if not stalled and len(events) < 200:
            new_watermark = max_id
        if to_watch or new_watermark > watermark:
            with self.lock:
                for account_id, key, start_id, campaign_name in to_watch:
                    cur = c.execute('INSERT OR IGNORE INTO watched_threads VALUES (?,?,?,?)',
                                    (account_id, key, start_id, now))
                    owns_watch = 1 if cur.rowcount > 0 else 0
                    c.execute('''INSERT INTO campaign_threads VALUES (?,?,?,?,?)
                        ON CONFLICT(account_id, thread) DO UPDATE SET
                            campaign_name=excluded.campaign_name, created=excluded.created''',
                        (account_id, key, campaign_name, owns_watch, now))
                if new_watermark > watermark:
                    c.execute('UPDATE campaign_reply_state SET last_event_id=? WHERE id=1', (new_watermark,))
                c.commit()

    def import_campaign_pauses(self, c, m):
        """Queue one alert per runner pause that needs a person to approve again.

        The event ID is the identity: the watermark and the queued alert commit
        together, so a tick or a restart never queues the same expiry twice.
        Pauses by Chris or an agent carry another actor and are never read.
        """
        tables = {r[0] for r in m.execute(
            "SELECT name FROM sqlite_master WHERE type='table' AND name IN ('campaign_events','campaigns')")}
        if tables != {'campaign_events', 'campaigns'}:
            return
        max_id = m.execute('SELECT coalesce(max(id),0) FROM campaign_events').fetchone()[0]
        state = c.execute('SELECT last_event_id FROM campaign_pause_state WHERE id=1').fetchone()
        if state is None:
            # First run: pauses that already happened are never alerted.
            with self.lock:
                c.execute('INSERT OR IGNORE INTO campaign_pause_state VALUES (1,?)', (max_id,))
                c.commit()
            return
        if max_id <= state['last_event_id']:
            return
        events = m.execute("""SELECT id, campaign_id, detail_json FROM campaign_events
            WHERE id>? AND id<=? AND event_type='campaign_paused' AND actor='runner' ORDER BY id""",
            (state['last_event_id'], max_id)).fetchall()
        with self.lock:
            for ev in events:
                try:
                    detail = json.loads(ev['detail_json'] or '{}')
                except ValueError:
                    continue
                reason = detail.get('reason') if isinstance(detail, dict) else None
                if isinstance(reason, str) and reason in CAMPAIGN_PAUSE_ALERTS:
                    c.execute('INSERT OR IGNORE INTO campaign_pause_alerts VALUES (?,?,?,?)',
                              (ev['id'], ev['campaign_id'], reason, time.time()))
            c.execute('UPDATE campaign_pause_state SET last_event_id=? WHERE id=1', (max_id,))
            c.commit()

    def send_campaign_pauses(self, c, m):
        """Deliver queued campaign alerts to every device with notifications on.

        A definite answer from Apple is final. No answer, 429 and 5xx retry with
        backoff until the alert is a day old, under one collapse ID, so a copy
        that did arrive is replaced rather than repeated.
        """
        with self.lock:
            c.execute('DELETE FROM campaign_pause_alerts WHERE created<?', (time.time() - CAMPAIGN_ALERT_TTL,))
            c.commit()
        for alert in c.execute('SELECT * FROM campaign_pause_alerts ORDER BY event_id').fetchall():
            key = 'cp-' + hashlib.sha256('campaign-pause:{}:{}'.format(
                alert['event_id'], alert['campaign_id']).encode()).hexdigest()[:40]
            for device in c.execute('SELECT id FROM devices WHERE enabled=1').fetchall():
                with self.lock:
                    d = c.execute('SELECT * FROM devices WHERE id=? AND enabled=1', (device['id'],)).fetchone()
                    if d is None:
                        continue
                    old = c.execute('SELECT * FROM deliveries WHERE device=? AND message=?',
                                    (d['id'], key)).fetchone()
                    if old and (old['state'] != 'retry' or old['retry_at'] > time.time()):
                        continue
                    # Already approved again, stopped or deleted: nothing left to ask for.
                    live = m.execute("SELECT name FROM campaigns WHERE id=? AND status='paused' AND pause_reason=?",
                                     (alert['campaign_id'], alert['reason'])).fetchone()
                    if live is None:
                        c.execute('DELETE FROM campaign_pause_alerts WHERE event_id=?', (alert['event_id'],))
                        c.commit()
                        break
                    attempts = old['attempts'] + 1 if old else 1
                    # Persist before the network call, with a lease for a crash.
                    c.execute('INSERT OR REPLACE INTO deliveries VALUES (?,?,?,?,?,?)',
                              (d['id'], key, 'retry', attempts, time.time() + AGENT_LEASE, time.time()))
                    c.commit()
                    try:
                        status, reason = self.sender(d, key, campaign_pause_payload(
                            alert['campaign_id'], live['name'], alert['reason']))
                    except (OSError, ValueError, subprocess.TimeoutExpired):
                        status, reason = 0, 'helper'
                    state = 'sent' if status == 200 else 'rejected'
                    if status in (0, 429) or status >= 500:
                        state = 'retry'
                    if status == 410 or reason in ('BadDeviceToken', 'DeviceTokenNotForTopic', 'Unregistered'):
                        c.execute('UPDATE devices SET enabled=0 WHERE id=?', (d['id'],))
                        # The alert waits: the phone's next registration delivers it.
                        state = 'retry'
                    c.execute('UPDATE deliveries SET state=?,retry_at=?,updated=? WHERE device=? AND message=?',
                              (state, time.time() + min(900, 30 * 2 ** min(attempts, 5)), time.time(), d['id'], key))
                    c.commit()
                    if status == 0:
                        return  # Offline: don't spend a timeout on every queued alert.

    def tick(self):
        if not self.configured() and self.sender == self.send:
            return
        # One Agent Mode failure or timeout bypasses it for the rest of the
        # pass: a broken or locked Agent Mode costs one wait, not one per message.
        self._agent_bypass = False
        with self.connect() as c, self.mailbox() as m:
            try:
                self.import_campaign_pauses(c, m)
                self.send_campaign_pauses(c, m)
            except sqlite3.Error:
                c.rollback()
                import sys
                sys.stderr.write('CXMail campaign pause alerts unavailable; mail notifications continue\n')
            self.import_campaign_replies(c, m)
            self.expire_agent_reservations(c)
            classifications = 0
            deliveries = 0
            trusted = {r[0] for r in c.execute('SELECT email FROM trusted')}
            devices = c.execute('SELECT * FROM devices WHERE enabled=1').fetchall()
            account_ids = [r[0] for r in c.execute('SELECT account_id FROM notification_accounts')]
            placeholders = ','.join('?' for _ in account_ids)
            watched = [r[0] + '\x1f' + r[1] for r in c.execute('SELECT account_id, thread FROM watched_threads')]
            watch_placeholders = ','.join('?' for _ in watched)
            # Outreach senders are hidden to keep warm-up mail out of the combined inbox.
            # A reply to your own campaign still alerts; nothing else there does.
            campaign = [r[0] + '\x1f' + r[1] for r in c.execute('SELECT account_id, thread FROM campaign_threads')]
            campaign_placeholders = ','.join('?' for _ in campaign)
            groups = address_groups.load(m)
            for d in devices:
                # Never backfill pre-registration mail, old sync imports, hidden accounts,
                # read mail, or non-inbox folders. Pending triage is reconsidered next tick.
                rows = m.execute('''SELECT m.*, ''' + THREAD_KEY + ''' AS thread_key, a.email AS account_email,
                        v.needs_response, v.needs_action,
                        v.category AS triage_category, v.urgency, v.model, v.prompt_version, v.withheld_reason,
                        risk.p_phishing, risk.p_impersonation,
                        EXISTS(SELECT 1 FROM message_bodies b WHERE b.account_id=m.account_id
                            AND b.folder_name=m.folder_name AND b.uid=m.uid
                            AND trim(coalesce(b.plain_text,''))<>'') AS body_available
                    FROM messages m JOIN accounts a ON a.id=m.account_id
                    JOIN folders f ON f.account_id=m.account_id AND f.name=m.folder_name
                    LEFT JOIN triage_verdicts v ON v.account_id=m.account_id
                        AND v.folder_name=m.folder_name AND v.uid=m.uid
                    LEFT JOIN message_risk risk ON risk.account_id=m.account_id
                        AND risk.message_key=CASE WHEN trim(coalesce(m.message_id,'')) <> ''
                            THEN lower(trim(trim(m.message_id), '<>'))
                            ELSE 'uid:' || m.folder_name || ':' || m.uid END
                    WHERE m.id>? AND (m.account_id IN (''' + placeholders + ''')
                        OR m.account_id || char(31) || ''' + THREAD_KEY + ''' IN (''' + watch_placeholders + '''))
                        AND a.is_active=1 AND (a.hidden_from_aggregates=0
                            OR m.account_id || char(31) || ''' + THREAD_KEY + ''' IN (''' + campaign_placeholders + '''))
                        AND f.folder_type='inbox' AND m.is_read=0
                        AND julianday(m.date)>julianday('now','-1 day')
                    ORDER BY m.id DESC LIMIT 2000''', (d['start_id'], *account_ids, *watched, *campaign)).fetchall()
                for r in rows:
                    active = c.execute('SELECT enabled,start_id FROM devices WHERE id=?', (d['id'],)).fetchone()
                    if not active or not active['enabled']:
                        break
                    if r['id'] <= active['start_id']:
                        continue
                    watching = self.watch_allows(c, r)
                    if not watching and not self.account_allows(c, r):
                        continue
                    trusted = {t[0] for t in c.execute('SELECT email FROM trusted')}
                    r = dict(r)
                    if r.get('category') == 'junk':
                        continue
                    r['category'] = r['triage_category']
                    # Known hard exclusions precede inference as well as delivery.
                    if (r['category'] == 'junk' or '$junk' in (r['flags'] or '').lower()
                            or (r['p_phishing'] or 0) >= .5 or (r['p_impersonation'] or 0) >= .5):
                        continue
                    # Mail to one of your other addresses alerts when a person wrote
                    # it, and only then: no importance filter and no inference.
                    group = address_groups.matching(m, groups, r.get('to_list'), r.get('cc_list'))
                    person = False
                    if group and not watching and (r['from_email'] or '').strip().lower() not in trusted:
                        person = self.addressed_by_a_person(m, r)
                        if not person:
                            continue
                    if (not watching and not person and r['withheld_reason']
                            and (r['from_email'] or '').strip().lower() not in trusted):
                        continue
                    # Message-ID dedupes copies and moves; mailbox generation guards UID reuse.
                    mid = (r['message_id'] or '').strip().strip('<>').lower()
                    if not mid:
                        generation = m.execute('SELECT uidvalidity FROM folders WHERE account_id=? AND name=?',
                                               (r['account_id'], r['folder_name'])).fetchone()[0]
                        mid = '{}:{}:{}'.format(r['folder_name'], generation, r['uid'])
                    key = hashlib.sha256((r['account_id'] + ':' + mid).encode()).hexdigest()
                    # If Agent Mode owns this message, suppress the initial email alert
                    # so the user gets the outcome/needs-input alert instead.
                    if self.agent_owns(c, d['id'], r, key):
                        continue
                    # A watched thread skips the importance filter and its inference.
                    if (not watching and not person and not important(r, trusted) and self.classifier
                            and (r['model'] != 'decisions:gpt-6-luna' or r['prompt_version'] != 'v2')):
                        if not r['body_available']:
                            continue
                        cached = c.execute('SELECT result FROM verdicts WHERE message=?', (key,)).fetchone()
                        if cached:
                            verdict = json.loads(cached[0]) if cached[0] else {}
                        elif classifications < 5 and c.execute('SELECT count(*) FROM verdicts WHERE attempted>?', (time.time()-86400,)).fetchone()[0] < 400:
                            # Record a possible billed attempt before calling. A crash or provider
                            # error cannot repeatedly bill the same email after restart.
                            classifications += 1
                            c.execute('INSERT INTO verdicts VALUES (?,NULL,?)', (key,time.time()))
                            c.commit()
                            try:
                                verdict = self.classifier(r)
                                if not isinstance(verdict, dict):
                                    raise ValueError('Invalid verdict')
                                if verdict.get('pending'):
                                    c.execute('DELETE FROM verdicts WHERE message=?', (key,))
                                else:
                                    c.execute('UPDATE verdicts SET result=? WHERE message=?', (json.dumps(verdict),key))
                                c.commit()
                            except (OSError, ValueError, subprocess.TimeoutExpired):
                                continue
                        else:
                            continue
                        if verdict.get('withheld'):
                            continue
                        for field in ('needs_response','needs_action','category','urgency','model'):
                            r[field] = verdict.get(field)
                        r['prompt_version'] = 'v2'
                    if not watching and not person and not important(r, trusted):
                        continue
                    old = c.execute('SELECT * FROM deliveries WHERE device=? AND message=?', (d['id'], key)).fetchone()
                    if old and (old['state'] != 'retry' or old['retry_at'] > time.time() or old['attempts'] >= 5):
                        continue
                    # Serialize final delivery with account changes and device opt-out.
                    with self.lock:
                        current = c.execute('SELECT * FROM devices WHERE id=?', (d['id'],)).fetchone()
                        watching = self.watch_allows(c, r)
                        if (not current or not current['enabled'] or r['id'] <= current['start_id']
                                or not (watching or self.account_allows(c, r))):
                            continue
                        d = current
                        camp = c.execute('SELECT campaign_name FROM campaign_threads WHERE account_id=? AND thread=?',
                                         (r['account_id'], r['thread_key'])).fetchone()
                        live = m.execute('''SELECT m.is_read,a.is_active,a.hidden_from_aggregates,f.folder_type
                            FROM messages m JOIN accounts a ON a.id=m.account_id
                            JOIN folders f ON f.account_id=m.account_id AND f.name=m.folder_name
                            WHERE m.id=?''', (r['id'],)).fetchone()
                        if not live or live['is_read'] or not live['is_active'] or (live['hidden_from_aggregates'] and not (camp and watching)) or live['folder_type'] != 'inbox':
                            continue
                        # Recheck trust revocation after slow inference.
                        fresh_trust = {t[0] for t in c.execute('SELECT email FROM trusted')}
                        if hard_excluded(r) or (not watching and not person and not important(r, fresh_trust)):
                            continue
                        if self.agent_owns(c, d['id'], r, key):
                            continue
                        if deliveries >= 5:
                            break
                        deliveries += 1
                        attempts = old['attempts'] + 1 if old else 1
                        # Persist before the network call: crash/ambiguous timeout cannot double-send.
                        c.execute('INSERT OR REPLACE INTO deliveries VALUES (?,?,?,?,?,?)',
                                  (d['id'], key, 'uncertain', attempts, 0, time.time()))
                        c.commit()
                        payload = {'aps': {'alert': alert_text(r, camp['campaign_name'] if camp else None,
                                                               group['name'] if group else None),
                                           'sound': 'default', 'thread-id': 'cxmail'},
                                   'account': r['account_id'], 'folder': r['folder_name'], 'uid': r['uid']}
                        try:
                            status, reason = self.sender(d, key, payload)
                        except (OSError, ValueError, subprocess.TimeoutExpired):
                            continue
                        state = 'sent' if status == 200 else 'rejected'
                        if status == 429 or status >= 500:
                            state = 'retry'
                        if status == 410 or reason in ('BadDeviceToken', 'DeviceTokenNotForTopic', 'Unregistered'):
                            c.execute('UPDATE devices SET enabled=0 WHERE id=?', (d['id'],))
                        c.execute('UPDATE deliveries SET state=?,retry_at=?,updated=? WHERE device=? AND message=?',
                                  (state, time.time() + min(3600, 30 * 2 ** attempts), time.time(), d['id'], key))
                        c.commit()
                        if state == 'rejected':
                            break
            c.execute('DELETE FROM deliveries WHERE updated<?', (time.time() - 7 * 86400,))
            c.execute('DELETE FROM verdicts WHERE attempted<?', (time.time() - 7 * 86400,))
            try:
                c.execute('DELETE FROM agent_outbox WHERE updated<?', (time.time() - 7 * 86400,))
            except sqlite3.Error:
                pass  # Agent Mode's table only: never fails the ordinary pass

    def expire_agent_reservations(self, c, now=None):
        """Give back every Agent Mode reservation that never became a send.

        An outcome push that is `uncertain` or `retry` past its absolute expiry,
        and any `agent` dedupe row with no live outbox entry behind it, is
        released here by the ordinary pass itself, so a reservation cannot
        outlive an Agent Mode that crashed or never attached. Confirmed sends
        stay (they are the device's delivery).
        """
        now = time.time() if now is None else now
        cutoff = now - AGENT_RESERVATION_TTL
        # The ordinary path's own table first, on its own: a reservation is
        # `deliveries.state = 'agent'` (a confirmed outcome send is
        # 'agent_sent'), so an expired one is released whatever state the
        # outbox is in (H3).
        try:
            c.execute("DELETE FROM deliveries WHERE state='agent' AND updated<?", (cutoff,))
            c.commit()
        except sqlite3.Error:
            c.rollback()
            import sys
            sys.stderr.write('CXMail Agent Mode reservations could not be released\n')
        try:
            stale = c.execute("SELECT device, message FROM agent_outbox WHERE state IN ('uncertain','retry') "
                              "AND created<?", (cutoff,)).fetchall()
            c.execute("UPDATE agent_outbox SET state='failed', updated=? WHERE state IN ('uncertain','retry') "
                      "AND created<?", (now, cutoff))
            for r in stale:
                self._release_device(c, r['device'], r['message'])
            c.commit()
        except sqlite3.Error:
            c.rollback()
            import sys
            sys.stderr.write('CXMail Agent Mode reservations could not be checked\n')

    def agent_owns(self, c, device_id, row, key):
        """Whether Agent Mode has (or is about to have) this device's push.

        Per device: an outcome push sent, in flight or retrying for any run of
        this message owns it; one that failed for this device releases it.
        Fails open: any error (a damaged outbox table included), or Agent Mode
        failing or timing out once in this pass, means the ordinary push.
        """
        if getattr(self, '_agent_bypass', False):
            return False
        try:
            if not getattr(self, 'agent_outbox_ok', True):
                # No outcome push can be sent, so Agent Mode never takes the
                # ordinary one: no outbox read, no suppression claim.
                return False
            states = {r[0] for r in c.execute('SELECT state FROM agent_outbox WHERE device=? AND message=?',
                                              (device_id, key))}
            if 'sent' in states:
                return True
            if states & {'uncertain', 'retry'}:
                # An unsent outcome owns the push only while its reservation
                # in `deliveries` is live: the reservation expires on its own
                # even when the outbox can't be updated (round 5 H3).
                return c.execute("SELECT 1 FROM deliveries WHERE device=? AND message=? AND state='agent'",
                                 (device_id, key)).fetchone() is not None
            if 'failed' in states:
                return False
            # A desk (desks.py) owns its people's mail, so it is asked first.
            return any(owner.should_suppress_push(row, key)
                       for owner in (self.desks, self.agent_mode) if owner is not None)
        except Exception:
            # Fail open, per message, and skip Agent Mode for the rest of the
            # pass: an Agent Mode fault never costs an ordinary push, aborts
            # the pass or delays it message by message.
            self._agent_bypass = True
            import sys
            sys.stderr.write('CXMail Agent Mode check unavailable; delivering normally\n')
            return False

    def _release_device(self, c, device_id, key):
        """Give a device its ordinary push back, unless an outcome reached it
        (a confirmed send is 'agent_sent' and is kept)."""
        c.execute("DELETE FROM deliveries WHERE device=? AND message=? AND state='agent'", (device_id, key))

    def release_agent_run(self, run):
        """The run gave up: every device not yet sent falls back to the ordinary push."""
        with self.lock, self.connect() as c:
            try:
                rows = c.execute("SELECT device, message FROM agent_outbox WHERE run_id=? "
                                 "AND state IN ('uncertain','retry')", (run['id'],)).fetchall()
                c.execute("UPDATE agent_outbox SET state='failed', updated=? WHERE run_id=? "
                          "AND state IN ('uncertain','retry')", (time.time(), run['id']))
            except sqlite3.Error:
                # The outbox is unreadable: release every unconfirmed
                # reservation for the message from `deliveries` alone.
                c.rollback()
                c.execute("DELETE FROM deliveries WHERE message=? AND state='agent'", (run['message_key'],))
                return
            for r in rows:
                self._release_device(c, r['device'], r['message'])

    def send_agent_alert(self, run):
        """Deliver an Agent Mode outcome push. Returns 'done', 'retry', 'failed' or 'unavailable'.

        A durable per-device outbox keyed by device and run (a repeat run of
        the same message delivers again). Each attempt is recorded, with a
        lease, before the network call; an attempt a crash left unresolved is
        retried once its lease ends, under a stable collapse id. 429/5xx retry
        with backoff, up to five attempts. Device and account eligibility are
        rechecked exactly as for an ordinary push, including a hidden or
        deactivated account. A recorded attempt also marks the message
        delivered for that device (`deliveries.state = 'agent'`, a temporary
        reservation that expires on the ordinary pass; 'agent_sent' once the
        send is confirmed), so no later ordinary push duplicates a sent
        outcome even after Agent Mode is off; any attempt that does not end in
        a send releases that mark.
        """
        if not self.configured() and self.sender == self.send:
            return 'unavailable'
        if not getattr(self, 'agent_outbox_ok', True):
            return 'unavailable'
        from agent_mode import agent_alert_payload

        key = run['message_key']
        rid = run['id']
        payload = agent_alert_payload(run)
        collapse = agent_collapse_id(key)
        pending = False
        now = time.time()
        def current_message(m):
            row = m.execute('SELECT m.id, m.account_id, m.from_email, ' + THREAD_KEY + ' AS thread_key, '
                            'a.email AS account_email FROM messages m JOIN accounts a ON a.id=m.account_id '
                            'WHERE m.account_id=? AND m.folder_name=? AND m.uid=? '
                            'AND a.is_active=1 AND a.hidden_from_aggregates=0',
                            (run['account_id'], run['folder_name'], run['uid'])).fetchone()
            if row is not None and run.get('msg_id') is not None and row['id'] != run['msg_id']:
                return None
            return row

        with self.lock, self.connect() as c, self.mailbox() as m:
            devices = c.execute('SELECT * FROM devices WHERE enabled=1').fetchall()
            for d in devices:
                # Rechecked per device: a send to one device can take seconds,
                # and the account or message may change meanwhile.
                msg = current_message(m)
                d = c.execute('SELECT * FROM devices WHERE id=? AND enabled=1', (d['id'],)).fetchone()
                if d is None:
                    continue
                old = c.execute('SELECT * FROM agent_outbox WHERE device=? AND run_id=?',
                                (d['id'], rid)).fetchone()
                if old and old['state'] in ('sent', 'failed', 'ineligible'):
                    continue
                if old and old['state'] in ('uncertain', 'retry'):
                    if old['retry_at'] > now:
                        pending = True
                        continue
                    if old['attempts'] >= AGENT_ATTEMPTS:
                        c.execute("UPDATE agent_outbox SET state='failed', updated=? WHERE device=? AND run_id=?",
                                  (now, d['id'], rid))
                        self._release_device(c, d['id'], key)
                        c.commit()
                        continue
                eligible = bool(msg) and msg['id'] > d['start_id'] and (
                    self.account_allows(c, msg) or self.watch_allows(c, msg))
                if not eligible:
                    c.execute('INSERT OR REPLACE INTO agent_outbox VALUES (?,?,?,?,?,?,?,?)',
                              (d['id'], rid, key, 'ineligible', old['attempts'] if old else 0, 0,
                               old['created'] if old else now, now))
                    if old:
                        self._release_device(c, d['id'], key)
                    c.commit()
                    continue
                attempts = old['attempts'] + 1 if old else 1
                # Persist before the network call, with a lease: no ordinary
                # duplicate after a crash, and no attempt stuck forever.
                c.execute('INSERT OR REPLACE INTO agent_outbox VALUES (?,?,?,?,?,?,?,?)',
                          (d['id'], rid, key, 'uncertain', attempts, now + AGENT_LEASE,
                           old['created'] if old else now, now))
                c.execute('INSERT OR IGNORE INTO deliveries VALUES (?,?,?,?,?,?)',
                          (d['id'], key, 'agent', 0, 0, now))
                c.commit()
                try:
                    status, reason = self.sender(d, collapse, payload)
                except (OSError, ValueError, subprocess.TimeoutExpired):
                    status, reason = 0, 'helper'
                state = 'sent' if status == 200 else 'failed'
                if status == 429 or status >= 500 or status == 0:
                    state = 'retry'
                if status == 410 or reason in ('BadDeviceToken', 'DeviceTokenNotForTopic', 'Unregistered'):
                    c.execute('UPDATE devices SET enabled=0 WHERE id=?', (d['id'],))
                    state = 'failed'
                if state == 'retry' and attempts >= AGENT_ATTEMPTS:
                    state = 'failed'
                c.execute('UPDATE agent_outbox SET state=?, retry_at=?, updated=? WHERE device=? AND run_id=?',
                          (state, time.time() + min(900, 30 * 2 ** attempts), time.time(), d['id'], rid))
                if state == 'sent':
                    # Confirmed: the device's delivery, kept (not a reservation).
                    c.execute("UPDATE deliveries SET state='agent_sent', updated=? WHERE device=? AND message=?",
                              (time.time(), d['id'], key))
                if state == 'failed':
                    self._release_device(c, d['id'], key)
                c.commit()
                if state == 'retry':
                    pending = True
        if pending:
            return 'retry'
        with self.connect() as c:
            states = {r[0] for r in c.execute('SELECT state FROM agent_outbox WHERE run_id=?', (rid,))}
        # Every device that could have it gave up: the run itself falls back.
        return 'failed' if 'failed' in states and 'sent' not in states else 'done'

    def send(self, device, key, payload):
        p = subprocess.run([os.path.join(STATE, 'cxmail-apns'), os.path.join(STATE, 'apns.json')],
            input=json.dumps({'token': device['token'], 'environment': device['environment'],
                              'collapse': key, 'payload': payload}),
            text=True, capture_output=True, timeout=25)
        if p.returncode:
            raise ValueError('APNs helper unavailable')
        result = json.loads(p.stdout)
        return int(result['status']), result.get('reason', '')

    def start(self):
        def run():
            while True:
                try:
                    self.tick()
                except Exception:
                    # Never log mail, tokens, credentials, or response bodies.
                    import sys
                    sys.stderr.write('CXMail notification pass unavailable\n')
                time.sleep(30)
        threading.Thread(target=run, daemon=True).start()
