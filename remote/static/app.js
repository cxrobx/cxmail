"use strict";
// CXMail Remote. Plain JS, no build step.
// Routes: #/ (list), #/m/<acct>/<folder>/<uid> (reader), #/send/<acct>/<folder>/<uid> (review & send).

const $ = (s) => document.querySelector(s);
// Inbox chips. The bottom tabs pick the section; chips only show on Inbox.
const CHIPS = [["primary", "Primary"], ["starred", "Starred"], ["updates", "Updates"], ["promotions", "Promotions"], ["social", "Social"], ["all", "All"]];
const CAMPAIGN_CHIPS = [["all", "All"], ["attention", "Needs review"], ["active", "Active"], ["paused", "Paused"], ["stopped", "Stopped"], ["completed", "Completed"]];
const TABS = [["inbox", "Inbox", "inbox"], ["unread", "Unread", "unread"], ["drafts", "Drafts", "drafts"], ["sent", "Sent", "send"], ["campaigns", "Campaigns", "campaign"], ["search", "Search", "search"]];
const TITLES = { inbox: "Inbox", unread: "Unread", drafts: "Drafts", sent: "Sent", campaigns: "Campaigns", search: "Search" };

// Lucide-style 24px stroke icons.
const ICONS = {
  inbox: '<path d="M22 12h-6l-2 3h-4l-2-3H2"/><path d="M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z"/>',
  unread: '<rect x="2" y="4" width="20" height="16" rx="2"/><path d="m22 7-10 6L2 7"/><circle cx="19" cy="5" r="3" fill="currentColor"/>',
  drafts: '<path d="M14.5 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7.5z"/><path d="M14 2v6h6"/><path d="M10 13h4M10 17h4"/>',
  campaign: '<path d="m3 11 18-5v12L3 14v-3z"/><path d="M11.6 16.8a3 3 0 1 1-5.8-1.6"/>',
  search: '<circle cx="11" cy="11" r="7"/><path d="m21 21-4.3-4.3"/>',
  compose: '<path d="M12 20h9"/><path d="M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4Z"/>',
  back: '<path d="m15 18-6-6 6-6"/>',
  archive: '<rect x="2" y="3" width="20" height="5" rx="1"/><path d="M4 8v11a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8"/><path d="M10 12h4"/>',
  star: '<path d="m12 2 3.1 6.3 6.9 1-5 4.9 1.2 6.8L12 17.8 5.8 21l1.2-6.8-5-4.9 6.9-1z"/>',
  starOn: '<path fill="currentColor" d="m12 2 3.1 6.3 6.9 1-5 4.9 1.2 6.8L12 17.8 5.8 21l1.2-6.8-5-4.9 6.9-1z"/>',
  mail: '<rect x="2" y="4" width="20" height="16" rx="2"/><path d="m22 7-10 6L2 7"/>',
  mailOpen: '<path d="M21.2 8.4c.5.38.8.97.8 1.6v10a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V10a2 2 0 0 1 .8-1.6l8-6a2 2 0 0 1 2.4 0l8 6Z"/><path d="m22 10-8.97 5.7a1.94 1.94 0 0 1-2.06 0L2 10"/>',
  folder: '<path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/>',
  reply: '<path d="m9 17-5-5 5-5"/><path d="M20 18v-2a4 4 0 0 0-4-4H4"/>',
  replyAll: '<path d="m7 17-5-5 5-5"/><path d="m12 17-5-5 5-5"/><path d="M22 18v-2a4 4 0 0 0-4-4H7"/>',
  trash: '<path d="M3 6h18"/><path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6"/><path d="M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"/><path d="M10 11v6M14 11v6"/>',
  sparkle: '<path d="M9.94 15.5A2 2 0 0 0 8.5 14.06l-6.13-1.58a.5.5 0 0 1 0-.96L8.5 9.94A2 2 0 0 0 9.94 8.5l1.58-6.13a.5.5 0 0 1 .96 0L14.06 8.5A2 2 0 0 0 15.5 9.94l6.13 1.58a.5.5 0 0 1 0 .96L15.5 14.06a2 2 0 0 0-1.44 1.44l-1.58 6.13a.5.5 0 0 1-.96 0z"/>',
  send: '<path d="m22 2-7 20-4-9-9-4Z"/><path d="M22 2 11 13"/>',
  chat: '<path d="M7.9 20A9 9 0 1 0 4 16.1L2 22Z"/>',
  up: '<path d="M12 19V5"/><path d="m5 12 7-7 7 7"/>',
  stop: '<rect x="6" y="6" width="12" height="12" rx="2" fill="currentColor"/>',
  pause: '<rect x="6" y="4" width="4" height="16"/><rect x="14" y="4" width="4" height="16"/>',
  check: '<path d="M20 6 9 17l-5-5"/>',
};
function icon(name) {
  const s = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  s.setAttribute("viewBox", "0 0 24 24"); s.setAttribute("fill", "none"); s.setAttribute("stroke", "currentColor");
  s.setAttribute("stroke-width", "2"); s.setAttribute("stroke-linecap", "round"); s.setAttribute("stroke-linejoin", "round");
  s.setAttribute("aria-hidden", "true");
  s.innerHTML = ICONS[name] || "";
  return s;
}

const state = { tab: "inbox", chip: "primary", account: "", q: "", rows: [], accounts: [], done: false, loading: false, current: null, seq: 0, campaigns: [], campaignFilter: "all", campaignBadge: 0, campaignSettings: null };
try {
  state.chip = localStorage.getItem("cxr.chip") || "primary";
  state.account = localStorage.getItem("cxr.acct") || "";
  state.tab = localStorage.getItem("cxr.tab") || "inbox";
  if (state.tab === "search" || state.tab === "new") state.tab = "inbox";
} catch (e) {}

// ─── helpers ─────────────────────────────────────────────
function h(tag, attrs, ...kids) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs || {})) {
    if (k === "class") el.className = v;
    else if (k.startsWith("on")) el.addEventListener(k.slice(2), v);
    else if (v !== false && v != null) el.setAttribute(k, v === true ? "" : v);
  }
  for (const k of kids.flat()) if (k != null && k !== false) el.append(k.nodeType ? k : String(k));
  return el;
}
async function api(path, body) {
  const opt = body ? { method: "POST", headers: { "Content-Type": "application/json", "X-CXMail-Remote": "1" }, body: JSON.stringify(body) } : {};
  const r = await fetch(path, opt);
  let data = null;
  try { data = await r.json(); } catch (e) {}
  if (!r.ok) throw new Error((data && data.error) || ("HTTP " + r.status));
  return data;
}
let toastT;
function toast(msg, ms) {
  const t = $("#toast"); t.textContent = msg; t.classList.add("show");
  clearTimeout(toastT); toastT = setTimeout(() => t.classList.remove("show"), ms || 2600);
}
function haptic() { try { navigator.vibrate && navigator.vibrate(10); } catch (e) {} }
function when(iso) {
  const d = new Date(iso), now = new Date();
  if (d.toDateString() === now.toDateString()) return d.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
  const days = (now - d) / 864e5;
  if (days < 6) return d.toLocaleDateString([], { weekday: "short" });
  if (d.getFullYear() === now.getFullYear()) return d.toLocaleDateString([], { month: "short", day: "numeric" });
  return d.toLocaleDateString([], { year: "2-digit", month: "numeric", day: "numeric" });
}
const who = (m) => (state.tab === "sent" && m.recipients && m.recipients.length ? "To: " + m.recipients.join(", ") : null) || m.from_name || m.from_email || "(unknown)";
const fmtAddr = (a) => (a.name ? a.name + " <" + a.email + ">" : a.email);
const refQ = (m) => "account=" + encodeURIComponent(m.account) + "&folder=" + encodeURIComponent(m.folder) + "&uid=" + m.uid;
const route = (m) => (m.draft ? "#/send/" : "#/m/") + encodeURIComponent(m.account) + "/" + encodeURIComponent(m.folder) + "/" + m.uid;
const sameMsg = (a, b) => a && b && a.account === b.account && a.folder === b.folder && a.uid === b.uid;
function save() { try { localStorage.setItem("cxr.chip", state.chip); localStorage.setItem("cxr.acct", state.account); localStorage.setItem("cxr.tab", state.tab); } catch (e) {} }

// ─── chrome: tab bar, chips, title ───────────────────────
function renderChrome() {
  const bar = $("#tabbar"); bar.replaceChildren();
  for (const [id, label, ic] of TABS) {
    const badge = id === "campaigns" && state.campaignBadge > 0 ? h("span", { class: "badge" }, String(state.campaignBadge)) : null;
    const b = h("button", { class: "tbtn", "aria-current": state.tab === id ? "page" : false, onclick: () => selectTab(id) }, icon(ic), label, badge);
    bar.append(b);
  }
  $("#title").textContent = TITLES[state.tab] || "Inbox";
  const isCamp = state.tab === "campaigns";
  $("#acct").style.display = isCamp ? "none" : "";
  $(".searchrow").style.display = isCamp ? "none" : "";
  const chips = $("#chips"); chips.replaceChildren();
  if (isCamp) {
    chips.style.display = "";
    for (const [id, label] of CAMPAIGN_CHIPS) {
      chips.append(h("button", { class: "chip", "aria-pressed": String(state.campaignFilter === id), onclick: () => { state.campaignFilter = id; renderChrome(); renderCampaignList(); } }, label));
    }
  } else {
    chips.style.display = state.tab === "inbox" && !state.q ? "" : "none";
    for (const [id, label] of CHIPS) {
      chips.append(h("button", { class: "chip", "aria-pressed": String(state.chip === id), onclick: () => { state.chip = id; save(); load(true); } }, label));
    }
  }
}
function selectTab(id) {
  haptic();
  if (id === "new") return openDraft(null);
  if (location.hash && location.hash !== "#/") location.hash = "#/";
  if (id === "search") {
    state.tab = "search"; renderChrome(); window.scrollTo(0, 0);
    const q = $("#q"); q.focus();
    if (!state.q) { state.rows = []; renderList(); }
    return;
  }
  const again = state.tab === id;
  state.tab = id; state.q = ""; $("#q").value = ""; save();
  if (again) window.scrollTo({ top: 0, behavior: "smooth" });
  load(true);
}
function currentView() {
  if (state.tab === "unread") return "unread";
  if (state.tab === "drafts") return "drafts";
  if (state.tab === "sent") return "sent";
  return state.chip;
}

// ─── list ────────────────────────────────────────────────
function renderList(err) {
  const box = $("#rows"); box.replaceChildren();
  if (err) box.append(h("div", { class: "banner" }, err));
  if (!state.rows.length && !state.loading && !err) {
    box.append(h("div", { class: "empty" }, state.tab === "search" && !state.q ? "Search every account." : state.q ? "No matches." : "Nothing here."));
  }
  for (const m of state.rows) box.append(rowEl(m));
  if (state.loading) box.append(h("div", { class: "status" }, "Loading…"));
  else if (state.rows.length && !state.done) box.append(h("button", { class: "more", onclick: () => load(false) }, "Load more"));
}
function rowEl(m) {
  const a = h("a", { class: "msg" + (m.read ? "" : " unread"), href: route(m) },
    h("div", { class: "top" }, h("span", { class: "dot" }), h("span", { class: "from" }, m.draft ? "Draft" : who(m)),
      m.starred ? h("span", { class: "star", "aria-label": "starred" }, "★") : null,
      m.attachments ? h("span", { "aria-label": "has attachments" }, "📎") : null,
      h("span", { class: "date" }, when(m.date))),
    h("div", { class: "subj" }, m.subject),
    h("div", { class: "snip" }, m.snippet));
  longPress(a, () => openMenu(m));
  return a;
}

