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
  assert.match(panel.textContent, /The subject is too long/);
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

const editor = over => ({
  campaign_id: id, campaign_name: 'Harbor', recipient_id: 7, email: 'ana@harbor.example', approved: true, blocked: null,
  parts: [{ name: 'first_name', value: 'Ana', single_line: true }, { name: 'pier_url', value: 'Your pier.', single_line: false }],
  steps: [{ step_order: 1, subject: 'Hello {{first_name}}', body: 'Hi {{ first_name }},\n\n{{pier_url}}' },
          { step_order: 2, subject: null, body: 'Still {{pier_url}}' }],
  content_sha256: 'ab'.repeat(32), revision: '12'.repeat(32), check: { state: 'passed', reasons: [] }, suggestion: null, ...over,
});
const suggestion = over => ({
  parts: { first_name: 'Ana', pier_url: 'Your new pier.' }, suggested_by: 'mcp',
  created_at: '2026-12-24T18:00:00Z', stale: false, check: { state: 'held', reasons: ['it asks for two things'] }, ...over,
});
function page(answer) {
  const { window } = new JSDOM(html);
  const posted = [];
  const ctx = {
    window, document: window.document, navigator: { userAgent: 'Macintosh' }, history: { length: 1 },
    performance: { getEntriesByType: () => [] }, setTimeout: () => 0, clearTimeout() {},
    location: { hash: '', search: '' },
    fetch: (path, opt) => {
      if (!opt?.body) return new Promise(() => {});
      posted.push([path, JSON.parse(opt.body)]);
      const [ok, body] = answer();
      return Promise.resolve({ ok, status: ok ? 200 : 409, json: async () => body });
    },
  };
  window.scrollTo = () => {};
  runInNewContext(app, ctx);
  const reader = window.document.querySelector('#reader');
  const button = name => [...reader.querySelectorAll('.toolbar button')].find(b => b.textContent.trim() === name);
  const type = (label, value) => {
    const field = reader.querySelector(`[aria-label="${label}"]`);
    field.value = value;
    field.dispatchEvent(new window.Event('input'));
  };
  const settle = async () => { await new Promise(setImmediate); await new Promise(setImmediate); };
  return { ctx, posted, reader, button, type, settle, close: () => window.close() };
}

test('one email is edited with the whole email shown as it will read', async () => {
  let answer = [false, { error: 'This email changed since you opened it. Open it again.' }];
  const p = page(() => answer);
  p.ctx.renderCampaignEmail(editor());
  assert.match(p.reader.textContent, /Hello Ana/);
  assert.match(p.reader.textContent, /Re: Hello Ana/, 'a follow-up without a subject is a reply');
  assert.equal(p.button('Save').disabled, true, 'nothing to save yet');
  assert.equal(p.button('Discard'), undefined);
  assert.ok(p.reader.querySelector('[aria-label="Pier link"]'), 'slot names read as words');
  // Typed text is never read as a placeholder or a replacement pattern.
  p.type('Pier link', '$& {{first_name}} <b>');
  assert.match(p.reader.querySelectorAll('pre')[0].textContent, /Hi Ana,\n\n\$& \{\{first_name\}\} <b>$/);
  const status = p.reader.querySelector('[aria-label="Email check"]');
  assert.equal(status.style.display, 'none', 'the check has not read this text');
  p.type('Pier link', ' Your pier. ');
  assert.equal(p.button('Save').disabled, true, 'spaces alone change nothing');
  assert.equal(status.style.display, '');
  p.type('Pier link', 'Your dock.');
  p.button('Save').click();
  p.reader.querySelector('.sendbtn').click();
  assert.equal(p.reader.querySelector('.sendbtn').textContent, 'Saving and checking…');
  assert.ok([...p.reader.querySelectorAll('input,textarea')].every(f => f.disabled), 'nothing typed while saving is lost');
  await p.settle();
  assert.deepEqual(p.posted, [['/api/campaigns/edit-email', { campaign_id: id, recipient_id: 7,
    revision: '12'.repeat(32), parts: { first_name: 'Ana', pier_url: 'Your dock.' } }]], 'one save, however many taps');
  assert.equal(p.reader.querySelector('[aria-label="Pier link"]').value, 'Your dock.', 'a refused save keeps the text');
  assert.equal(p.button('Save').disabled, false);
  assert.ok([...p.reader.querySelectorAll('input,textarea')].every(f => !f.disabled));
  // Leaving by accident and coming back keeps it too, unless the email changed.
  p.ctx.renderCampaignEmail(editor());
  assert.equal(p.reader.querySelector('[aria-label="Pier link"]').value, 'Your dock.');
  p.ctx.renderCampaignEmail(editor({ revision: 'ef'.repeat(32) }));
  assert.equal(p.reader.querySelector('[aria-label="Pier link"]').value, 'Your pier.');
  answer = [true, editor({ revision: 'ee'.repeat(32), check: { state: 'held', reasons: ['the subject is too long'] } })];
  p.type('Pier link', 'Your dock.');
  p.button('Save').click();
  await p.settle();
  assert.match(p.reader.textContent, /Held by the email check, so it won’t send\. The subject is too long\./);
  p.close();
});

