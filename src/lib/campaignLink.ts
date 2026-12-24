/**
 * Links that open one campaign: `cxmail://campaigns/<id>` (with the action
 * suffix the link page and iPhone app use) or the public https page itself,
 * which macOS hands straight to CXMail when the app is associated with it.
 * The host isn't checked: opening only navigates, and nothing is approved.
 */
const CAMPAIGN = /^(?:cxmail:\/\/campaigns\/(cmp_[0-9a-f]{32})(?:\/(?:plan|approve|resume))?|https:\/\/[a-z0-9.-]+\/campaigns\/(cmp_[0-9a-f]{32}))$/;
const DRAFT_PAGE = /^https:\/\/[a-z0-9.-]+\/draft\/([0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12})$/;

export function parseCampaignLink(url: string): string | null {
  const m = CAMPAIGN.exec(url.trim());
  return m ? (m[1] ?? m[2]) : null;
}

/** The `cxmail:` form of a public draft page, which the draft handler takes. */
export function draftPageToAppLink(url: string): string | null {
  const m = DRAFT_PAGE.exec(url.trim());
  return m ? `cxmail://draft/${m[1]}` : null;
}

// Kept until the Campaigns view takes it: the link can arrive before it mounts.
let pending: string | null = null;
export const CAMPAIGN_FOCUS_EVENT = "cxmail:campaign-focus";

export function requestCampaignFocus(id: string): void {
  pending = id;
  window.dispatchEvent(new CustomEvent(CAMPAIGN_FOCUS_EVENT));
}

export function takeCampaignFocus(): string | null {
  const id = pending;
  pending = null;
  return id;
}