async function load(reset) {
  if (state.tab === "campaigns") return loadCampaigns();
  const seq = ++state.seq;
  if (reset) { state.rows = []; state.done = false; }
  state.loading = true; renderChrome(); renderList();
  const p = new URLSearchParams();
  const view = currentView();
  if (state.q) p.set("q", state.q); else p.set("view", view);
  if (state.account) p.set("account", state.account);
  if (!reset && state.rows.length) p.set("before", state.rows[state.rows.length - 1].date);
  let err = null;
  try {
    if (state.tab === "search" && !state.q) { state.loading = false; renderList(); return; }
    const rows = await api((!state.q && view === "drafts" ? "/api/drafts?" : "/api/messages?") + p);
    if (seq !== state.seq) return; // a newer load won
    state.rows = reset ? rows : state.rows.concat(rows);
    state.done = rows.length < 50;
  } catch (e) { if (seq !== state.seq) return; err = e.message; }
  state.loading = false; renderList(err);
}

// ─── long press → action menu ────────────────────────────
// Touch: hold 450 ms without moving. Mouse: right-click. Either way the tap
// that ends the hold must not also open the message.
function longPress(el, fire) {
  let t = null, x = 0, y = 0, fired = false;
  const cancel = () => { clearTimeout(t); t = null; el.classList.remove("pressing"); };
  el.addEventListener("touchstart", (e) => {
    fired = false; x = e.touches[0].clientX; y = e.touches[0].clientY;
    el.classList.add("pressing");
    t = setTimeout(() => { fired = true; el.classList.remove("pressing"); haptic(); fire(); }, 450);
  }, { passive: true });
  el.addEventListener("touchmove", (e) => {
    if (Math.abs(e.touches[0].clientX - x) > 8 || Math.abs(e.touches[0].clientY - y) > 8) cancel();
  }, { passive: true });
  el.addEventListener("touchend", (e) => { cancel(); if (fired) e.preventDefault(); });
  el.addEventListener("touchcancel", cancel);
  el.addEventListener("click", (e) => { if (fired) { e.preventDefault(); fired = false; } });
  el.addEventListener("contextmenu", (e) => { e.preventDefault(); cancel(); fire(); });
}

function menuItem(ic, label, onclick, cls) {
  return h("button", { class: "mi" + (cls ? " " + cls : ""), onclick: () => { closeSheets(); onclick(); } }, icon(ic), label);
}
function openMenu(m) {
  try { getSelection().removeAllRanges(); } catch {}
  const box = $("#menu");
  const multi = m.to ? m.to.length + m.cc.length > 1 : true;
  box.replaceChildren(...[
    h("div", { class: "peek" }, h("div", { class: "from" }, m.draft ? "Draft" : who(m)), h("div", { class: "subj" }, m.subject)),
    m.draft ? null : menuItem("sparkle", "Open in Session", () => openInSession(m), "claude"),
    m.draft ? null : menuItem("chat", "Ask in Chat", () => askInChat(m), "claude"),
    m.draft ? null : h("div", { class: "msep" }),
    m.draft ? menuItem("send", "Review & send", () => { location.hash = route(m); }) : null,
    m.draft ? null : menuItem("reply", "Reply", () => replyTo(m, "reply")),
    m.draft || !multi ? null : menuItem("replyAll", "Reply all", () => replyTo(m, "all")),
    m.draft ? null : menuItem("archive", "Archive", () => act("archive", m)),
    m.draft ? null : menuItem(m.starred ? "starOn" : "star", m.starred ? "Unstar" : "Star", () => act(m.starred ? "unstar" : "star", m)),
    m.draft ? null : menuItem(m.read ? "mail" : "mailOpen", m.read ? "Mark unread" : "Mark read", () => act(m.read ? "unread" : "read", m)),
    m.draft ? null : menuItem("folder", "Move to…", () => openMove(m)),
    h("div", { class: "msep" }),
    menuItem("trash", "Move to Trash", () => act("trash", m), "danger"),
  ].filter(Boolean));
  $("#menuSheet").classList.add("open");
}

// ─── reader ──────────────────────────────────────────────
async function openMessage(account, folder, uid) {
  document.body.classList.add("reading");
  const box = $("#reader");
  box.replaceChildren(navbar(""), h("div", { class: "status" }, "Opening…"));
  window.scrollTo(0, 0);
  let m;
  try { m = await api("/api/message?account=" + encodeURIComponent(account) + "&folder=" + encodeURIComponent(folder) + "&uid=" + uid); }
  catch (e) { box.replaceChildren(navbar(""), h("div", { class: "banner" }, e.message)); return; }
  state.current = m;
  renderReader(m, m.image_policy?.auto_load ? "auto" : false);
  if (!m.read) {
    m.read = true; patchRow(m, { read: true });
    api("/api/action", { action: "read", account: m.account, folder: m.folder, uid: m.uid }).catch(() => {});
  }
}
function goBack() { if (history.length > 1) history.back(); else location.hash = "#/"; }
function navbar(right) {
  return h("div", { class: "navbar" },
    h("button", { class: "back", onclick: goBack, "aria-label": "Back" }, icon("back"), TITLES[state.tab] || "Inbox"),
    right ? h("span", { class: "meta" }, right) : null);
}
function tool(ic, label, onclick, disabled) {
  return h("button", { onclick, disabled: !!disabled, "aria-label": label }, icon(ic), label);
}

function renderReader(m, images) {
  const box = $("#reader");
  const acct = (state.accounts.find((a) => a.id === m.account) || {}).email || "";
  const parts = [navbar(acct),
    h("div", { class: "rmeta" },
      h("h1", {}, m.subject),
      h("div", { class: "meta" }, h("b", {}, who(m)), m.from_name ? " <" + m.from_email + ">" : ""),
      h("div", { class: "meta" }, new Date(m.date).toLocaleString()),
      m.to.length ? h("div", { class: "meta" }, "To: ", m.to.map(fmtAddr).join(", ")) : null,
      m.cc.length ? h("div", { class: "meta" }, "Cc: ", m.cc.map(fmtAddr).join(", ")) : null)];
  if (m.image_policy) {
    const auth = m.image_policy.authentication;
    const label = auth.status === "passed" ? "Domain authenticated" : auth.status === "failed" ? "Domain authentication failed" : "Sender authentication unavailable";
    parts.push(h("div", { class: "meta", title: auth.explanation }, label + (auth.domain ? ": " + auth.domain : "")));
  }
  if (m.has_html) {
    const p = m.image_policy;
    if (p?.has_remote_images) parts.push(h("div", { class: "imgnote" },
      h("button", { disabled: !p.sender_trusted && (p.authentication.status !== "passed" || p.suspicious), onclick: async () => {
        try {
          m.image_policy = await api("/api/image-trust", { account: m.account, folder: m.folder, uid: m.uid, trusted: !p.sender_trusted });
          renderReader(m, m.image_policy.auto_load ? "auto" : false);
        } catch (e) { toast(e.message); }
      } }, p.sender_trusted ? "Stop trusting this sender" : "Always trust this sender")));
    if (!images) parts.push(h("div", { class: "imgnote" }, "Remote images are blocked. ", h("button", { onclick: () => renderReader(m, true) }, "Show images")));
    const f = h("iframe", { class: "body", title: "Message body", sandbox: "allow-same-origin allow-popups allow-popups-to-escape-sandbox",
      referrerpolicy: "no-referrer", src: "/api/body?" + refQ(m) + (images ? "&images=" + (images === "auto" ? "auto" : "1") : "") });
    f.addEventListener("load", () => {
      try { const d = f.contentDocument; f.style.height = Math.max(200, d.documentElement.scrollHeight) + "px"; } catch (e) { f.style.height = "70vh"; }
    });
    parts.push(f);
  } else {
    parts.push(h("pre", { class: "body" }, m.plain_text || "(no body)"));
  }
  if (m.attachment_names.length) parts.push(h("div", { class: "attach" }, "📎 ", m.attachment_names.join(", "), " (open on the Mac)"));
  if (m.thread.length) {
    parts.push(h("div", { class: "thread" }, h("h2", {}, "In this conversation"), m.thread.map(rowEl)));
  }
  const multi = m.to.length + m.cc.length > 1;
  parts.push(h("nav", { class: "toolbar", "aria-label": "Message actions" },
    tool("archive", "Archive", () => act("archive", m)),
    tool(m.starred ? "starOn" : "star", m.starred ? "Unstar" : "Star", () => act(m.starred ? "unstar" : "star", m)),
    tool("folder", "Move", () => openMove(m)),
    tool("sparkle", "Chat", () => chatChoice(m)),
    tool(multi ? "replyAll" : "reply", "Reply", () => (multi ? openMenuReply(m) : replyTo(m, "reply")))));
  box.replaceChildren(...parts);
}
function openMenuReply(m) {
  const box = $("#menu");
  box.replaceChildren(h("div", { class: "peek" }, h("div", { class: "from" }, "Reply to"), h("div", { class: "subj" }, m.subject)),
    menuItem("reply", "Reply to " + who(m), () => replyTo(m, "reply")),
    menuItem("replyAll", "Reply all", () => replyTo(m, "all")));
  $("#menuSheet").classList.add("open");
}

function patchRow(m, fields) {
  for (const r of state.rows) if (sameMsg(r, m)) Object.assign(r, fields);
}
function dropRow(m) { state.rows = state.rows.filter((x) => !sameMsg(x, m)); }

const DONE = { archive: "Archived", trash: "Moved to Trash", star: "Starred", unstar: "Unstarred", read: "Marked read", unread: "Marked unread" };
async function act(action, m, extra) {
  try {
    await api("/api/action", Object.assign({ action, account: m.account, folder: m.folder, uid: m.uid }, extra || {}));
  } catch (e) { toast("Didn't work: " + e.message); return; }
  haptic();
  const reading = sameMsg(state.current, m);
  if (action === "archive" || action === "move" || action === "trash") {
    dropRow(m); toast(action === "move" ? "Moved to " + extra.to_folder : DONE[action]);
    if (reading) goBack(); else renderList();
  } else if (action === "star" || action === "unstar") {
    m.starred = action === "star"; patchRow(m, { starred: m.starred });
    if (reading) renderReader(m, false); else renderList();
    toast(DONE[action]);
  } else {
    m.read = action === "read"; patchRow(m, { read: m.read });
    toast(DONE[action]);
    if (reading && action === "unread") goBack(); else renderList();
  }
}

function chatChoice(m) {
  const box = $("#menu");
  box.replaceChildren(h("div", { class: "peek" }, h("div", { class: "from" }, "Chat"), h("div", { class: "subj" }, m.subject)),
    menuItem("chat", "Ask in Chat", () => askInChat(m), "claude"),
    menuItem("sparkle", "Open in Session", () => openInSession(m), "claude"));
  $("#menuSheet").classList.add("open");
}

