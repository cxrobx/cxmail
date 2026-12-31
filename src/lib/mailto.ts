// RFC 6068 parser for the deep-link path; Rust `parse_mailto` stays because `unsubscribe()`
// depends on it.
//   mailto:alice@x.com,bob@y.com?cc=c@z.com&bcc=d@z.com&subject=Hi&body=Hello
// Recipients are comma-split and components decoded with decodeURIComponent; a literal "+" is NOT
// a space.

export interface ParsedMailto {
  to: string[];
  cc: string[];
  bcc: string[];
  subject?: string;
  body?: string;
}

function decode(s: string): string {
  try {
    return decodeURIComponent(s);
  } catch {
    // Malformed percent-encoding — fall back to the raw value rather than throw.
    return s;
  }
}

function splitAddresses(s: string): string[] {
  return s
    .split(",")
    .map((a) => decode(a).trim())
    .filter(Boolean);
}

/**
 * SECURITY: the body comes from arbitrary `mailto:` links, including in received mail, so it MUST
 * be HTML-escaped before TipTap, or raw markup executes in the privileged WebView (invariant #3).
 * Newlines become `<br>`.
 */
export function plainBodyToComposeHtml(body: string): string {
  const escaped = body
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/\r\n?/g, "\n");
  return `<p>${escaped.replace(/\n/g, "<br>")}</p>`;
}

export function parseMailto(url: string): ParsedMailto {
  const result: ParsedMailto = { to: [], cc: [], bcc: [] };
  if (!url) return result;

  // Strip the scheme case-insensitively; tolerate an (uncommon) leading "//".
  const withoutScheme = url.replace(/^mailto:/i, "").replace(/^\/\//, "");

  const qIndex = withoutScheme.indexOf("?");
  const pathPart = qIndex === -1 ? withoutScheme : withoutScheme.slice(0, qIndex);
  const queryPart = qIndex === -1 ? "" : withoutScheme.slice(qIndex + 1);

  if (pathPart) result.to.push(...splitAddresses(pathPart));

  if (queryPart) {
    for (const pair of queryPart.split("&")) {
      if (!pair) continue;
      const eq = pair.indexOf("=");
      const key = (eq === -1 ? pair : pair.slice(0, eq)).toLowerCase();
      const rawVal = eq === -1 ? "" : pair.slice(eq + 1);
      switch (key) {
        case "to":
          result.to.push(...splitAddresses(rawVal));
          break;
        case "cc":
          result.cc.push(...splitAddresses(rawVal));
          break;
        case "bcc":
          result.bcc.push(...splitAddresses(rawVal));
          break;
        case "subject":
          result.subject = decode(rawVal);
          break;
        case "body":
          result.body = decode(rawVal);
          break;
        default:
          break;
      }
    }
  }

  return result;
}
