import { describe, expect, it, vi } from "vitest";
import {
  CAMPAIGN_FOCUS_EVENT,
  draftPageToAppLink,
  parseCampaignLink,
  requestCampaignFocus,
  takeCampaignFocus,
} from "@/lib/campaignLink";

const ID = `cmp_${"0af1".repeat(8)}`;
const DRAFT = "0278e6ec-4dd4-4661-bd7e-b1cf34edb637";

describe("campaign links", () => {
  it("reads the app link with or without an action, and the public page", () => {
    for (const url of [
      `cxmail://campaigns/${ID}`,
      `cxmail://campaigns/${ID}/plan`,
      `cxmail://campaigns/${ID}/approve`,
      `cxmail://campaigns/${ID}/resume`,
      `https://links.example.com/campaigns/${ID}`,
    ]) expect(parseCampaignLink(url), url).toBe(ID);
  });

  it("refuses anything else rather than guessing a campaign", () => {
    for (const url of [
      "",
      "cxmail://campaigns/",
      "cxmail://campaigns/settings",
      `cxmail://campaigns/${ID}/delete`,
      `cxmail://campaigns/${ID}/plan?x=1`,
      `cxmail://campaigns/${ID.slice(0, -1)}`,
      `cxmail://campaigns/${ID}0`,
      `cxmail://campaigns/${ID.toUpperCase()}`,
      `http://links.example.com/campaigns/${ID}`,
      `https://links.example.com/campaigns/${ID}/approve`,
      `https://links.example.com/x/campaigns/${ID}`,
      `https://user@links.example.com/campaigns/${ID}`,
      `mailto:a@b.example?body=cxmail://campaigns/${ID}`,
    ]) expect(parseCampaignLink(url), url).toBeNull();
  });

  it("turns a public draft page into the link the draft handler takes", () => {
    expect(draftPageToAppLink(`https://links.example.com/draft/${DRAFT}`)).toBe(`cxmail://draft/${DRAFT}`);
    for (const url of [`cxmail://draft/${DRAFT}`, `https://links.example.com/draft/${DRAFT}/x`, "https://links.example.com/draft/1"])
      expect(draftPageToAppLink(url), url).toBeNull();
  });

  it("holds a link until the view takes it, once", () => {
    const heard = vi.fn();
    window.addEventListener(CAMPAIGN_FOCUS_EVENT, heard);
    requestCampaignFocus(ID);
    window.removeEventListener(CAMPAIGN_FOCUS_EVENT, heard);
    expect(heard).toHaveBeenCalledOnce();
    expect(takeCampaignFocus()).toBe(ID);
    expect(takeCampaignFocus()).toBeNull();
  });
});