// ─── Open in Session → a new session on the mini ────────────
async function openInSession(m) {
  toast("Opening a session…", 20000);
  try {
    const r = await api("/api/claude-thread", { account: m.account, folder: m.folder, uid: m.uid });
    if (r.url && r.url.startsWith("https://app.t3.codes/threads/")) { location.href = r.url; return; }
    if (r.harness === "herdr") { toast("Opened a session in Herdr on the mini.", 5000); return; }
    const where = r.mapped ? r.project.split("/").pop() : "home";
    toast("Started in T3 (" + where + "): " + r.title + ". Open the T3 app.", 5000);
  } catch (e) { toast("Couldn't start it: " + e.message, 5000); }
}

// ─── Chat ─────────────────────────────────────────
// The mini runs CXMail's own chat bridge (the desktop panel's launch and
// permission gate); this is the panel. Event handling mirrors the desktop's
// applyChatEvent (src/lib/chatEvents.ts).
const chat = { id: 0, seq: 0, items: [], alive: false, busy: false, polling: false, subject: "" };
let itemN = 0;
const nid = (p) => p + (++itemN);
const TOOL_NAMES = {
  search_emails: "Searching mail", read_email: "Reading an email", read_thread: "Reading the thread", read_email_source: "Reading headers",
  preview_email_html: "Previewing", resolve_project_repo: "Finding the project", compose_draft: "Writing a draft", edit_draft: "Editing the draft",
  list_calendar_events: "Checking the calendar", search_vault: "Searching notes", related_notes: "Finding related notes",
  file_task: "Filing a task", list_tasks: "Listing tasks", get_task: "Reading a task", search_tasks: "Searching tasks",
  Read: "Reading a file", Grep: "Searching files", Glob: "Listing files", Skill: "Using a skill",
};
function toolLabel(name) {
  const short = name.replace(/^mcp__[^_]+(?:_[^_]+)*?__/, "");
  return TOOL_NAMES[short] || short.replace(/_/g, " ");
}
function finishStreaming() {
  const last = chat.items[chat.items.length - 1];
  if (last && last.kind === "assistant" && last.streaming) last.streaming = false;
}
function applyEvent(ev) {
  const last = chat.items[chat.items.length - 1];
  switch (ev.type) {
    case "ready": chat.alive = true; break;
    case "text_delta":
      if (last && last.kind === "assistant" && last.streaming) last.text += ev.text;
      else chat.items.push({ kind: "assistant", id: nid("a"), text: ev.text, streaming: true });
      break;
    case "assistant_text":
      if (last && last.kind === "assistant" && last.streaming) { last.text = ev.text; last.streaming = false; }
      else chat.items.push({ kind: "assistant", id: nid("a"), text: ev.text, streaming: false });
      break;
    case "tool_use":
      finishStreaming();
      if (!chat.items.some((i) => i.kind === "tool" && i.id === ev.id))
        chat.items.push({ kind: "tool", id: ev.id, name: ev.name, input: ev.input, status: "running", result: null, open: false });
      break;
    case "tool_result":
      for (const i of chat.items) if (i.kind === "tool" && i.id === ev.tool_use_id) { i.status = ev.is_error ? "error" : "done"; i.result = ev.text; }
      break;
    case "permission_request":
      finishStreaming();
      chat.items.push({ kind: "permission", id: ev.request_id, toolName: ev.tool_name, displayName: ev.display_name, input: ev.input,
        context: ev.context || null, rememberable: ev.rememberable !== false, state: "pending" });
      haptic();
      break;
    case "turn_done":
      finishStreaming(); chat.busy = false;
      if (ev.is_error && ev.subtype !== "success") chat.items.push({ kind: "notice", id: nid("n"), text: turnError(ev.subtype), tone: "error" });
      break;
    case "notice": chat.items.push({ kind: "notice", id: nid("n"), text: ev.text, tone: "info" }); break;
    case "exited": {
      finishStreaming();
      for (const i of chat.items) if (i.kind === "permission" && i.state === "pending") i.state = "expired";
      const crashed = chat.alive && ev.code !== 0 && ev.code !== null && ev.code !== undefined;
      const tail = (ev.stderr_tail || "").trim().split("\n").slice(-3).join("\n");
      if (crashed) chat.items.push({ kind: "notice", id: nid("n"), text: "Chat stopped unexpectedly (exit " + ev.code + ")." + (tail ? "\n" + tail : ""), tone: "error" });
      chat.alive = false; chat.busy = false;
      break;
    }
  }
}
function turnError(subtype) {
  if (subtype === "error_max_turns") return "Chat hit its turn limit. Ask it to continue.";
  if (subtype === "error_during_execution") return "Something went wrong during that turn.";
  return "That turn ended with an error (" + subtype + ").";
}

// Minimal, safe formatting: **bold** and `code`, as DOM nodes, never HTML.
function richText(text) {
  const out = [];
  const re = /(\*\*[^*]+\*\*|`[^`]+`)/g;
  let at = 0, m;
  while ((m = re.exec(text))) {
    if (m.index > at) out.push(document.createTextNode(text.slice(at, m.index)));
    const tok = m[0];
    out.push(tok[0] === "`" ? h("code", {}, tok.slice(1, -1)) : h("b", {}, tok.slice(2, -2)));
    at = m.index + tok.length;
  }
  if (at < text.length) out.push(document.createTextNode(text.slice(at)));
  return out;
}

function permCard(p) {
  const ctx = p.context;
  const card = h("div", { class: "perm" },
    h("h4", {}, "Allow " + (p.displayName || toolLabel(p.toolName)) + "?"),
    ctx && ctx.account ? h("div", { class: "ctx" }, "Account: ", h("b", {}, ctx.account), ctx.folder ? " · " + ctx.folder : "") : null,
    ctx && ctx.messages && ctx.messages.length ? h("div", { class: "ctx" },
      ctx.messages.map((mm) => h("div", {}, "• ", h("b", {}, mm.subject), " from " + mm.from)),
      ctx.message_count > ctx.messages.length ? h("div", {}, "…and " + (ctx.message_count - ctx.messages.length) + " more") : null) : null,
    h("details", {}, h("summary", {}, "Details"), h("pre", {}, JSON.stringify(p.input, null, 2))));
  if (p.state === "pending") {
    const answer = async (allow, remember) => {
      try {
        await api("/api/chat/answer", { request_id: p.id, allow, remember });
        p.state = allow ? (remember ? "allowed-always" : "allowed") : "denied";
        if (allow) chat.busy = true;
      } catch (e) { toast(e.message); p.state = "expired"; }
      renderChat();
    };
    card.append(h("div", { class: "btns" },
      h("button", { class: "act primary", onclick: () => answer(true, false) }, "Allow"),
      p.rememberable ? h("button", { class: "act", onclick: () => answer(true, true) }, "Allow for this chat") : null,
      h("button", { class: "act", onclick: () => answer(false, false) }, "Deny")));
  } else {
    const said = { allowed: "Allowed", "allowed-always": "Allowed for this chat", denied: "Denied", expired: "No longer waiting" }[p.state];
    card.append(h("div", { class: "state" }, said));
  }
  return card;
}

function renderChat() {
  const log = $("#chatlog");
  const nearBottom = log.scrollHeight - log.scrollTop - log.clientHeight < 80;
  log.replaceChildren();
  if (!chat.items.length) {
    log.append(h("div", { class: "chatempty" }, h("b", {}, chat.subject ? "Ask about this email" : "Ask about your mail"),
      chat.subject ? "“" + chat.subject + "”. Chat can read it and the thread, search your mail and notes, and draft a reply. Anything that changes mail asks you first."
        : "It runs on the Mac mini with your CXMail tools. Search, summarize, draft replies. Anything that changes mail asks you first."));
  }
  for (const i of chat.items) {
    if (i.kind === "user") log.append(h("div", { class: "bub user" }, ...richText(i.text)));
    else if (i.kind === "assistant") log.append(h("div", { class: "bub assistant" + (i.streaming ? " streaming" : "") }, ...richText(i.text)));
    else if (i.kind === "tool") {
      const st = i.status === "running" ? "⏳" : i.status === "error" ? "⚠️" : "✓";
      log.append(h("div", { class: "toolline" }, h("span", { class: "st" }, st),
        h("div", {}, h("button", { onclick: () => { i.open = !i.open; renderChat(); } }, toolLabel(i.name)),
          i.open && i.result ? h("pre", {}, i.result) : null)));
    } else if (i.kind === "permission") log.append(permCard(i));
    else if (i.kind === "notice") log.append(h("div", { class: "notice" + (i.tone === "error" ? " error" : "") }, i.text));
  }
  if (nearBottom) log.scrollTop = log.scrollHeight;
  const sendBtn = $("#chatSend");
  sendBtn.replaceChildren(icon(chat.busy ? "stop" : "up"));
  sendBtn.classList.toggle("stop", chat.busy);
  sendBtn.setAttribute("aria-label", chat.busy ? "Stop" : "Send");
  $("#chatSub").textContent = chat.subject ? "About: " + chat.subject : chat.alive ? "Your mail, on the Mac mini" : "Not running";
  const fab = $("#chatfab");
  fab.classList.toggle("waiting", chat.items.some((i) => i.kind === "permission" && i.state === "pending"));
  fab.classList.toggle("busy", chat.busy);
}

async function pollChat() {
  if (chat.polling) return;
  chat.polling = true;
  try {
    while (chat.id) {
      let r;
      try { r = await api("/api/chat/events?chat=" + chat.id + "&after=" + chat.seq); }
      catch (e) { await new Promise((ok) => setTimeout(ok, 3000)); continue; }
      if (r.reset) { chat.alive = false; chat.busy = false; renderChat(); break; }
      for (const o of r.events) {
        if (o.event) applyEvent(o.event);
        else if (o.error) chat.items.push({ kind: "notice", id: nid("n"), text: o.error, tone: "error" });
      }
      chat.seq = r.seq;
      renderChat();
      if (!r.alive && !r.events.length) { chat.alive = false; chat.busy = false; renderChat(); break; }
    }
  } finally { chat.polling = false; }
}

async function startChat(m) {
  try {
    const r = await api("/api/chat/start", m ? { account: m.account, folder: m.folder, uid: m.uid } : {});
    Object.assign(chat, { id: r.chat, seq: 0, items: [], alive: true, busy: false, subject: m ? m.subject : "" });
    renderChat();
    pollChat();
    return true;
  } catch (e) { toast("Couldn't start the chat: " + e.message, 5000); return false; }
}
function openChat() {
  document.body.classList.add("chatting");
  renderChat();
  setTimeout(() => { const log = $("#chatlog"); log.scrollTop = log.scrollHeight; }, 0);
}
async function askInChat(m) {
  openChat();
  await startChat(m);
  $("#chatInput").focus();
}
$("#chatfab").addEventListener("click", async () => {
  haptic(); openChat();
  if (!chat.id || !chat.alive) await startChat(null);
});
$("#chatClose").addEventListener("click", () => { document.body.classList.remove("chatting"); $("#chatInput").blur(); });
$("#chatNew").addEventListener("click", async () => { haptic(); await startChat(null); $("#chatInput").focus(); });
$("#chatInput").addEventListener("input", (e) => { const t = e.target; t.style.height = "auto"; t.style.height = Math.min(140, t.scrollHeight) + "px"; });
$("#chatForm").addEventListener("submit", async (ev) => {
  ev.preventDefault();
  if (chat.busy) { api("/api/chat/interrupt", {}).catch(() => {}); return; }
  const input = $("#chatInput"); const text = input.value.trim();
  if (!text) return;
  if (!chat.id || !chat.alive) { if (!(await startChat(null))) return; }
  chat.items.push({ kind: "user", id: nid("u"), text }); chat.busy = true;
  input.value = ""; input.style.height = "";
  renderChat();
  const log = $("#chatlog"); log.scrollTop = log.scrollHeight;
  try { await api("/api/chat/send", { text }); }
  catch (e) { chat.busy = false; chat.items.push({ kind: "notice", id: nid("n"), text: "Not sent: " + e.message, tone: "error" }); renderChat(); }
});

