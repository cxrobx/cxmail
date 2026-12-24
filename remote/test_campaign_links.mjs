import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { runInNewContext } from 'node:vm';
import { JSDOM } from 'jsdom';

const app = readFileSync(new URL('static/app.js', import.meta.url), 'utf8');
const html = readFileSync(new URL('static/index.html', import.meta.url), 'utf8');
const id = 'cmp_' + 'a1'.repeat(16);

function open(hash, { userAgent = 'iPhone', standalone = false, type = 'navigate', search = '' } = {}) {
  const { window } = new JSDOM(html);
  const attempts = [];
  const ctx = {
    window, document: window.document, navigator: { userAgent, standalone },
    performance: { getEntriesByType: () => [{ type }] },
    location: { hash, search, replace: url => attempts.push(url) },
    fetch: () => new Promise(() => {}),
  };
  runInNewContext(app, ctx);
  const link = ctx.campaignAppLink()?.getAttribute('href');
  window.close();
  return { attempts, link };
}

test('fresh iOS campaign navigation tries exactly one native handoff and offers a tap', () => {
  for (const suffix of ['', '/approve', '/resume']) {
    const href = 'cxmail://campaigns/' + id + suffix;
    assert.deepEqual(open('#/campaign/' + id + suffix), { attempts: [href], link: href });
  }
});

test('no automatic handoff on desktop, standalone web app, history or reload', () => {
  for (const opts of [{userAgent: 'Macintosh'}, {standalone: true}, {type: 'back_forward'}, {type: 'reload'}]) {
    assert.deepEqual(open('#/campaign/' + id, opts).attempts, []);
  }
});

test('no handoff for malformed links or other actions', () => {
  for (const value of [id + '/send', id + '/approve?x', id + '/approve/', id.toUpperCase(), id + '%2Fresume', 'other']) {
    assert.deepEqual(open('#/campaign/' + value), { attempts: [], link: undefined });
  }
  assert.deepEqual(open('#/campaign/' + id, {search:'?host=example.org'}).attempts, []);
});

test('the email check lists held emails and sends one only after a second tap', async () => {
  const { window } = new JSDOM(html);
  const posted = [];
  const ctx = {
    window, document: window.document, navigator: { userAgent: 'Macintosh' },
    performance: { getEntriesByType: () => [] }, setTimeout: () => 0, clearTimeout() {},
    location: { hash: '', search: '' },
    fetch: (path, opt) => {
      if (opt?.body) posted.push([path, JSON.parse(opt.body)]);
      return opt?.body ? Promise.resolve({ ok: true, status: 200, json: async () => ({ ok: true }) }) : new Promise(() => {});
    },
  };
  runInNewContext(app, ctx);
  assert.equal(ctx.emailCheckSection(undefined, id, () => {}), null, 'nothing without the check');
  let reloads = 0;
  const email = (n, state, reasons = []) => ({ recipient_id: n, email: `p${n}@example.org`, subject: `Subject ${n}`, state, reasons, content_sha256: 'ab'.repeat(32), can_allow: state !== 'allowed' });
  const panel = ctx.emailCheckSection({ passed: 74, held: 1, unchecked: 5, allowed: 1, checked_at: null,
    emails: [email(1, 'held', ['the subject is too long']), ...[2, 3, 4, 5, 6].map(n => email(n, 'unchecked')), email(7, 'allowed', ['too many questions'])] },
  id, () => reloads++);
  assert.match(panel.textContent, /74 passed · 1 held · 5 not checked yet · 1 sending anyway/);
  assert.match(panel.textContent, /the subject is too long/);
  assert.match(panel.querySelector('details').textContent, /Show 2 more/);
  const buttons = [...panel.querySelectorAll('button')];
  assert.equal(buttons.length, 6, 'an allowed email has no button');
  buttons[0].click();
  assert.deepEqual(posted, [], 'the first tap only arms it');
  buttons[0].click();
  await new Promise(setImmediate);
  assert.deepEqual(posted, [['/api/campaigns/send-anyway', { campaign_id: id, recipient_id: 1, content_sha256: 'ab'.repeat(32) }]]);
  await new Promise(setImmediate);
  assert.equal(reloads, 1);
  window.close();
});
