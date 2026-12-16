import { beforeEach, describe, expect, it } from "vitest";
import {
  applyCorrections,
  briefing,
  businessDays,
  correct,
  inNotificationWindow,
  localDay,
  preferences,
  savePreferences,
  senderKey,
} from "@/lib/queuePreferences";
import type { NeedsYouItem } from "@/types/email";

const now = new Date(2026, 11, 14, 9, 0);
const source = new Date(2026, 11, 9, 13, 0).toISOString();
const item = (over: Partial<NeedsYouItem>): NeedsYouItem => ({
  uid: 8,
  source_id: 81,
  lane: "needs_response",
  account_id: "a",
  folder_name: "INBOX",
  date: source,
  subject: "Private subject",
  from_name: "Maya",
  from_email: "maya@example.org",
  snippet: null,
  is_read: false,
  has_attachments: false,
  action_type: "reply",
  reason: "Question",
  evidence: null,
  duplicate_count: 1,
  members: [],
  score: 2,
  urgency: null,
  ...over,
});

describe("briefing and queue preferences", () => {
  beforeEach(() => localStorage.removeItem("cxmail.queue.v1"));

  it("counts weekdays at local midnight, including across daylight-saving changes", () => {
    expect(businessDays(source, now)).toBe(3);
    expect(
      businessDays(
        new Date(2026, 2, 6, 22).toISOString(),
        new Date(2026, 2, 9, 7),
      ),
    ).toBe(1);
    expect(
      businessDays(new Date(2026, 2, 7).toISOString(), new Date(2026, 2, 8)),
    ).toBe(0);
  });
  it("limits the briefing to changes, past-due work, promises and stalled requests", () => {
    const due = item({ deadline: "2026-12-14" });
    const promise = item({ lane: "promise" });
    const waiting = item({ lane: "waiting" });
    const newMail = item({ date: now.toISOString() });
    const quiet = [
      item({}),
      item({ lane: "waiting", date: now.toISOString() }),
    ];
    expect(
      briefing([promise, ...quiet, newMail, waiting, due], preferences(), now),
    ).toEqual([due, promise, newMail, waiting]);
    const other = item({ ...due, account_id: "b" });
    savePreferences({ mutedSenders: [senderKey(due)] });
    expect(briefing([due, other], preferences(), now)).toEqual([other]);
    expect(applyCorrections([due])).toEqual([due]);
  });
  it("keeps row-level corrections out of another lane or a reused UID", () => {
    const waiting = item({ lane: "waiting" });
    const promise = item({ lane: "promise" });
    const fresh = item({ lane: "waiting", source_id: 99 });
    const undo = correct(waiting, { until: now.getTime() + 5000 });
    correct(waiting, { deadline: "2026-12-19" });
    expect(
      applyCorrections([waiting, promise, fresh], preferences(), now.getTime()),
    ).toEqual([promise, fresh]);
    expect(localStorage.getItem("cxmail.queue.v1")).not.toContain(
      "Private subject",
    );
    undo();
    expect(applyCorrections([waiting])[0].deadline).toBe("2026-12-19");
  });
  it("does not send outside the opt-in notification window or twice in one local day", () => {
    expect(inNotificationWindow(preferences(), now)).toBe(false);
    const prefs = savePreferences({ notifyAt: "09:00" });
    expect(inNotificationWindow(prefs, now)).toBe(true);
    expect(
      inNotificationWindow(prefs, new Date(now.getTime() + 30 * 60000)),
    ).toBe(false);
    expect(
      inNotificationWindow({ ...prefs, notified: localDay(now) }, now),
    ).toBe(false);
  });
});