// ─── review & send ───────────────────────────────────────
async function openReview(account, folder, uid) {
  document.body.classList.add("reading");
  const box = $("#reader");
  box.replaceChildren(navbar("Review"), h("div", { class: "status" }, "Fetching the draft from the server…"));
  window.scrollTo(0, 0);
  let p;
  try { p = await api("/api/draft-preview?account=" + encodeURIComponent(account) + "&folder=" + encodeURIComponent(folder) + "&uid=" + uid); }
  catch (e) { box.replaceChildren(navbar("Review"), h("div", { class: "banner" }, e.message)); return; }
  renderReview(p, false);
}

function rcptBlock(label, list, warn) {
  if (!list.length) return null;
  return h("div", { class: "rcpt" + (warn ? " warn" : "") }, h("span", { class: "rlabel" }, label),
    h("div", {}, list.map((a) => h("div", { class: "addr" }, a.name ? a.name + " " : "", h("b", {}, a.email)))));
}

function renderReview(p, images) {
  const box = $("#reader");
  const total = p.to.length + p.cc.length + p.bcc.length;
  let armed = false, armT;
  const send = h("button", { class: "sendbtn", disabled: !p.sendable }, icon("send"), "Send");
  const label = (t) => { send.replaceChildren(icon("send"), t); };
  send.addEventListener("click", async () => {
    if (!armed) {
      armed = true; haptic(); label("Tap again to send to " + total + (total === 1 ? " person" : " people"));
      send.classList.add("armed");
      armT = setTimeout(() => { armed = false; label("Send"); send.classList.remove("armed"); }, 4000);
      return;
    }
    clearTimeout(armT); send.disabled = true; label("Sending…");
    try {
      const r = await api("/api/send", { account: p.account_id, folder: p.folder, uid: p.uid, digest: p.digest });
      haptic(); toast(r.draft_removed ? "Sent" : (r.note || "Sent"));
      state.rows = []; location.hash = "#/";
    } catch (e) {
      send.disabled = false; label("Send"); send.classList.remove("armed"); armed = false;
      toast("Not sent: " + e.message, 5000);
    }
  });
  const parts = [navbar("Review before sending"),
    h("div", { class: "rmeta" },
      h("h1", {}, p.subject || "(no subject)"),
      h("div", { class: "rcpts" },
        rcptBlock("From", [p.from]),
        rcptBlock("To", p.to), rcptBlock("Cc", p.cc), rcptBlock("Bcc", p.bcc, true)),
      p.blocked_reason ? h("div", { class: "banner" }, p.blocked_reason) : null)];
  if (!images) parts.push(h("div", { class: "imgnote" }, "Remote images are blocked. ", h("button", { onclick: () => renderReview(p, true) }, "Show images")));
  const f = h("iframe", { class: "body", title: "Draft body", sandbox: "allow-same-origin allow-popups allow-popups-to-escape-sandbox", referrerpolicy: "no-referrer",
    src: "/api/draft-body?account=" + encodeURIComponent(p.account_id) + "&folder=" + encodeURIComponent(p.folder) + "&uid=" + p.uid + "&digest=" + p.digest + (images ? "&images=" + (images === "auto" ? "auto" : "1") : "") });
  f.addEventListener("load", () => { try { f.style.height = Math.max(200, f.contentDocument.documentElement.scrollHeight) + "px"; } catch (e) { f.style.height = "70vh"; } });
  parts.push(f);
  if (p.attachments.length) parts.push(h("div", { class: "attach" }, "📎 ", p.attachments.join(", ")));
  parts.push(h("nav", { class: "toolbar", "aria-label": "Send" }, send));
  box.replaceChildren(...parts);
}

// ─── move ────────────────────────────────────────────────
async function openMove(m) {
  const list = $("#folders");
  list.replaceChildren(h("div", { class: "status" }, "Loading folders…"));
  $("#moveSheet").classList.add("open");
  try {
    const fs = await api("/api/folders?account=" + encodeURIComponent(m.account));
    list.replaceChildren(...fs.filter((f) => f.name !== m.folder && f.type !== "drafts").map((f) =>
      h("button", { class: "folder", onclick: () => { closeSheets(); act("move", m, { to_folder: f.name }); } }, f.label)));
  } catch (e) { list.replaceChildren(h("div", { class: "banner" }, e.message)); }
}

// ─── drafts / compose ────────────────────────────────────
let draftCtx = null;
async function replyTo(m, kind) {
  // From the list the row has no recipients yet; load them first.
  if (!m.to) {
    try { m = await api("/api/message?" + refQ(m)); } catch (e) { toast(e.message); return; }
  }
  openDraft(kind, m);
}
function openDraft(kind, msg) {
  const m = kind ? (msg || state.current) : null;
  const sel = $("#dAcct"); sel.replaceChildren(...state.accounts.map((a) => h("option", { value: a.id }, a.email)));
  sel.value = m ? m.account : (state.account || (state.accounts[0] || {}).id || "");
  sel.disabled = !!m;
  let to = [], cc = [];
  if (m) {
    to = [m.from_email];
    if (kind === "all") {
      const me = (m.account_email || "").toLowerCase();
      cc = m.to.concat(m.cc).map((a) => a.email).filter((e) => e && e.toLowerCase() !== me && e.toLowerCase() !== (m.from_email || "").toLowerCase());
    }
  }
  $("#draftTitle").textContent = m ? (kind === "all" ? "Reply all" : "Reply") : "New message";
  $("#dTo").value = to.join(", ");
  $("#dCc").value = [...new Set(cc)].join(", ");
  $("#dSubj").value = m ? (/^re:/i.test(m.subject) ? m.subject : "Re: " + m.subject) : "";
  $("#dBody").value = "";
  draftCtx = m ? { folder: m.folder, uid: m.uid } : null;
  $("#draftSheet").classList.add("open");
  setTimeout(() => (m ? $("#dBody") : $("#dTo")).focus(), 50);
}
const splitAddrs = (s) => s.split(/[,;\s]+/).map((x) => x.trim()).filter(Boolean);
let draftThenReview = false;
$("#dReview").addEventListener("click", () => { draftThenReview = true; });
$("#dSave").addEventListener("click", () => { draftThenReview = false; });
$("#draftForm").addEventListener("submit", async (ev) => {
  ev.preventDefault();
  const review = draftThenReview;
  const btn = review ? $("#dReview") : $("#dSave"); const label = btn.textContent;
  btn.disabled = true; btn.textContent = "Saving…";
  try {
    const body = { account: $("#dAcct").value, to: splitAddrs($("#dTo").value), cc: splitAddrs($("#dCc").value),
      subject: $("#dSubj").value, body: $("#dBody").value };
    if (draftCtx) { body.reply_folder = draftCtx.folder; body.reply_uid = draftCtx.uid; }
    const res = await api("/api/draft", body);
    closeSheets();
    if (review && res.draft) location.hash = "#/send/" + encodeURIComponent(res.draft.account) + "/" + encodeURIComponent(res.draft.folder) + "/" + res.draft.uid;
    else toast(review ? "Saved to Drafts. Open it under Drafts to send." : "Saved to Drafts.");
  } catch (e) { toast("Not saved: " + e.message, 5000); }
  btn.disabled = false; btn.textContent = label;
});

function closeSheets() { document.querySelectorAll(".sheet").forEach((s) => s.classList.remove("open")); }
$("#dCancel").addEventListener("click", closeSheets);
$("#mCancel").addEventListener("click", closeSheets);
document.querySelectorAll(".sheet").forEach((s) => s.addEventListener("click", (e) => { if (e.target === s) closeSheets(); }));

// ─── gestures a Home Screen app loses from Safari ────────
// Edge swipe back: start within 24px of the left edge on a pushed screen.
(function edgeSwipe() {
  let sx = 0, sy = 0, on = false;
  const page = () => $("#reader");
  document.addEventListener("touchstart", (e) => {
    on = document.body.classList.contains("reading") && !document.body.classList.contains("chatting") && e.touches[0].clientX < 24;
    sx = e.touches[0].clientX; sy = e.touches[0].clientY;
  }, { passive: true });
  document.addEventListener("touchmove", (e) => {
    if (!on) return;
    const dx = e.touches[0].clientX - sx, dy = Math.abs(e.touches[0].clientY - sy);
    if (dy > 40 && dx < 30) { on = false; page().style.transform = ""; return; }
    page().style.transform = "translateX(" + Math.max(0, dx) + "px)";
  }, { passive: true });
  document.addEventListener("touchend", (e) => {
    if (!on) return; on = false;
    const dx = e.changedTouches[0].clientX - sx;
    page().style.transition = "transform .2s";
    page().style.transform = dx > 80 ? "translateX(100%)" : "";
    setTimeout(() => { page().style.transition = ""; page().style.transform = ""; if (dx > 80) goBack(); }, 200);
  });
})();

// Pull to refresh on the list, from the very top.
(function pullToRefresh() {
  const ptr = $("#ptr"); let sy = 0, pulling = false, dist = 0;
  document.addEventListener("touchstart", (e) => {
    pulling = !document.body.classList.contains("reading") && !document.body.classList.contains("chatting") && window.scrollY <= 0 && !$(".sheet.open");
    sy = e.touches[0].clientY; dist = 0;
  }, { passive: true });
  document.addEventListener("touchmove", (e) => {
    if (!pulling) return;
    dist = e.touches[0].clientY - sy;
    if (dist <= 0) { ptr.style.height = "0"; return; }
    ptr.style.transition = "none";
    ptr.style.height = Math.min(64, dist / 2.2) + "px";
    ptr.textContent = dist > 120 ? "Release to refresh" : "Pull to refresh";
  }, { passive: true });
  document.addEventListener("touchend", () => {
    if (!pulling) return; pulling = false;
    ptr.style.transition = ""; ptr.style.height = "0";
    if (dist > 120) { haptic(); load(true); }
  });
})();

