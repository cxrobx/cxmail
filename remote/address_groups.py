"""Mail sent to an address of yours that lands in another inbox.

An address forwarded into a mailbox (an old domain, a product's contact@) has no
account of its own, so on its own nothing says which address a message was sent
to. The desktop's inbox groups already name those addresses: a group whose every
rule reads the recipients is one. The phone shows each as a tab, a label on the
row and the first words of a notification. There is no second list to keep.

Matching is the desktop's own SQL (cxmail-db `inbox_groups::build_rule_conditions`;
change both), read more widely: the rules test Cc as well as To, because people do
copy these addresses in, and a tab covers mail sent from the address too.
"""
import json
import re
import sqlite3

LIKE = {'contains': '%{}%', 'starts_with': '{}%', 'ends_with': '%{}'}


def load(conn):
    """The address groups in sidebar order. [] on a database without groups."""
    try:
        rows = conn.execute(
            'SELECT g.id, g.name, g.color, r.field, r.operator, r.value, '
            'EXISTS(SELECT 1 FROM inbox_group_accounts a WHERE a.group_id=g.id) AS has_accounts '
            'FROM inbox_groups g JOIN inbox_group_rules r ON r.group_id=g.id '
            'ORDER BY g.sort_order, g.id, r.id').fetchall()
    except sqlite3.OperationalError:
        return []
    groups = {}
    for gid, name, color, field, operator, value, has_accounts in rows:
        group = groups.setdefault(gid, {'id': gid, 'name': ' '.join((name or '').split()),
                                        'color': color, 'rules': [], 'address': not has_accounts})
        if field == 'to_list' and value and (operator in LIKE or operator == 'equals'):
            group['rules'].append((operator, value))
        else:
            group['address'] = False
    return [g for g in groups.values() if g['address'] and g['name']]


def placement(path):
    """Where the phone puts the address tabs: `{"folder": "Shops", "after": "you@example.org"}`.

    `folder` holds them in one closed folder tab, `after` names the account they
    follow. Both are optional, and an unreadable file only means the defaults:
    loose tabs at the end of the strip.
    """
    try:
        with open(path, encoding='utf-8') as f:
            data = json.load(f)
    except (OSError, ValueError):
        return {}
    data = data if isinstance(data, dict) else {}
    return {k: data[k].strip() for k in ('folder', 'after') if isinstance(data.get(k), str) and data[k].strip()}


def public(conn, path):
    """The address tabs as the phone draws them."""
    where = placement(path)
    after = conn.execute('SELECT id FROM accounts WHERE is_active=1 AND lower(email)=lower(?)',
                         (where.get('after', ''),)).fetchone()
    return [{'id': g['id'], 'name': g['name'], 'color': g['color'],
             'folder': where.get('folder'), 'after': after[0] if after else None} for g in load(conn)]


def condition(group, *columns):
    """SQL and arguments for "one of these columns matches the group"."""
    parts, args = [], []
    for column in columns:
        for operator, value in group['rules']:
            parts.append(column + (' = ?' if operator == 'equals' else ' LIKE ?'))
            args.append(value if operator == 'equals' else LIKE[operator].format(value))
    return '(' + ' OR '.join(parts) + ')', args


def matching(conn, groups, *texts):
    """The first group any of these stored address fields belongs to, or None."""
    for group in groups:
        for text in filter(None, texts):
            sql, args = condition(group, 't.v')
            if conn.execute('SELECT 1 FROM (SELECT ? AS v) t WHERE ' + sql, [text] + args).fetchone():
                return group
    return None


# The same words as cxmail-core `needs_you::AUTOMATED_TOKENS`, `AUTOMATED_EXACT`
# and `BULK_DOMAINS`; test_address_groups.py fails if they drift.
AUTOMATED_TOKENS = (
    'noreply', 'no-reply', 'no_reply', 'donotreply', 'do-not-reply', 'mailer-daemon',
    'postmaster', 'bounce', 'notification', 'notifications', 'automated', 'auto-confirm',
    'order-update', 'shipment-tracking', 'newsletter', 'digest', 'billing', 'invoice',
    'invoices', 'statement', 'statements', 'receipt', 'receipts', 'update', 'updates',
    'marketing', 'promo', 'promotions', 'deals', 'offers', 'tickets', 'events')
AUTOMATED_EXACT = ('sns', 'alert', 'alerts', 'nobody', 'mailer', 'bot')
BULK_DOMAINS = (
    'mailchimp.com', 'sendgrid.net', 'hubspot.com', 'klaviyo.com', 'substack.com',
    'beehiiv.com', 'convertkit.com', 'mailerlite.com', 'amazonses.com', 'mailgun.com',
    'sparkpostmail.com', 'linkedin.com', 'facebook.com', 'facebookmail.com',
    'instagram.com', 'twitter.com', 'x.com', 'eventbrite.com')
TOKEN = re.compile(r'(?:^|[.\-_+])(?:' + '|'.join(map(re.escape, AUTOMATED_TOKENS)) + r')(?:$|[.\-_+])')
# Headers only sending software adds: mailing lists, auto-responders, and the
# bulk services products and campaigns mail through. A person's own mail app,
# Gmail and Outlook included, adds none of them.
SOFTWARE_HEADERS = frozenset((
    'list-unsubscribe', 'list-unsubscribe-post', 'list-id', 'x-auto-response-suppress',
    'x-ses-outgoing', 'x-sg-eid', 'x-mailgun-sid', 'x-mandrill-user', 'x-mc-user',
    'x-pm-message-id', 'x-marketoid', 'x-mktmaildkim', 'x-csa-complaints', 'x-campaign',
    'x-campaign-id'))


def from_a_person(row, raw_headers):
    """Whether somebody wrote this themselves, rather than a product or a list."""
    local, _, domain = (row['from_email'] or '').strip().lower().rpartition('@')
    if not local or local in AUTOMATED_EXACT or TOKEN.search(local):
        return False
    if '.'.join(domain.split('.')[-2:]) in BULK_DOMAINS or (row.get('list_unsubscribe') or '').strip():
        return False
    for line in re.sub(r'\r?\n[ \t]+', ' ', raw_headers or '').splitlines():
        name, colon, value = line.partition(':')
        name, value = name.strip().lower(), value.strip().lower()
        if not colon:
            continue
        if name in SOFTWARE_HEADERS:
            return False
        # Cloudflare's forwarding stamps its own Feedback-ID on everything it
        # passes on, a person's note included. Only another sender's counts.
        if name == 'feedback-id' and not value.endswith(':cloudflare'):
            return False
        if name == 'auto-submitted' and value != 'no':
            return False
        if name == 'precedence' and value in ('bulk', 'list', 'junk', 'auto_reply'):
            return False
    return True