test('a suggested edit shows both versions and waits for a decision', async () => {
  const p = page(() => [true, editor()]);
  const show = over => p.ctx.renderCampaignEmail(editor({ suggestion: suggestion(over) }));
  show();
  const change = p.reader.querySelector('[aria-label="What would change"]');
  assert.match(change.textContent, /Pier linkNowYour pier\.SuggestedYour new pier\./);
  assert.doesNotMatch(change.textContent, /First name/, 'only what differs');
  assert.match(change.textContent, /Held by the email check/);
  p.button('Use this').click();
  await p.settle();
  show();
  p.button('Discard').click();
  await p.settle();
  show();
  p.button('Change it').click();
  assert.match(p.reader.textContent, /Saving your version replaces the suggested edit/);
  p.type('Pier link', 'My pier.');
  p.button('Save').click();
  await p.settle();
  const words = parts => ({ campaign_id: id, recipient_id: 7, revision: '12'.repeat(32), parts });
  assert.deepEqual(p.posted, [
    ['/api/campaigns/edit-email', words({ first_name: 'Ana', pier_url: 'Your new pier.' })],
    ['/api/campaigns/discard-edit', { campaign_id: id, recipient_id: 7, revision: '12'.repeat(32) }],
    ['/api/campaigns/edit-email', words({ first_name: 'Ana', pier_url: 'My pier.' })],
  ]);
  // Text kept from before never hides a newer suggestion.
  show();
  p.button('Change it').click();
  p.type('Pier link', 'Half typed');
  p.ctx.renderCampaignEmail(editor({ revision: '34'.repeat(32), suggestion: suggestion() }));
  assert.ok(p.button('Use this'));
  // Going back to the suggestion is always possible, even with the old words typed in again.
  show();
  p.button('Suggestion').click();
  p.button('Change it').click();
  p.type('Pier link', 'Your pier.');
  assert.equal(p.button('Save').disabled, true);
  show();
  p.button('Suggestion').click();
  assert.ok(p.button('Use this') && p.button('Discard'));
  // Written for an older version of the email: it can only be dropped or replaced.
  show({ stale: true });
  assert.match(p.reader.textContent, /that suggestion can’t be used/);
  assert.equal(p.button('Use this'), undefined);
  p.button('Discard').click();
  await p.settle();
  assert.equal(p.posted.at(-1)[0], '/api/campaigns/discard-edit');
  p.close();
});