// ─── campaigns ───────────────────────────────────────────
function campaignPill(c) {
  if (c.status === "paused" && c.pause_reason && /bounce|unsubscribe|stop_rule|rate|threshold/i.test(c.pause_reason)) {
    return ["Stopped by rule", "err"];
  }
  if (c.needs_reapproval || (c.status === "draft" && c.step_count > 0 && c.counts && c.counts.eligible > 0)) {
    return ["Needs approval", "warn"];
  }
  // Approved but waiting for its start date: a label on the status, not a status.
  if (c.scheduled && c.start_date) return ["Scheduled · " + fmtStartDate(c.start_date, true), "ok"];
  const map = {
    draft: ["Draft", ""],
    approved: ["Approved", "ok"],
    sending: ["Sending", "ok"],
    paused: ["Paused", "warn"],
    completed: ["Completed", "ok"],
    stopped: [campaignNeverSent(c) ? "Stopped · never sent" : "Stopped", ""],
  };
  return map[c.status] || [c.status, ""];
}
// Zero send rows in any status. An older helper without sends_total never claims it.
function campaignNeverSent(c) { return !!c.counts && c.counts.sends_total === 0; }
// A person may delete any campaign that never sent anything, unless it is mid-send.
function campaignDeletable(c) { return campaignNeverSent(c) && c.status !== "sending"; }
function campaignNeedsAttention(c) {
  const [lbl, tone] = campaignPill(c);
  return tone === "err" || lbl === "Needs approval" || c.edits_waiting > 0;
}
function updateCampaignBadge(list) {
  state.campaignBadge = list.filter(campaignNeedsAttention).length;
}
// A start date is a local calendar day (YYYY-MM-DD); build it as local time so
// it never shifts a day the way new Date("2026-12-14") (UTC midnight) can.
function parseStartDate(ymd) {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(ymd || "");
  return m ? new Date(+m[1], +m[2] - 1, +m[3]) : null;
}
function fmtStartDate(ymd, short) {
  const d = parseStartDate(ymd);
  if (!d) return ymd || "";
  return d.toLocaleDateString(undefined, short ? { month: "short", day: "numeric" } : { weekday: "short", month: "short", day: "numeric" });
}
function todayYmd() {
  const d = new Date();
  return d.getFullYear() + "-" + String(d.getMonth() + 1).padStart(2, "0") + "-" + String(d.getDate()).padStart(2, "0");
}
// The date can change until anything is sent; the server enforces the same rule.
function startDateEditable(c) {
  return c.status !== "completed" && c.status !== "stopped" && campaignNeverSent(c);
}
// Whether this campaign's emails print the postal address. An older helper
// doesn't send the field, and always prints it.
const showsAddress = (x) => x.show_postal_address !== false;
function mailingAddressSection(s) {
  const label = h("span", { class: "glabel", id: "mailing-address-label" }, "Show mailing address");
  const sw = h("button", { class: "switch", role: "switch", "aria-labelledby": "mailing-address-label" });
  const hint = h("div", { class: "meta", style: "margin-top:8px;font-size:12px" });
  const paint = () => {
    sw.setAttribute("aria-checked", String(showsAddress(s)));
    hint.textContent = (showsAddress(s) ? "Printed under the “no thanks” line." : "Hidden in this campaign’s emails. Your saved address isn’t deleted.")
      + " US law requires a mailing address in sales emails.";
  };
  sw.addEventListener("click", async () => {
    const show = !showsAddress(s);
    sw.setAttribute("aria-checked", String(show)); sw.disabled = true; haptic();
    try {
      const out = await api("/api/campaigns/mailing-address", { campaign_id: s.id, show });
      s.show_postal_address = out.summary.show_postal_address;
    } catch (e) { toast(e.message, 5000); }
    sw.disabled = false; paint();
  });
  paint();
  return h("div", { class: "csec" }, h("div", { class: "row", style: "justify-content:space-between;align-items:center;min-height:44px" }, label, sw), hint);
}
function startDateSection(s, reopen) {
  const has = !!s.start_date;
  const pending = !has || !s.counts || s.counts.sends_total === 0;
  const lead = has
    ? (s.scheduled ? "Starts " : (s.status === "draft" || s.needs_reapproval ? "Planned start " : "Start date ")) + fmtStartDate(s.start_date) + ", when the " + s.window_start_hour + ":00 window opens."
    : "Sends as soon as it's approved.";
  const kids = [h("h2", {}, "Start date"), h("div", { class: "meta" }, pending ? lead : "Started " + fmtStartDate(s.start_date) + ".")];
  if (startDateEditable(s)) {
    const input = h("input", { type: "date", min: todayYmd(), value: s.start_date || "", "aria-label": "Start date",
      style: "font:inherit;padding:8px 10px;border-radius:10px;border:1px solid var(--line);background:var(--bg);color:inherit;min-height:44px" });
    const save = h("button", { class: "cpill ok", style: "min-height:44px;padding:0 14px", disabled: true }, "Save");
    const clear = has ? h("button", { class: "cpill", style: "min-height:44px;padding:0 14px" }, "Clear") : null;
    const send = async (value) => {
      save.disabled = true; if (clear) clear.disabled = true;
      try {
        await api("/api/campaigns/start-date", { campaign_id: s.id, start_date: value });
        haptic(); toast(value ? "Starts " + fmtStartDate(value) : "Start date cleared");
        refreshCampaignBadge(); reopen();
      } catch (e) { toast(e.message, 5000); save.disabled = false; if (clear) clear.disabled = false; }
    };
    input.addEventListener("input", () => { save.disabled = !input.value || input.value === (s.start_date || ""); });
    save.addEventListener("click", () => send(input.value));
    if (clear) clear.addEventListener("click", () => send(null));
    kids.push(h("div", { class: "row", style: "gap:8px;margin-top:10px;flex-wrap:wrap;align-items:center" }, input, save, clear));
    kids.push(h("div", { class: "meta", style: "margin-top:8px;font-size:12px" },
      "Nothing sends before this day, even once approved. Changing it never needs re-approval."));
  }
  return h("div", { class: "csec" }, ...kids);
}
function fmtExpiry(iso) {
  const d = new Date(iso);
  return isNaN(d) ? iso : d.toLocaleDateString(undefined, { month: "short", day: "numeric", year: "numeric" });
}
function fmtWindow(c) {
  const names = { "1": "Mon", "2": "Tue", "3": "Wed", "4": "Thu", "5": "Fri", "6": "Sat", "7": "Sun" };
  const days = (c.window_days || "").split(",").filter(Boolean).map((d) => names[d.trim()] || d).join(", ");
  return (days || "Any day") + " · " + c.window_start_hour + ":00–" + c.window_end_hour + ":00";
}
function filterCampaigns(list) {
  const f = state.campaignFilter;
  if (f === "attention") return list.filter(campaignNeedsAttention);
  if (f === "active") return list.filter((c) => c.status === "approved" || c.status === "sending");
  if (f === "paused") return list.filter((c) => c.status === "paused");
  if (f === "stopped") return list.filter((c) => c.status === "stopped");
  if (f === "completed") return list.filter((c) => c.status === "completed");
  return list;
}
function renderCampaignList(err) {
  const box = $("#rows"); box.replaceChildren();
  if (err) box.append(h("div", { class: "banner" }, err));
  const cs = state.campaignSettings;
  const senders = cs ? cs.accounts.filter((a) => a.campaign_sender).length : null;
  const setupNote = !cs ? "Sending accounts and postal address"
    : (senders ? senders + (senders === 1 ? " sending account" : " sending accounts") : "No sending account yet")
      + " · " + (cs.postal_address ? "postal address set" : "postal address missing");
  box.append(h("a", { class: "msg", href: "#/campaign-settings" },
    h("div", { class: "top" },
      h("span", { class: "from", style: "font-weight:650" }, "Campaign settings"),
      cs && (!senders || !cs.postal_address) ? h("span", { class: "cpill warn" }, "Setup") : null),
    h("div", { class: "snip", style: "margin-top:4px" }, setupNote)));
  const shown = filterCampaigns(state.campaigns);
  if (!shown.length && !state.loading && !err) {
    box.append(h("div", { class: "empty" }, state.campaignFilter === "all" ? "No campaigns yet." : "No campaigns match this filter."));
  }
  for (const c of shown) {
    const [label, tone] = campaignPill(c);
    const cnt = c.counts || {};
    const stats = (c.start_date && !cnt.sends_sent ? "Starts " + fmtStartDate(c.start_date, true) + " · " : "")
      + (cnt.sends_sent || 0) + " sent · " + (cnt.eligible || 0) + " eligible"
      + (cnt.replied ? " · " + cnt.replied + " replied" : "")
      + (cnt.bounced ? " · " + cnt.bounced + " bounced" : "")
      + (c.edits_waiting ? " · " + editsWaiting(c.edits_waiting) : "");
    box.append(h("a", { class: "msg", href: "#/campaign/" + encodeURIComponent(c.id) },
      h("div", { class: "top" },
        h("span", { class: "from", style: "font-weight:650" }, c.name),
        h("span", { class: "cpill" + (tone ? " " + tone : "") }, label)),
      h("div", { class: "subj", style: "color:var(--mute);font-size:13.5px;margin-top:2px" }, c.sender_email + " · cap " + c.daily_cap + "/day"),
      h("div", { class: "snip", style: "margin-top:4px" }, stats)));
  }
  if (state.loading) box.append(h("div", { class: "status" }, "Loading campaigns…"));
}
async function loadCampaigns() {
  const seq = ++state.seq;
  state.loading = true; renderChrome(); renderCampaignList();
  let err = null;
  try {
    const [list, cs] = await Promise.all([api("/api/campaigns"), api("/api/campaign-settings").catch(() => null)]);
    if (seq !== state.seq) return;
    state.campaigns = Array.isArray(list) ? list : [];
    state.campaignSettings = cs && Array.isArray(cs.accounts) ? cs : null;
    updateCampaignBadge(state.campaigns);
  } catch (e) { if (seq !== state.seq) return; err = e.message; }
  state.loading = false; renderChrome(); renderCampaignList(err);
}
async function refreshCampaignBadge() {
  try {
    const list = await api("/api/campaigns");
    if (Array.isArray(list)) {
      state.campaigns = list;
      updateCampaignBadge(list);
      if (!document.body.classList.contains("reading")) renderChrome();
    }
  } catch (e) {}
}

async function openCampaignSettings() {
  document.body.classList.add("reading");
  const box = $("#reader");
  box.replaceChildren(navbar(), h("div", { class: "status" }, "Loading settings…"));
  window.scrollTo(0, 0);
  let cs;
  try { cs = await api("/api/campaign-settings"); }
  catch (e) { box.replaceChildren(navbar(), h("div", { class: "banner" }, e.message)); return; }
  state.campaignSettings = cs;
  renderCampaignSettings(cs);
}
function renderCampaignSettings(cs) {
  const box = $("#reader");
  const saved = () => (cs.postal_address || "");
  const saveBtn = h("button", { class: "navsave", disabled: true }, "Save");
  const nav = h("div", { class: "navbar" },
    h("button", { class: "back", onclick: goBack, "aria-label": "Back" }, icon("back"), TITLES[state.tab] || "Campaigns"),
    saveBtn);

  const rows = cs.accounts.map((a) => {
    const sw = h("button", { class: "switch", role: "switch", "aria-checked": String(!!a.campaign_sender), "aria-label": "Campaign sending for " + a.email });
    sw.addEventListener("click", async () => {
      const next = !a.campaign_sender;
      sw.setAttribute("aria-checked", String(next)); sw.disabled = true; haptic();
      try {
        const out = await api("/api/campaign-settings/sender", { account_id: a.id, enabled: next });
        a.campaign_sender = !!out.campaign_sender;
        toast(next ? "Campaign sending on" : (out.paused_campaigns ? "Sending off · " + out.paused_campaigns + " paused" : "Campaign sending off"));
      } catch (e) { toast(e.message, 4000); }
      sw.setAttribute("aria-checked", String(!!a.campaign_sender)); sw.disabled = false;
      state.campaignSettings = cs;
    });
    return h("div", { class: "grow" },
      h("span", { class: "gavatar", "aria-hidden": "true" }, (a.email || "?").charAt(0)),
      h("span", { class: "glabel" }, a.email), sw);
  });

  const ta = h("textarea", { class: "gfield", rows: "3", maxlength: "500", "aria-label": "Postal address",
    placeholder: "Street address\nCity, State ZIP", autocomplete: "street-address" });
  ta.value = saved();
  ta.addEventListener("input", () => { saveBtn.disabled = ta.value.trim() === saved(); });
  saveBtn.addEventListener("click", async () => {
    saveBtn.disabled = true; ta.blur();
    try {
      const out = await api("/api/campaign-settings/postal-address", { address: ta.value });
      cs.postal_address = out.postal_address; state.campaignSettings = cs;
      ta.value = saved(); haptic(); toast(out.postal_address ? "Address saved" : "Address cleared");
    } catch (e) { saveBtn.disabled = false; toast(e.message, 4000); }
  });

  box.replaceChildren(
    nav,
    h("h1", { class: "gtitle" }, "Campaign settings"),
    h("div", { class: "ghead" }, "Sending accounts"),
    h("div", { class: "group" }, ...rows),
    h("div", { class: "gfoot" }, "Only accounts switched on here can send campaigns. Each campaign still needs your approval."),
    h("div", { class: "ghead" }, "Postal address"),
    h("div", { class: "group" }, ta),
    h("div", { class: "gfoot" }, "Printed at the bottom of every campaign email. Required before you can approve one."));
}

