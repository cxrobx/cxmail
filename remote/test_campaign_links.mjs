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
