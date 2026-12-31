// Scoped to this file on purpose: tsconfig's `types` allowlist deliberately keeps
// node globals out of the app's type surface, and this is the only test that reads
// from disk. Referencing here beats widening `types` for everything under src/.
/// <reference types="node" />
import { describe, it, expect } from "vitest";
import { readFileSync, existsSync } from "node:fs";
import path from "node:path";

/**
 * Guards gotcha #29: the app CSP `script-src 'self'` is inherited by the srcdoc iframe, so an
 * inline <script> is silently blocked and email bodies clip at 200px.
 * A 'sha256-...' allowlist won't work: WKWebView ignores hashes in sandboxed srcdoc frames, though
 * Chromium honors them.
 */

const repoRoot = path.resolve(__dirname, "../../../..");
const emailFrameSrc = readFileSync(
  path.join(repoRoot, "src/components/mail/EmailFrame.tsx"),
  "utf8",
);

/**
 * The `<script ...>` tags EmailFrame injects into the iframe document.
 *
 * Read out of the FRAME_SCRIPT constant specifically, not the whole file —
 * prose in the surrounding comments mentions `<script>` too.
 */
function injectedScriptTags(): string[] {
  const frameScript = emailFrameSrc.match(/const FRAME_SCRIPT = `([\s\S]*?)`;/)?.[1];
  expect(frameScript, "could not find the FRAME_SCRIPT constant in EmailFrame.tsx").toBeTruthy();
  return frameScript!.match(/<script\b[^>]*>/g) ?? [];
}

describe("email iframe script vs app CSP", () => {
  it("app CSP still blocks inline scripts (the precondition this test exists for)", () => {
    const conf = JSON.parse(
      readFileSync(path.join(repoRoot, "src-tauri/tauri.conf.json"), "utf8"),
    );
    const csp: string | null = conf.app?.security?.csp ?? null;
    if (csp === null) return; // CSP disabled — inline would be fine, nothing to guard

    const scriptSrc = csp
      .split(";")
      .map((d: string) => d.trim())
      .find((d: string) => d.startsWith("script-src"));

    expect(scriptSrc, "CSP has no script-src directive").toBeTruthy();
    expect(
      scriptSrc,
      "script-src gained 'unsafe-inline' — if that was deliberate, this guard can relax; " +
        "if not, it silently weakened the app CSP",
    ).not.toContain("unsafe-inline");
  });

  it("injects the frame script by src, never inline", () => {
    const tags = injectedScriptTags();
    expect(tags.length, "expected exactly one injected <script> tag").toBe(1);
    expect(
      tags[0],
      "inline <script> in the srcdoc iframe is blocked by the inherited CSP — " +
        "keep the script in public/email-frame.js",
    ).toMatch(/\ssrc=/);
  });

  it("the referenced script file exists at the served path", () => {
    const src = injectedScriptTags()[0]?.match(/src="([^"]+)"/)?.[1];
    expect(src, "could not read src= off the injected script tag").toBeTruthy();
    expect(src!.startsWith("/"), "src must be an absolute app-origin path").toBe(true);

    // Vite copies public/ to the dist root unhashed, so "/x.js" is served from public/x.js.
    const onDisk = path.join(repoRoot, "public", src!.slice(1));
    expect(
      existsSync(onDisk),
      `${src} is referenced but public/${src!.slice(1)} does not exist`,
    ).toBe(true);
  });

  it("the frame script still posts the height message the parent listens for", () => {
    const script = readFileSync(path.join(repoRoot, "public/email-frame.js"), "utf8");
    expect(script).toContain("cxmail-frame-height");
    // The parent's message handler keys off these exact types.
    for (const type of [
      "cxmail-open-link",
      "cxmail-load-images",
      "cxmail-image-contextmenu",
      "cxmail-iframe-pointerdown",
      "cxmail-iframe-wheel",
    ]) {
      expect(script, `frame script no longer handles ${type}`).toContain(type);
    }
  });
});