// Says whether the reader has moved on, so a late answer never replaces another screen.
function newScreen() {
  const mine = state.screen = {}, here = location.hash;
  return () => state.screen !== mine || location.hash !== here;
}
async function openCampaign(id) {
  document.body.classList.add("reading");
  const box = $("#reader"), gone = newScreen();
  box.replaceChildren(navbar("Campaign"), h("div", { class: "status" }, "Loading campaign…"));
  window.scrollTo(0, 0);
  let d;
  try { d = await api("/api/campaign?id=" + encodeURIComponent(id)); }
  catch (e) { if (!gone()) box.replaceChildren(navbar("Campaign"), h("div", { class: "banner" }, e.message)); return; }
  if (!gone()) renderCampaignDetail(d);
}
function forecastLine(f) {
  return h("div", {class: f.before_expiry < f.remaining ? "banner warn" : "csec"},
    h("b", {}, "Estimated finish " + (f.finish || "undetermined")),
    h("div", {}, f.before_expiry + " of " + f.remaining + " emails before expiry. " +
      (f.before_expiry < f.remaining ? "Further approval needed. " : "") +
      f.sharing + " other campaigns share this mailbox. " + f.scheduled +
      " local windows, " + f.grouped + " district limits. Assumes no replies and timely renewals."));
}
const editsWaiting = (n) => n + " suggested edit" + (n === 1 ? "" : "s") + " waiting";
const emailRoute = (campaignId, rid) => "#/campaign/" + encodeURIComponent(campaignId) + "/email/" + rid;
const capital = (text) => text && text[0].toUpperCase() + text.slice(1);
const editLink = (campaignId, rid, email) =>
  h("a", { class: "cpill", href: emailRoute(campaignId, rid), "aria-label": "Edit the email to " + email }, "Edit");

// What the check said about one email, in a sentence.
function checkSentence(check) {
  if (!check) return "";
  const why = capital(check.reasons.join("; "));
  if (check.state === "passed") return "Passed the email check.";
  if (check.state === "allowed") return "You chose to send this anyway." + (why ? " " + why + "." : "");
  if (check.state === "held") return "Held by the email check, so it won’t send. " + why + ".";
  return "Not checked yet. It won’t send until it is.";
}
// Edits an agent suggested. Each of those emails waits for a person.
function suggestedEditsSection(edits, campaignId) {
  if (!edits || !edits.length) return null;
  return h("section", { class: "csec", "aria-label": "Suggested edits" },
    h("h2", {}, "Suggested edits"),
    h("b", {}, edits.length === 1 ? "1 email waits for you" : edits.length + " emails wait for you"),
    h("div", { class: "meta" }, edits.length === 1 ? "It won’t send until you decide. Everyone else’s email is unaffected."
      : "They won’t send until you decide. Everyone else’s email is unaffected."),
    ...edits.map((e) => h("div", { class: "crow", style: "align-items:flex-start" },
      h("div", { style: "min-width:0;overflow-wrap:anywhere" }, h("b", {}, e.subject || "The email changed since"),
        h("div", { class: "meta", style: "font-size:12px" }, e.email),
        h("div", { class: "meta", style: "font-size:12px" }, e.stale ? "Out of date" : checkSentence(e.check))),
      h("a", { class: "cpill warn", href: emailRoute(campaignId, e.recipient_id), "aria-label": "Review the edit to " + e.email }, "Review"))));
}

// What the owner's email check said about every email still to send. `reload`
// redraws the screen that asked, so the approval page stays the approval page.
function emailCheckSection(check, campaignId, reload) {
  if (!check || !(check.passed + check.emails.length)) return null;
  const stopped = check.held + check.unchecked, shown = 5;
  const counts = [[check.passed, "passed"], [check.held, "held"], [check.unchecked, "not checked yet"], [check.allowed, "sending anyway"]]
    .filter(([n]) => n > 0).map(([n, word]) => n + " " + word).join(" · ");
  const row = (e) => {
    let armed = false, timer;
    const reasons = e.reasons.join("; ");
    const why = [e.state === "allowed" ? "You chose to send this anyway." : null,
      e.state === "unchecked" && !e.reasons.length ? "Not checked yet" : null, reasons && reasons[0].toUpperCase() + reasons.slice(1)].filter(Boolean).join(" ");
    const btn = e.can_allow ? h("button", { class: "cpill", "aria-label": "Send anyway to " + e.email }, "Send anyway") : null;
    btn?.addEventListener("click", async () => {
      if (!armed) {
        armed = true; haptic(); btn.textContent = "Tap to confirm"; btn.classList.add("warn");
        timer = setTimeout(() => { armed = false; btn.textContent = "Send anyway"; btn.classList.remove("warn"); }, 4500);
        return;
      }
      clearTimeout(timer); btn.disabled = true;
      try {
        await api("/api/campaigns/send-anyway", { campaign_id: campaignId, recipient_id: e.recipient_id, content_sha256: e.content_sha256 });
        haptic(); toast("This email will send with the campaign"); reload();
      } catch (err) { toast(err.message, 5000); reload(); }
    });
    return h("div", { class: "crow", style: "align-items:flex-start" },
      h("div", { style: "min-width:0;overflow-wrap:anywhere" }, h("b", {}, e.subject || "No subject"),
        h("div", { class: "meta", style: "font-size:12px" }, e.email),
        h("div", { class: "meta", style: "font-size:12px" }, why)),
      h("div", { style: "display:grid;gap:6px;justify-items:end;flex:none" }, btn, editLink(campaignId, e.recipient_id, e.email)));
  };
  const more = check.emails.slice(shown);
  return h("section", { class: "csec", "aria-label": "Email check" },
    h("h2", {}, "Email check"),
    h("b", {}, counts),
    stopped ? h("div", { class: "meta" }, (check.held ? "Held emails don’t send. " : "") +
      (check.unchecked ? "Emails not checked yet wait for the next check." : "")) : null,
    ...check.emails.slice(0, shown).map(row),
    more.length ? h("details", {}, h("summary", { style: "font-weight:600;cursor:pointer;padding-top:8px" }, "Show " + more.length + " more"), ...more.map(row)) : null);
}
function renderCampaignDetail(d) {
  const box = $("#reader"), gone = newScreen();
  const s = d.summary;
  const reopen = () => { if (!gone()) openCampaign(s.id); };
  const cnt = s.counts || {};
  const [pillLabel, pillTone] = campaignPill(s);
  const parts = [navbar(s.sender_email),
    h("div", { class: "rmeta" },
      campaignAppLink(),
      h("div", { class: "row", style: "justify-content:space-between;align-items:flex-start" },
        h("h1", { style: "margin:0" }, s.name),
        h("span", { class: "cpill" + (pillTone ? " " + pillTone : "") }, pillLabel)),
      h("div", { class: "meta", style: "margin-top:6px" }, "From ", h("b", {}, s.sender_email), " · cap ", s.daily_cap, "/day · gap ", s.min_gap_seconds, "–", s.max_gap_seconds, "s"),
      h("div", { class: "meta" }, "Window: ", fmtWindow(s), " · today ", cnt.sends_today_campaign || 0, " (", cnt.sends_today_account || 0, " on account)"))];

  if (s.pause_reason) {
    parts.push(h("div", { class: "banner" + (pillTone === "err" ? "" : " warn") }, "Paused: " + s.pause_reason));
  }
  if (s.needs_reapproval) {
    parts.push(h("div", { class: "banner warn" }, "Campaign changed after approval (" + (s.reapproval_kind || "update") + "). Review samples and fingerprints to re-approve."));
  }
  if (cnt.sends_unknown > 0) {
    parts.push(h("div", { class: "banner" }, cnt.sends_unknown + " send(s) ended in unknown delivery state and will not be retried automatically."));
  }

  parts.push(h("div", { class: "cstats" },
    h("div", { class: "cstat" }, h("b", {}, String(cnt.eligible || 0)), h("span", {}, "Eligible")),
    h("div", { class: "cstat" }, h("b", {}, String(cnt.sends_sent || 0)), h("span", {}, "Sent")),
    h("div", { class: "cstat" }, h("b", {}, String(cnt.replied || 0)), h("span", {}, "Replied")),
    h("div", { class: "cstat" }, h("b", {}, String(cnt.unsubscribed || 0)), h("span", {}, "Unsub")),
    h("div", { class: "cstat" }, h("b", {}, String(cnt.bounced || 0)), h("span", {}, "Bounced")),
    h("div", { class: "cstat" }, h("b", {}, String(cnt.excluded || 0)), h("span", {}, "Excluded"))));

  parts.push(suggestedEditsSection(d.edits, s.id));
  parts.push(emailCheckSection(d.email_check, s.id, reopen));
  if (d.performance) {
    if (d.performance.forecast.remaining) parts.push(forecastLine(d.performance.forecast));
    parts.push(h("div", {class:"csec"}, h("h2", {}, "Results by recipient"),
      ...Object.entries(d.performance.variants).map(([key, v]) => h("div", {class:"csample"},
        h("b",{},key), h("div",{},Object.entries(v).map(([metric,n]) => n+" "+metric).join(" · ")))),
      h("div",{class:"meta"},d.performance.health || "Authentication not checked")));
  }
  if (s.start_date || startDateEditable(s)) parts.push(startDateSection(s, reopen));
  if (s.status !== "completed" && s.status !== "stopped") parts.push(mailingAddressSection(s));

  // Steps
  parts.push(h("div", { class: "csec" },
    h("h2", {}, "Steps (" + d.steps.length + ")"),
    ...d.steps.map((st) => h("div", { class: "csample" },
      h("div", { class: "meta" }, h("b", {}, "Step " + st.step_order), st.step_order === 1 ? " · Initial" : " · +" + st.delay_days + "d follow-up"),
      st.subject_template ? h("div", { class: "meta" }, "Subject: ", h("b", {}, st.subject_template)) : h("div", { class: "meta" }, "Subject: (threaded reply)"),
      h("pre", {}, st.body_template)))));

  // Recipients, the first 40 open and the rest one tap away
  const rcpts = d.recipients || [];
  const ended = s.status === "stopped" || s.status === "completed";
  const rcpt = (r) => h("div", { class: "crow" },
    h("div", { style: "min-width:0;flex:1;overflow:hidden;text-overflow:ellipsis" }, r.email,
      r.exclude_reason ? h("div", { class: "meta", style: "font-size:12px" }, "Excluded: " + r.exclude_reason) : null),
    r.status === "pending" && !ended ? editLink(s.id, r.id, r.email) : null,
    h("span", { class: "cpill" + (r.status === "replied" || r.status === "done" ? " ok" : r.status === "bounced" || r.status === "unsubscribed" ? " err" : "") }, r.status));
  parts.push(h("div", { class: "csec" },
    h("h2", {}, "Recipients (" + rcpts.length + ")"),
    ...rcpts.slice(0, 40).map(rcpt),
    rcpts.length > 40 ? h("details", {},
      h("summary", { style: "font-weight:600;cursor:pointer;padding-top:8px" }, "Show " + (rcpts.length - 40) + " more"),
      ...rcpts.slice(40).map(rcpt)) : null));

  // Events
  const evs = d.events || [];
  if (evs.length) {
    parts.push(h("div", { class: "csec" },
      h("h2", {}, "Recent activity"),
      ...evs.slice(0, 20).map((ev) => h("div", { class: "crow" },
        h("div", {}, h("b", {}, ev.event_type), " ", h("span", { class: "meta" }, "(" + ev.actor + ")")),
        h("span", { class: "meta" }, when(ev.created_at))))));
  }

  // Bottom action toolbar
  const btns = [];
  const mode = campaignMode(s);
  const isActive = s.status === "approved" || s.status === "sending";
  if (mode === "approve") {
    btns.push(h("button", { class: "sendbtn", onclick: () => { location.hash = "#/campaign/" + encodeURIComponent(s.id) + "/approve"; } },
      icon("check"), s.latest_approval ? "Review & re-approve" : "Review & approve"));
  } else if (mode === "resume") {
    btns.push(h("button", { class: "sendbtn", onclick: () => { location.hash = "#/campaign/" + encodeURIComponent(s.id) + "/resume"; } },
      icon("check"), "Review & resume"));
  }
  if (isActive) {
    btns.push(tool("pause", "Pause", async () => {
      try {
        await api("/api/campaigns/pause", { campaign_id: s.id, reason: "remote_pause" });
        haptic(); toast("Campaign paused"); refreshCampaignBadge(); reopen();
      } catch (e) { toast(e.message, 5000); }
    }));
  }
  if (s.status !== "completed" && s.status !== "stopped") {
    let stopArmed = false, stopT;
    const stopBtn = tool("stop", "Stop", async () => {
      if (!stopArmed) {
        stopArmed = true; haptic(); toast("Tap Stop again to permanently end this campaign", 3500);
        stopT = setTimeout(() => { stopArmed = false; }, 4000);
        return;
      }
      clearTimeout(stopT);
      try {
        await api("/api/campaigns/stop", { campaign_id: s.id });
        haptic(); toast("Campaign stopped"); refreshCampaignBadge(); reopen();
      } catch (e) { toast(e.message, 5000); }
    });
    btns.push(stopBtn);
  }
  if (campaignDeletable(s)) {
    let delArmed = false, delT;
    btns.push(tool("trash", "Delete", async () => {
      if (!delArmed) {
        delArmed = true; haptic();
        toast("Delete this campaign? It never sent anything, so nothing is lost but the draft. Tap Delete again to confirm.", 4500);
        delT = setTimeout(() => { delArmed = false; }, 5000);
        return;
      }
      clearTimeout(delT);
      try {
        await api("/api/campaigns/delete", { campaign_id: s.id });
        haptic(); toast("Campaign deleted");
        state.campaigns = state.campaigns.filter((c) => c.id !== s.id);
        updateCampaignBadge(state.campaigns); renderChrome();
        if (!gone()) location.hash = "#/";
      } catch (e) { toast(e.message, 5000); }
    }));
  }
  if (btns.length) parts.push(h("nav", { class: "toolbar", "aria-label": "Campaign actions" }, ...btns));
  box.replaceChildren(...parts.filter(Boolean));
}

