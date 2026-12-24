// Public navigation metadata only. No mail API, storage, credentials or fetches.
const ID = "[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}";
const DRAFT = new RegExp(`^/draft/(${ID})$`);
const APP = /^[A-Z0-9]{10}\.[A-Za-z0-9.-]+$/;
const CAMPAIGN = /^\/campaigns\/(cmp_[0-9a-f]{32})$/;
export default {
  async fetch(request, env) {
    const headers = { "Cache-Control": "no-store", "Referrer-Policy": "no-referrer",
      "X-Content-Type-Options": "nosniff", "X-Robots-Tag": "noindex, nofollow",
      "Content-Security-Policy": "default-src 'none'; script-src 'unsafe-inline'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'" };
    const reply = (body, status, type) => new Response(request.method === "HEAD" ? null : body,
      { status, headers: { ...headers, "Content-Type": type } });
    const url = new URL(request.url);
    if (!["GET", "HEAD"].includes(request.method) || url.protocol !== "https:" || url.port || /[?#]/.test(request.url) ||
        !APP.test(env.LINK_APP_ID ?? "") || (env.LINK_MAC_APP_ID && !APP.test(env.LINK_MAC_APP_ID)))
      return reply("Not found", 404, "text/plain");
    if (url.pathname === "/.well-known/apple-app-site-association")
      return reply(JSON.stringify({ applinks: { details: [{ appIDs: [env.LINK_APP_ID, env.LINK_MAC_APP_ID].filter(Boolean),
        components: [{ "/": "/draft/*" }, { "/": "/campaigns/*" }] }] } }), 200, "application/json");
    const campaign = CAMPAIGN.exec(url.pathname);
    if (campaign) {
      const target = `cxmail://campaigns/${campaign[1]}/plan`;
      return reply(`<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Open in CXMail</title><body>
        <h1>Open this campaign in CXMail</h1><p>Review it in CXMail on your Mac or iPhone, with Tailscale connected. This page can’t display campaign details.</p>
        <p><a href="${target}">Open in CXMail</a></p><p>If your browser asks for permission, choose <strong>Open Link</strong> or <strong>Open CXMail</strong>. On iPhone, if no prompt appears, open this page in Safari and tap the link. Opening it won’t approve or send anything.</p>
        <script>location.replace(${JSON.stringify(target)})</script></body></html>`, 200, "text/html; charset=utf-8");
    }
    const match = DRAFT.exec(url.pathname);
    if (!match) return reply("Not found", 404, "text/plain");
    const target = `cxmail://draft/${match[1]}`;
    return reply(`<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta name="referrer" content="no-referrer"><title>Open in CXMail</title><body><h1>Open in CXMail</h1><p>Review this draft in CXMail on your Mac or iPhone.</p><p><a href="${target}">Open in CXMail</a></p><p>If your browser asks for permission, choose <strong>Open Link</strong> or <strong>Open CXMail</strong>. If you missed the prompt, select the link above to try again.</p><p>On your Mac, CXMail opens the draft from the synced mail account. On your iPhone, CXMail needs its Tailscale connection to your Mac.</p><script>location.replace(${JSON.stringify(target)})</script></body></html>`, 200, "text/html; charset=utf-8");
  }
};