test('an answer that comes back late never replaces another screen', async () => {
  const p = page(() => [true, editor({ revision: '34'.repeat(32) })]);
  p.ctx.location.hash = '#/campaign/' + id + '/email/7';
  p.ctx.renderCampaignEmail(editor());
  p.type('Pier link', 'Your dock.');
  p.button('Save').click();
  // Another person's email opens, with text typed into it, before the save answers.
  p.ctx.location.hash = '#/campaign/' + id + '/email/8';
  const other = editor({ recipient_id: 8, email: 'bo@harbor.example', revision: '56'.repeat(32) });
  p.ctx.renderCampaignEmail(other);
  p.type('Pier link', 'For Bo.');
  await p.settle();
  assert.match(p.reader.textContent, /bo@harbor\.example/);
  assert.equal(p.reader.querySelector('[aria-label="Pier link"]').value, 'For Bo.');
  p.ctx.renderCampaignEmail(other);
  assert.equal(p.reader.querySelector('[aria-label="Pier link"]').value, 'For Bo.', 'and its text is kept');
  p.close();
});

test('a slow campaign screen never replaces the email somebody opened meanwhile', async () => {
  const { window } = new JSDOM(html);
  const waiting = [];
  const ctx = {
    window, document: window.document, navigator: { userAgent: 'Macintosh' }, history: { length: 1 },
    performance: { getEntriesByType: () => [] }, setTimeout: () => 0, clearTimeout() {},
    location: { hash: '', search: '' },
    fetch: path => new Promise(done => waiting.push([path, done])),
  };
  window.scrollTo = () => {};
  runInNewContext(app, ctx);
  const settle = async () => { await new Promise(setImmediate); await new Promise(setImmediate); };
  const answer = async (part, body) => {
    const [, done] = waiting.find(([path]) => path.includes(part));
    done({ ok: true, status: 200, json: async () => body });
    await settle();
  };
  const reader = window.document.querySelector('#reader');
  for (const [open, part] of [['openCampaign', '/api/campaign?'], ['openCampaignApproval', '/api/campaign-preview?']]) {
    ctx.location.hash = '#/campaign/' + id;
    ctx[open](id, 'approve');
    ctx.location.hash = '#/campaign/' + id + '/email/7';
    ctx.renderCampaignEmail(editor());
    await answer(part, { error: 'late' });
    assert.ok(reader.querySelector('[aria-label="Pier link"]'), open);
  }
  window.close();
});

test('a subject that already starts with Re: gets no second one', () => {
  const p = page(() => [true, {}]);
  const e = editor();
  e.steps[0].subject = 'RE: {{first_name}}';
  p.ctx.renderCampaignEmail(e);
  assert.doesNotMatch(p.reader.textContent, /Re: RE:/);
  p.close();
});

test('an email that can no longer change is shown without fields', () => {
  const p = page(() => [true, {}]);
  p.ctx.renderCampaignEmail(editor({ blocked: 'Their first email has already gone out, so it can’t be edited.' }));
  assert.match(p.reader.textContent, /already gone out/);
  assert.match(p.reader.textContent, /Hello Ana/);
  assert.equal(p.reader.querySelectorAll('input,textarea,.toolbar').length, 0);
  p.close();
});

test('suggested edits are listed and count as needing attention', () => {
  const p = page(() => [true, {}]);
  assert.equal(p.ctx.suggestedEditsSection([], id), null);
  const box = p.ctx.suggestedEditsSection([
    { recipient_id: 7, email: 'ana@harbor.example', subject: 'Hello', created_at: '', stale: false, check: { state: 'passed', reasons: [] } },
    { recipient_id: 8, email: 'bo@harbor.example', subject: '', created_at: '', stale: true, check: null }], id);
  assert.match(box.textContent, /2 emails wait for you/);
  assert.match(box.textContent, /Passed the email check.*Out of date/);
  assert.deepEqual([...box.querySelectorAll('a')].map(a => a.getAttribute('href')), [`#/campaign/${id}/email/7`, `#/campaign/${id}/email/8`]);
  const quiet = { status: 'sending', counts: {}, edits_waiting: 0 };
  assert.equal(p.ctx.campaignNeedsAttention(quiet), false);
  assert.equal(p.ctx.campaignNeedsAttention({ ...quiet, edits_waiting: 1 }), true);
  p.close();
});