// Approve a draft, or one that changed or whose approval ran out. Resume one that was
// paused on an approval that still holds: the mini refuses anything else.
function campaignMode(s) {
  if (s.status === "draft" || s.needs_reapproval) return "approve";
  if (s.status !== "paused") return null;
  const held = s.latest_approval, reason = s.pause_reason;
  return held && reason !== "approval_expired" && reason !== "fingerprint_mismatch"
    && Date.parse(held.expires_at) > Date.now() ? "resume" : "approve";
}

async function openCampaignApproval(id) {
  document.body.classList.add("reading");
  const box = $("#reader"), gone = newScreen();
  const title = "Review campaign", fail = (text) => { if (!gone()) box.replaceChildren(navbar(title), h("div", { class: "banner" }, text)); };
  box.replaceChildren(navbar(title), h("div", { class: "status" }, "Rendering approval preview…"));
  window.scrollTo(0, 0);
  let p, d;
  const q = "?id=" + encodeURIComponent(id);
  try { [p, d] = await Promise.all([api("/api/campaign-preview" + q + "&samples=3"), api("/api/campaign" + q)]); }
  catch (e) { return fail(e.message); }
  // What it asks comes from the campaign as it is now, not from the page that led here.
  const mode = campaignMode(d.summary);
  if (["steps_sha256", "list_sha256", "terms_sha256"].some((k) => p[k] !== d[k])) return fail("This campaign is changing. Open it again.");
  if (!mode) return fail("Nothing to approve. This campaign is " + d.summary.status + ".");
  if (!gone()) renderCampaignApproval(p, d, mode);
}

function renderCampaignApproval(p, d, mode) {
  const s = d.summary;
  const box = $("#reader"), gone = newScreen();
  const isResume = mode === "resume";
  const blocked = (p.blockers || []).length > 0;
  const parts = [navbar(isResume ? "Confirm resume" : "Confirm approval"),
    h("div", { class: "rmeta" },
      campaignAppLink(),
      h("h1", {}, p.campaign_name),
      h("div", { class: "meta" }, "From ", h("b", {}, [p.sender_display_name,p.sender_email].filter(Boolean).join(" · ")), " · ", p.eligible_count, " eligible", p.delta_new_count ? " (" + p.delta_new_count + " new)" : ""),
      h("div", { class: "meta" }, "Cap ", p.daily_cap, "/day (today ", p.sends_today_account, ") · gap ", p.min_gap_seconds, "–", p.max_gap_seconds, "s · ", fmtWindow(p)),
      h("div", { class: "meta" }, "Starts: ", h("b", {}, p.start_date ? fmtStartDate(p.start_date) + ", " + p.window_start_hour + ":00" : "as soon as you " + (isResume ? "resume" : "approve"))),
      // Resuming keeps the approval it has. It isn't renewed.
      isResume ? h("div", { class: "meta" }, "Approval expires ", fmtExpiry(s.latest_approval.expires_at))
        : h("div", { class: "meta" }, "Approval valid ", p.approval_ttl_days, " days", p.start_date ? " from the start date" : "", " (expires ", fmtExpiry(p.estimated_expiry), ")"),
      p.postal_address ? h("div", { class: "meta" }, "Mailing address: ", showsAddress(p) ? p.postal_address : "hidden in this campaign") : null)];

  if (s.status === "paused") parts.push(h("div", { class: "banner warn" }, "Paused: " + (s.pause_reason || "by hand") + ". This starts it again."));
  if (blocked) {
    parts.push(h("div", { class: "banner" },
      h("b", {}, "Cannot " + (isResume ? "resume" : "approve") + " yet:"),
      ...p.blockers.map((b) => h("div", { style: "margin-top:4px" }, "• " + b))));
  }

  parts.push(emailCheckSection(p.email_check, p.campaign_id, () => { if (!gone()) openCampaignApproval(p.campaign_id); }));
  if (p.forecast?.remaining) parts.push(forecastLine(p.forecast));
  // Render every variant.
  parts.push(h("div", { class: "csec" },
    h("h2", {}, "Rendered samples (" + (p.samples || []).length + ")"),
    ...(p.samples || []).map((sample) => h("div", { class: "csample" },
      h("div", { class: "meta" }, h("b", {}, sample.label || "Sample"), " — ", sample.email),
      ...(sample.steps || []).map((st) => h("div", { style: "margin-top:8px;padding-top:8px;border-top:1px solid var(--line)" },
        h("div", { class: "meta" }, h("b", {}, "Step " + st.step_order + ": "), st.subject),
        h("pre", {}, st.body_plain)))))));

  // Everyone it is about to go to, so a list that changed since the last page is seen here.
  // One the check holds, or with an edit waiting, is approved with the rest but doesn't send yet.
  // The check comes from the same read as the counts above.
  const waiting = (d.recipients || []).filter((r) => r.status === "pending");
  const held = new Set([...(d.edits || []), ...(p.email_check?.emails || []).filter((e) => e.state !== "allowed")].map((e) => e.recipient_id));
  const row = (r) => h("div", { class: "crow" }, h("div", { style: "min-width:0;flex:1;overflow:hidden;text-overflow:ellipsis" }, r.email),
    s.latest_approval && !r.approved_at ? h("span", { class: "cpill" }, "new") : null);
  for (const [title, to] of [["First email goes to", waiting.filter((r) => !held.has(r.id))], ["On hold, won’t send yet", waiting.filter((r) => held.has(r.id))]])
    if (to.length) parts.push(h("div", { class: "csec" },
      h("h2", {}, title + " (" + to.length + ")"),
      ...to.slice(0, 40).map(row),
      to.length > 40 ? h("details", {},
        h("summary", { style: "font-weight:600;cursor:pointer;padding-top:8px" }, "Show " + (to.length - 40) + " more"),
        ...to.slice(40).map(row)) : null));

  // Exclusions
  if (p.excluded_total > 0) {
    parts.push(h("div", { class: "csec" },
      h("details", {},
        h("summary", { style: "font-weight:600;cursor:pointer" }, p.excluded_total + " excluded recipient(s)"),
        ...(p.exclusions || []).map((g) => h("div", { style: "margin-top:8px" },
          h("div", { class: "meta" }, h("b", {}, g.reason), " (" + g.count + ")"),
          h("div", { class: "meta", style: "font-size:12px" }, (g.emails || []).slice(0, 15).join(", ")))))));
  }

  // Raw steps + Fingerprints bound to approval
  parts.push(h("div", { class: "csec" },
    h("h2", {}, "Bound SHA-256 fingerprints"),
    h("div", { class: "meta" }, "steps_sha256"),
    h("div", { class: "cfp" }, p.steps_sha256),
    h("div", { class: "meta", style: "margin-top:8px" }, "list_sha256"),
    h("div", { class: "cfp" }, p.list_sha256)));

  let armed = false, armT;
  const actionLabel = isResume ? "Resume sending" : "Approve & start";
  const btn = h("button", { class: "sendbtn", disabled: blocked }, icon("check"), actionLabel);
  const setLabel = (t) => { btn.replaceChildren(icon("check"), t); };
  btn.addEventListener("click", async () => {
    if (!armed) {
      armed = true; haptic();
      setLabel("Tap again to " + (isResume ? "resume" : "approve") + " (" + p.eligible_count + " recipients)");
      btn.classList.add("armed");
      armT = setTimeout(() => { armed = false; setLabel(actionLabel); btn.classList.remove("armed"); }, 4500);
      return;
    }
    clearTimeout(armT); btn.disabled = true; setLabel(isResume ? "Resuming…" : "Approving…");
    try {
      const endpoint = isResume ? "/api/campaigns/resume" : "/api/campaigns/approve";
      await api(endpoint, {
        campaign_id: p.campaign_id,
        steps_sha256: p.steps_sha256,
        list_sha256: p.list_sha256,
        terms_sha256: p.terms_sha256,
        review_sha256: p.review_sha256 ?? undefined,
      });
      haptic(); toast(isResume ? "Campaign resumed" : "Campaign approved");
      refreshCampaignBadge();
      if (!gone()) location.hash = "#/campaign/" + encodeURIComponent(p.campaign_id);
    } catch (e) {
      btn.disabled = false; setLabel(actionLabel); btn.classList.remove("armed"); armed = false;
      toast(e.message, 5000);
    }
  });

  parts.push(h("nav", { class: "toolbar", "aria-label": "Campaign approval" }, btn));
  box.replaceChildren(...parts.filter(Boolean));
}

