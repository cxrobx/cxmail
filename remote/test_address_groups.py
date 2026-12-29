import json
import os
import re
import unittest

import address_groups
import test_notifications

HERE = os.path.dirname(os.path.abspath(__file__))
FORWARDED = 'Feedback-ID: shop.example:1:1:Cloudflare\nSubject: Hello\n'


class PersonTests(unittest.TestCase):
    def person(self, sender, headers='', **row):
        return address_groups.from_a_person(dict(row, from_email=sender), headers)

    def test_people_and_software(self):
        # The forwarder's own stamp is on a person's note as well.
        self.assertTrue(self.person('dana@studio.example', FORWARDED))
        for sender, headers in (
                ('billing-noreply@vendor.example', ''), ('alerts@vendor.example', ''), ('news@mail.substack.com', ''),
                ('sam@vendor.example', 'List-Unsubscribe:\n <mailto:x@vendor.example>\n'),
                ('sam@vendor.example', 'X-SES-Outgoing: 2026.01.01\n'),
                ('sam@vendor.example', FORWARDED + 'Feedback-ID: P-10-0:C2:gamma\n'),
                ('sam@vendor.example', 'Auto-Submitted: auto-replied\n'), ('', '')):
            self.assertFalse(self.person(sender, headers), (sender, headers))
        self.assertFalse(self.person('sam@vendor.example', '', list_unsubscribe='<https://vendor.example/u>'))

    def test_words_match_the_desktop(self):
        with open(os.path.join(HERE, '../src-tauri/crates/cxmail-core/src/mail/needs_you.rs'), encoding='utf-8') as f:
            source = f.read()
        for name in ('AUTOMATED_TOKENS', 'AUTOMATED_EXACT', 'BULK_DOMAINS'):
            body = re.search(r'const ' + name + r': &\[&str\] = &\[(.*?)\];', source, re.S).group(1)
            self.assertEqual(tuple(re.findall(r'"([^"]+)"', body)), getattr(address_groups, name), name)


class AddressAlertTests(unittest.TestCase):
    setUp, tearDown, mailbox, mail = (getattr(test_notifications.NotificationTests, n) for n in ('setUp', 'tearDown', 'mailbox', 'mail'))

    def deliver(self, uid, sender, to='hello@shop.example', cc=None, headers=FORWARDED, risk=True, age=0):
        self.mail(uid, sender=sender)
        with self.mailbox() as c:
            c.execute("UPDATE messages SET to_list=?, cc_list=?, created_at=datetime('now', ?) WHERE uid=?",
                      (json.dumps([{'email': to}]), json.dumps([{'email': cc}]) if cc else None, '-{} seconds'.format(age), uid))
            if headers is not None:
                c.execute("INSERT INTO message_headers VALUES ('a','INBOX',?,?)", (uid, headers))
            if risk:
                c.execute("INSERT INTO message_risk VALUES ('a',?,?,0)", ('m{}@example.org'.format(uid), risk if risk is not True else 0))

    def test_people_alert_with_the_address_and_software_stays_silent(self):
        with self.mailbox() as c:
            c.executescript('''ALTER TABLE messages ADD COLUMN to_list TEXT; ALTER TABLE messages ADD COLUMN cc_list TEXT;
                ALTER TABLE messages ADD COLUMN created_at TEXT; ALTER TABLE messages ADD COLUMN list_unsubscribe TEXT;
                CREATE TABLE message_headers(account_id TEXT, folder_name TEXT, uid INTEGER, raw_headers TEXT);
                CREATE TABLE inbox_groups(id INTEGER, name TEXT, color TEXT, sort_order INTEGER);
                CREATE TABLE inbox_group_rules(id INTEGER, group_id INTEGER, field TEXT, operator TEXT, value TEXT);
                CREATE TABLE inbox_group_accounts(group_id INTEGER, account_id TEXT);
                INSERT INTO inbox_groups VALUES (1,'Receipts','#fff',0), (2,'Shop','#30d158',1);
                INSERT INTO inbox_group_rules VALUES (1,1,'to_list','contains','@example'), (2,1,'subject','contains','receipt'),
                    (3,2,'to_list','contains','@shop.example');''')
            # A group that also sorts by subject is not an address.
            self.assertEqual([g['name'] for g in address_groups.load(c)], ['Shop'])
            path = os.path.join(self.tmp.name, 'address-tabs.json')
            tab = {'id': 2, 'name': 'Shop', 'color': '#30d158', 'folder': None, 'after': None}
            self.assertEqual(address_groups.public(c, path), [tab])
            for text, placed in (('{"folder": "Shops", "after": "Work@example.org"}', {'folder': 'Shops', 'after': 'a'}),
                                 ('{"folder": 7, "after": "gone@example.org"}', {}), ('[', {})):
                with open(path, 'w') as f:
                    f.write(text)
                self.assertEqual(address_groups.public(c, path), [dict(tab, **placed)])
        self.worker.classifier = lambda row: self.fail('mail to an address never goes to inference')
        self.worker.register(self.device)
        self.deliver(1, 'dana@studio.example')
        self.deliver(2, 'lee@studio.example', to='dana@studio.example', cc='hello@shop.example')
        self.deliver(3, 'billing-noreply@vendor.example')
        self.deliver(4, 'phish@bad.example', risk=.9)
        self.deliver(5, 'new@studio.example', headers=None, risk=False)
        self.deliver(6, 'late@studio.example', headers=None, risk=False, age=600)
        self.worker.tick()
        self.assertEqual(sorted(call[2]['uid'] for call in self.calls), [1, 2, 6])
        self.assertEqual(self.calls[-1][2]['aps']['alert'], {'title': 'Jordan', 'subtitle': 'Shop \u00b7 Tuesday plan', 'body': 'Can we meet?'})
        with self.mailbox() as c:
            c.execute("INSERT INTO message_headers VALUES ('a','INBOX',5,?)", (FORWARDED,))
            c.execute("INSERT INTO message_risk VALUES ('a','m5@example.org',0,0)")
        self.worker.tick()
        self.assertEqual(sorted(call[2]['uid'] for call in self.calls), [1, 2, 5, 6])


if __name__ == '__main__':
    unittest.main()
