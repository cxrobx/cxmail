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

STATE = os.path.expanduser('~/Library/Application Support/com.cxmail.remote')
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


def alert_text(row, campaign_name=None):
    def preview(value, limit):
        # Single-line plain text, with a byte budget for APNs and Unicode intact.
        line = ' '.join((value or '').split())
        return line.encode('utf-8')[:limit].decode('utf-8', errors='ignore')

    subject = preview(row['subject'], 320) or '(No subject)'
    if campaign_name is not None:
        name = ' '.join(campaign_name.split())
        prefix = 'Campaign reply \u00b7 {}: '.format(name) if name else 'Campaign reply: '
        subtitle = preview(prefix + subject, 320)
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
    def __init__(self, mailbox, path=None, sender=None, classifier=None):
        self.mailbox = mailbox
        self.path = path or os.path.join(STATE, 'notifications.sqlite')
        self.sender = sender or self.send
        self.classifier = classifier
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
            ''')
        os.chmod(self.path, 0o600)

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

    def tick(self):
        if not self.configured() and self.sender == self.send:
            return
        with self.connect() as c, self.mailbox() as m:
            self.import_campaign_replies(c, m)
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
                    if (not watching and r['withheld_reason']
                            and (r['from_email'] or '').strip().lower() not in trusted):
                        continue
                    # Message-ID dedupes copies and moves; mailbox generation guards UID reuse.
                    mid = (r['message_id'] or '').strip().strip('<>').lower()
                    if not mid:
                        generation = m.execute('SELECT uidvalidity FROM folders WHERE account_id=? AND name=?',
                                               (r['account_id'], r['folder_name'])).fetchone()[0]
                        mid = '{}:{}:{}'.format(r['folder_name'], generation, r['uid'])
                    key = hashlib.sha256((r['account_id'] + ':' + mid).encode()).hexdigest()
                    # A watched thread skips the importance filter and its inference.
                    if (not watching and not important(r, trusted) and self.classifier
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
                    if not watching and not important(r, trusted):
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
                        if hard_excluded(r) or (not watching and not important(r, fresh_trust)):
                            continue
                        if deliveries >= 5:
                            break
                        deliveries += 1
                        attempts = old['attempts'] + 1 if old else 1
                        # Persist before the network call: crash/ambiguous timeout cannot double-send.
                        c.execute('INSERT OR REPLACE INTO deliveries VALUES (?,?,?,?,?,?)',
                                  (d['id'], key, 'uncertain', attempts, 0, time.time()))
                        c.commit()
                        payload = {'aps': {'alert': alert_text(r, camp['campaign_name'] if camp else None),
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