// ─── one person's email ──────────────────────────────────
// The parts written for them can change. The text around those is the campaign's.
// One pass, so text somebody types can't be read as another placeholder.
function fillParts(text, parts) {
  return text.replace(/\{\{\s*(\w+)\s*\}\}/g, (all, name) => (Object.hasOwn(parts, name) ? parts[name].trim() : all));
}
function partLabel(e, name) {
  const whole = e.steps.findIndex((st) => st.body.trim() === "{{" + name + "}}");
  if (whole === 0) return "First email";
  if (whole > 0) return "Follow-up" + (e.steps.length > 2 ? " " + whole : "");
  return capital(name.replace(/_/g, " ").replace(/\burl\b/, "link"));
}
function wholeEmail(e, parts) {
  const first = fillParts(e.steps[0]?.subject || "", parts);
  const reply = /^re:/i.test(first) ? first : "Re: " + first;
  return e.steps.map((st, i) => h("div", { class: "csample" },
    h("div", { class: "meta" }, i ? "Follow-up" + (e.steps.length > 2 ? " " + i : "") : "First email"),
    h("div", {}, h("b", {}, st.subject ? fillParts(st.subject, parts) : reply)),
    h("pre", {}, fillParts(st.body, parts))));
}
async function openCampaignEmail(id, rid) {
  document.body.classList.add("reading");
  const box = $("#reader");
  box.replaceChildren(navbar("Edit email"), h("div", { class: "status" }, "Loading email…"));
  window.scrollTo(0, 0);
  const gone = newScreen();
  try {
    const e = await api("/api/campaign-email?id=" + encodeURIComponent(id) + "&recipient=" + rid);
    if (!gone()) renderCampaignEmail(e);
  } catch (e) { if (!gone()) box.replaceChildren(navbar("Edit email"), h("div", { class: "banner" }, e.message)); }
}
// `start` is the text to begin editing with. Without it a suggestion is shown first.
function renderCampaignEmail(e, start) {
  const box = $("#reader");
  const s = e.suggestion;
  const now = Object.fromEntries(e.parts.map((p) => [p.name, p.value]));
  // Text typed before leaving this page by accident comes back.
  const kept = state.emailEdit;
  const seen = e.revision;
  const gone = newScreen();
  if (!start && kept && kept.seen === seen) start = kept.parts;
  const reviewing = s && !s.stale && !start && !e.blocked;
  let parts = { ...now, ...(start || (reviewing ? s.parts : {})) };
  let busy = false;

  const send = async (path, body, done) => {
    if (busy) return;
    busy = true; draw();
    try {
      const out = await api(path, { campaign_id: e.campaign_id, recipient_id: e.recipient_id, revision: e.revision, ...body });
      if (state.emailEdit?.seen === seen) state.emailEdit = null;
      haptic(); toast(done(out), 4000); refreshCampaignBadge();
      if (gone()) return;
      renderCampaignEmail(out); window.scrollTo(0, 0);
    } catch (err) { busy = false; draw(); toast(err.message, 6000); }
  };
  const save = () => send("/api/campaigns/edit-email",
    { parts },
    (out) => (out.check?.state === "held" ? "Saved, but the email check held it" : out.check?.state === "passed" ? "Saved. It passed the email check." : "Saved"));
  const discard = () => send("/api/campaigns/discard-edit", {}, () => "Suggestion discarded");

  const whole = h("div", {});
  const status = h("div", { class: "csec", "aria-label": "Email check" }, h("h2", {}, "Email check"), checkSentence(e.check));
  const main = h("button", { class: "sendbtn", onclick: save });
  const others = [];
  if (reviewing) others.push(tool("compose", "Change it", () => { renderCampaignEmail(e, s.parts); window.scrollTo(0, 0); }));
  else if (s && !s.stale && !e.blocked) others.push(tool("back", "Suggestion", () => { state.emailEdit = null; renderCampaignEmail(e); window.scrollTo(0, 0); }));
  if (s && (reviewing || s.stale || e.blocked)) others.push(tool("trash", "Discard", discard));
  const draw = () => {
    whole.replaceChildren(...wholeEmail(e, parts));
    const changed = e.parts.some((p) => parts[p.name].trim() !== p.value);
    main.disabled = busy || !(reviewing || changed);
    status.style.display = changed ? "none" : ""; // It read the saved words, not these.
    main.replaceChildren(icon("check"), busy ? (e.check ? "Saving and checking…" : "Saving…") : reviewing ? "Use this" : "Save");
    [...others, ...fields.map((f) => f.field)].forEach((b) => { b.disabled = busy; });
  };

  const fields = e.parts.map((p) => {
    const label = partLabel(e, p.name);
    const field = h(p.single_line ? "input" : "textarea", { class: "gfield", "aria-label": label, ...(p.single_line ? { type: "text", maxlength: "250", style: "min-height:0" } : { rows: "2", style: "min-height:0" }) });
    field.value = parts[p.name];
    const fit = () => { if (!p.single_line) { field.style.height = "auto"; field.style.height = field.scrollHeight + "px"; } };
    field.addEventListener("input", () => {
      parts = { ...parts, [p.name]: field.value };
      state.emailEdit = { seen, parts };
      fit(); draw();
    });
    return { el: [h("div", { class: "ghead" }, label), h("div", { class: "group" }, field)], field, fit };
  });
  const changes = reviewing ? e.parts.filter((p) => s.parts[p.name] !== p.value) : [];

  box.replaceChildren(...[
    navbar(e.email),
    h("div", { class: "rmeta" },
      h("h1", {}, reviewing ? "Suggested edit" : "Edit email"),
      h("div", { class: "meta" }, "To ", h("b", {}, e.email)),
      h("div", { class: "meta" }, e.campaign_name)),
    e.blocked ? h("div", { class: "banner warn" }, e.blocked) : null,
    s && s.stale ? h("div", { class: "banner warn" }, "The email changed after an edit was suggested, so that suggestion can’t be used. Discard it, or save your own change.") : null,
    s && !s.stale && !reviewing && !e.blocked ? h("div", { class: "banner warn" }, "Saving your version replaces the suggested edit.") : null,
    reviewing ? h("div", { class: "csec", "aria-label": "What would change" },
      h("h2", {}, "What would change"),
      ...changes.map((p) => h("div", { class: "csample" },
        h("b", {}, partLabel(e, p.name)),
        h("div", { class: "meta", style: "margin-top:6px" }, "Now"),
        h("pre", { style: "margin-top:2px;color:var(--mute)" }, p.value),
        h("div", { class: "meta", style: "margin-top:8px" }, "Suggested"),
        h("pre", { style: "margin-top:2px" }, s.parts[p.name]))),
      h("div", { class: "meta", style: "margin-top:10px" }, checkSentence(s.check)))
      : e.check ? status : null,
    ...(reviewing || e.blocked ? [] : [
      ...fields.flatMap((f) => f.el),
      h("div", { class: "gfoot" }, "Only this person’s email changes." + (e.approved ? " Saving approves the new words for them." : "")
        + (e.check ? " The email check reads it as soon as you save." : ""))]),
    h("div", { class: "csec" }, h("h2", {}, reviewing ? "The whole email, with the change" : "The whole email"), whole,
      h("div", { class: "meta", style: "margin-top:8px;font-size:12px" }, "Your address and the unsubscribe line are added when it sends.")),
    e.blocked && !others.length ? null
      : h("nav", { class: "toolbar", "aria-label": "Email actions" }, ...(e.blocked ? [] : [main]), ...others),
  ].filter(Boolean));
  draw();
  fields.forEach((f) => f.fit());
}

// ─── wiring ──────────────────────────────────────────────
let qT;
$("#q").addEventListener("focus", () => { if (state.tab !== "search") { state.tab = "search"; renderChrome(); } });
$("#q").addEventListener("input", (e) => { clearTimeout(qT); qT = setTimeout(() => { state.q = e.target.value.trim(); load(true); }, 300); });
$("#acct").addEventListener("change", (e) => { state.account = e.target.value; save(); load(true); });
$("#refresh").addEventListener("click", () => { haptic(); openDraft(null); });
document.addEventListener("visibilitychange", () => { if (!document.hidden && !document.body.classList.contains("reading")) load(true); });

function onRoute() {
  const cm = location.hash.match(/^#\/campaign\/([^/]+)(?:\/(approve|resume))?$/);
  closeSheets();
  if (location.hash === "#/campaign-settings") return openCampaignSettings();
  if (cm) {
    const id = decodeURIComponent(cm[1]);
    if (cm[2]) return openCampaignApproval(id);
    return openCampaign(id);
  }
  const em = location.hash.match(/^#\/campaign\/([^/]+)\/email\/(\d+)$/);
  if (em) return openCampaignEmail(decodeURIComponent(em[1]), Number(em[2]));
  const m = location.hash.match(/^#\/(m|send)\/([^/]+)\/([^/]+)\/(\d+)$/);
  if (m && m[1] === "send") return openReview(decodeURIComponent(m[2]), decodeURIComponent(m[3]), Number(m[4]));
  if (m) return openMessage(decodeURIComponent(m[2]), decodeURIComponent(m[3]), Number(m[4]));
  document.body.classList.remove("reading"); state.current = null;
  if (state.tab === "campaigns") { loadCampaigns(); return; }
  if (!state.rows.length) load(true); else { renderChrome(); renderList(); }
}
window.addEventListener("hashchange", onRoute);

// Older chat links point at Remote. Keep internal web navigation and the
// installed web app in place. An external handoff only navigates to a screen.
function campaignAppURL() {
  const ios = /iPhone|iPad|iPod/.test(navigator.userAgent) ||
    (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1);
  if (!ios || navigator.standalone || location.search) return null;
  const match = /^#\/campaign\/(cmp_[a-f0-9]{32})(\/(?:approve|resume))?$/.exec(location.hash);
  return match ? "cxmail://campaigns/" + match[1] + (match[2] || "") : null;
}

function campaignAppLink() {
  const href = campaignAppURL();
  return href ? h("a", { href }, "Open in CXMail") : null;
}

(async function init() {
  const handoff = campaignAppURL();
  if (handoff && performance.getEntriesByType("navigation")[0]?.type === "navigate") {
    // Safari may require a tap. Leave the full web review available either way.
    try { location.replace(handoff); } catch {}
  }
  renderChrome();
  try {
    state.accounts = await api("/api/accounts");
    const sel = $("#acct");
    for (const a of state.accounts) sel.append(h("option", { value: a.id }, a.email + (a.hidden ? " (hidden)" : "")));
    if (!state.accounts.some((a) => a.id === state.account)) state.account = "";
    sel.value = state.account;
  } catch (e) { renderList(e.message + ". Is CXMail running on the mini?"); return; }
  refreshCampaignBadge();
  onRoute();
})();
