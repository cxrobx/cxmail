import type { CalendarEvent } from "@/types/email";

export type MeetingProvider =
  | "zoom"
  | "meet"
  | "teams"
  | "webex"
  | "jitsi"
  | "generic";

export interface MeetingLink {
  url: string;
  provider: MeetingProvider;
}

// Provider-specific URL patterns, scanned in priority order. Each regex is
// anchored on the provider host so a bare mention of "zoom" in prose won't
// match — only a real join URL does.
const PROVIDER_PATTERNS: { provider: MeetingProvider; regex: RegExp }[] = [
  {
    provider: "zoom",
    // zoom.us/j/<id>, /my/<name>, /w/<id> (+ vanity subdomains like company.zoom.us)
    regex: /https?:\/\/(?:[\w-]+\.)?zoom\.us\/(?:j|my|w)\/[^\s"'<>)]+/i,
  },
  {
    provider: "meet",
    regex: /https?:\/\/meet\.google\.com\/[^\s"'<>)]+/i,
  },
  {
    provider: "teams",
    // Standard meetup-join links plus the consumer teams.live.com variant.
    regex: /https?:\/\/teams\.microsoft\.com\/l\/meetup-join\/[^\s"'<>)]+|https?:\/\/teams\.live\.com\/[^\s"'<>)]+/i,
  },
  {
    provider: "webex",
    regex: /https?:\/\/(?:[\w-]+\.)?webex\.com\/[^\s"'<>)]+/i,
  },
  {
    provider: "jitsi",
    regex: /https?:\/\/meet\.jit\.si\/[^\s"'<>)]+/i,
  },
];

// A `location` that is itself a bare URL (some clients put the join link there).
const BARE_URL = /^\s*(https?:\/\/[^\s"'<>)]+)\s*$/i;

function scan(text: string | null | undefined): MeetingLink | null {
  if (!text) return null;
  for (const { provider, regex } of PROVIDER_PATTERNS) {
    const match = text.match(regex);
    if (match) return { url: match[0], provider };
  }
  return null;
}

/**
 * The `email::zoom_sync::zoom_block` fence markers must never be shown to a person. Non-greedy so
 * two blocks don't eat the text between; also removes the blank line before.
 */
const MANAGED_BLOCK = /\n{0,2}\[cxmail:zoom\][\s\S]*?\[\/cxmail:zoom\]\n{0,2}/g;

/**
 * Display-only: never write this back to the event, or the join link is gone. Returns `null` when
 * nothing printable is left.
 */
export function descriptionForDisplay(
  description: string | null | undefined,
): string | null {
  if (!description) return null;
  const stripped = description.replace(MANAGED_BLOCK, "\n\n").trim();
  return stripped.length > 0 ? stripped : null;
}

/**
 * First join URL from `location`, then `description`, then `raw_ics`, else a bare URL alone in
 * `location`; `null` if none.
 */
export function extractMeetingLink(event: CalendarEvent): MeetingLink | null {
  if (event.hangout_link) {
    return { url: event.hangout_link, provider: "meet" };
  }
  for (const field of [event.location, event.description, event.raw_ics]) {
    const found = scan(field);
    if (found) return found;
  }

  // Generic fallback: location is itself a bare https:// URL.
  const bare = event.location?.match(BARE_URL);
  if (bare) return { url: bare[1], provider: "generic" };

  return null;
}
