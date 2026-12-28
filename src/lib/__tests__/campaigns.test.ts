import { describe, expect, it } from "vitest";
import {
  approvalKey,
  approveAmount,
  approveQuestion,
  checkCounts,
  checkSentence,
  covers,
  everyone,
  exclusionReason,
  fillParts,
  firstSendDay,
  groupOf,
  headline,
  hoursText,
  listLine,
  marked,
  nameOf,
  onHold,
  paceText,
  parseDay,
  parseTime,
  plainError,
  releasable,
  reviewMode,
  skipped,
} from "../campaigns";
import type { CampaignDetail, CampaignPlan, CampaignPreview, CampaignSummary, CheckedEmail } from "@/types/campaigns";

const now = new Date(2026, 11, 28, 9, 0);
const approval = { expires_at: "2027-02-01T00:00:00Z" } as never;

function campaign(over: Partial<CampaignSummary> = {}, counts: Partial<CampaignSummary["counts"]> = {}): CampaignSummary {
  return {
    id: "c",
    name: "Harbor",
    status: "approved",
    sender_email: "hello@harbor.example",
    daily_cap: 5,
    min_gap_seconds: 90,
    max_gap_seconds: 180,
    window_days: "1,2,3,4,5",
    window_start_hour: 9,
    window_end_hour: 17,
    needs_reapproval: false,
    reapproval_kind: null,
    pause_reason: null,
    next_send_at: null,
    latest_approval: approval,
    start_date: "2027-01-02",
    edits_waiting: 0,
    step_count: 1,
    ...over,
    counts: { eligible: 4, pending: 4, sends_sent: 0, sends_total: 0, replied: 0, bounced: 0, sends_unknown: 0, sends_failed: 0, delta_new_recipients: 0, ...counts },
  } as CampaignSummary;
}
const person = (id: number, company: string, over = {}) => ({
  id,
  email: `p${id}@shop.example`,
  slots: { company },
  status: "pending",
  exclude_reason: null,
  approved_at: "2026-12-20T00:00:00Z",
  ...over,
});
const held = (id: number, over: Partial<CheckedEmail> = {}): CheckedEmail =>
  ({ recipient_id: id, state: "held", reasons: ["too long"], can_allow: true, ...over }) as CheckedEmail;
const check = (emails: CheckedEmail[], passed = 0) => ({
  passed,
  held: emails.filter((e) => e.state === "held").length,
  unchecked: emails.filter((e) => e.state === "unchecked").length,
  allowed: 0,
  checked_at: null,
  emails,
});
const detail = (summary = campaign(), over = {}): CampaignDetail =>
  ({
    summary,
    steps: [{ step_order: 1, subject_template: "For {{company}}", body_template: "" }],
    recipients: [person(1, "Ash"), person(2, "Birch"), person(3, "Cedar"), person(4, "Dogwood")],
    events: [],
    steps_sha256: "s",
    list_sha256: "l",
    ...over,
  }) as unknown as CampaignDetail;
const preview = (over = {}): CampaignPreview =>
  ({ ...campaign(), campaign_id: "c", steps: [{}], eligible_count: 4, daily_cap: 5, steps_sha256: "s", list_sha256: "l", ...over }) as unknown as CampaignPreview;
const say = (c: CampaignSummary, d: CampaignDetail | null = detail(c), plan: CampaignPlan | null = null) => {
  const h = headline(c, d, plan, d?.email_check, now);
  return `${h.state} | ${h.big} | ${h.note}`;
};

describe("dates", () => {
  it("keeps a start date on its own day and moves a weekend start to Monday", () => {
    expect(parseDay("2026-12-14")!.getDate()).toBe(14);
    expect(parseDay("nope")).toBeNull();
    // January 2, 2027 is a Saturday.
    expect(firstSendDay(campaign())!.toDateString()).toBe("Mon Jan 04 2027");
    expect(parseTime("2026-12-14 15:00:00")!.toISOString()).toBe("2026-12-14T15:00:00.000Z");
  });
  it("says hours and pace in words", () => {
    expect(hoursText(campaign())).toBe("Weekdays, 9 AM to 5 PM");
    expect(hoursText(campaign({ window_days: "1,3", window_end_hour: 12 }))).toBe("Mon, Wed, 9 AM to 12 PM");
    expect(paceText(campaign())).toBe("Up to 5 a day, 90 seconds to 3 minutes apart");
  });
});

describe("the headline", () => {
  it.each([
    [campaign(), "Approved | 4 emails go out Monday, January 4 | Starting at 9 AM. Nothing needs you."],
    [campaign({ daily_cap: 2 }), "Approved | 4 emails start Monday, January 4 | Starting at 9 AM. Nothing needs you."],
    [campaign({ status: "completed" }, { sends_sent: 4, replied: 1 }), "Finished | 4 sent, 1 reply | Nothing more goes out."],
    [campaign({ status: "stopped" }), "Stopped | Stopped before anything went out | Nothing more goes out."],
    [campaign({ status: "paused", pause_reason: "desktop_pause" }), "Paused | Nothing is going out | 4 people still to email."],
    [
      campaign({ status: "paused", pause_reason: "approval_expired" }),
      "Your approval ran out | 4 people still to email | Nothing sends until you approve it again.",
    ],
    [
      campaign({ status: "paused", pause_reason: "bounce_threshold" }, { sends_sent: 10, bounced: 3 }),
      "Paused to protect your address | Too many emails bounced | 3 of 10 came back. 4 people still to email.",
    ],
    [
      campaign({ needs_reapproval: true, reapproval_kind: "delta" }, { delta_new_recipients: 2 }),
      "Needs your approval again | 2 new people added | Nothing sends until you approve it again.",
    ],
    [campaign({ status: "draft" }), "Waiting for your approval | 4 emails would start Monday, January 4 | "],
    [campaign({ status: "draft" }, { eligible: 0, pending: 0 }), "Draft | Not ready to approve | It has nobody to send to yet."],
  ])("%#", (c, expected) => expect(say(c)).toBe(expected));

  it("never says nothing goes out while the first email is on its way", () => {
    expect(say(campaign({ status: "sending" }, { pending: 0, sends_total: 1 }))).toMatch(/^Sending \| The first email is going out now/);
    expect(say(campaign({}, { pending: 0, sends_total: 1, sends_unknown: 1 }))).toMatch(/Nobody is waiting for a first email/);
  });
  it("counts what is on hold once, and never as going out", () => {
    const d = detail(campaign({ edits_waiting: 1 }), {
      edits: [{ recipient_id: 1 }],
      email_check: check([held(1), held(2)], 2),
    });
    expect(onHold(d, d.email_check)).toBe(2);
    expect(say(d.summary, d)).toBe("Approved | 2 emails go out Monday, January 4 | Starting at 9 AM. 2 more are on hold.");
  });
  it("doesn't count an email you allowed as one that passed", () => {
    const d = detail(campaign({ status: "draft" }), { email_check: { ...check([held(1)], 2), allowed: 1 } });
    expect(say(d.summary, d)).toMatch(/2 passed the email check\. 1 goes out anyway\. 1 won’t send yet\./);
  });
  it("never says nothing sends while a running campaign keeps its old wording", () => {
    const plan = { assignments: [{}, {}] } as unknown as CampaignPlan;
    expect(say(campaign({ status: "sending" }), detail(), plan)).toContain("The earlier wording keeps sending until you approve it.");
    expect(say(campaign({ status: "paused" }), detail(), plan)).toContain("Nothing sends until you approve it.");
  });
});

describe("the list", () => {
  it("puts what needs a person first", () => {
    expect(groupOf(campaign({ edits_waiting: 1 }))).toBe("needs");
    expect(groupOf(campaign({ status: "draft" }))).toBe("needs");
    expect(groupOf(campaign({ status: "draft" }, { eligible: 0 }))).toBe("rest");
    expect(groupOf(campaign({ status: "paused", pause_reason: "bounce_threshold" }))).toBe("needs");
    expect(groupOf(campaign())).toBe("soon");
    expect(groupOf(campaign({}, { sends_sent: 1 }))).toBe("sending");
    expect(groupOf(campaign({ status: "completed", edits_waiting: 1 }))).toBe("rest");
  });
  it("says one thing about each", () => {
    expect(listLine(campaign(), now)).toBe("4 emails, Monday, January 4");
    expect(listLine(campaign({ step_count: 2 }), now)).toBe("Emails to 4 people, Monday, January 4");
    expect(listLine(campaign({ status: "draft" }), now)).toBe("4 emails to approve");
    expect(listLine(campaign({ status: "stopped" }), now)).toBe("Stopped, never sent");
    expect(listLine(campaign({ edits_waiting: 2 }), now)).toBe("2 emails have new wording");
  });
});

describe("the people", () => {
  it("names them, shows new wording first, and tells left out from skipped", () => {
    const c = campaign({ needs_reapproval: true, reapproval_kind: "delta" });
    const d = detail(c, {
      recipients: [
        person(1, "Ash"),
        person(2, "Birch"),
        person(3, "Cedar"),
        person(4, "Dogwood", { approved_at: null }),
        person(5, "Elm", { status: "excluded", exclude_reason: "removed" }),
        person(6, "Fir", { status: "excluded", exclude_reason: "suppressed_address" }),
      ],
      edits: [{ recipient_id: 3, stale: false }],
    });
    const all = everyone(d, null, check([held(2)], 2));
    expect(all.needs.map((r) => [r.name, r.line])).toEqual([
      ["Cedar", "New wording is ready"],
      ["Birch", "Held by the email check"],
    ]);
    expect(all.emails.map((r) => [r.name, r.line, r.status])).toEqual([
      ["Dogwood", "For Dogwood", "New"],
      ["Ash", "For Ash", null],
    ]);
    expect(all.leftOut.map((r) => r.name)).toEqual(["Elm"]);
    expect(skipped(d)).toEqual([{ reason: "suppressed_address", emails: ["p6@shop.example"] }]);
    expect(exclusionReason("missing_slot:first_name")).toBe("Missing first name");
  });
  it("shows a waiting plan's subjects, and the address when two read the same", () => {
    const d = detail(campaign(), { recipients: [person(1, "Ash"), person(2, "Ash"), person(3, "Cedar")] });
    const plan = { assignments: [{ id: 3, subject: "Planned" }] } as unknown as CampaignPlan;
    expect(everyone(d, plan, null).emails.map((r) => r.line)).toEqual(["p1@shop.example", "p2@shop.example", "Planned"]);
  });
  it("never greets a placeholder as a name", () => {
    expect(nameOf({ slots: { first_name: "there" }, email: "a@b.example" })).toBe("a@b.example");
  });
  it("lets only a held email that may be released go", () => {
    const d = detail();
    expect(releasable(d, check([held(1)]), 1)?.recipient_id).toBe(1);
    expect(releasable(d, check([held(1, { can_allow: false })]), 1)).toBeNull();
    expect(releasable(d, check([held(1, { state: "allowed" })]), 1)).toBeNull();
    expect(releasable(detail(campaign({ status: "completed" })), check([held(1)]), 1)).toBeNull();
  });
});

describe("approving", () => {
  it("offers a resume only while an approval still covers a pause", () => {
    expect(reviewMode(campaign())).toBeNull();
    expect(reviewMode(campaign({ status: "draft" }))).toBe("approve");
    expect(reviewMode(campaign({ status: "paused" }))).toBe("resume");
    expect(reviewMode(campaign({ status: "paused", latest_approval: null }))).toBe("approve");
    expect(reviewMode(campaign({ status: "paused", latest_approval: { expires_at: "2020-01-01T00:00:00Z" } as never }))).toBe("approve");
    expect(reviewMode(campaign({ status: "completed" }))).toBeNull();
  });
  it("covers only the exact emails and people on screen", () => {
    expect(covers(preview(), detail())).toBe(true);
    for (const other of [
      { steps_sha256: "x" },
      { list_sha256: "x" },
      { campaign_id: "x" },
      { start_date: null },
      { window_start_hour: 6 },
      { min_gap_seconds: 1 },
      { max_gap_seconds: 999 },
      { approval_ttl_days: 60 },
      { sender_email: "other@harbor.example" },
    ])
      expect(covers(preview(other), detail())).toBe(false);
    expect(covers(preview(), null)).toBe(false);
  });
  it("knows a pause or a new approval from what happens by itself", () => {
    const at = (created_at: string, over = {}) =>
      approvalKey(campaign({ latest_approval: { ...(approval as object), created_at } as never, ...over }));
    const was = at("2026-12-20");
    expect(at("2026-12-20", { status: "sending" }), "sending starts by itself").toBe(was);
    expect(at("2026-12-20", { latest_approval: { id: "copy", created_at: "2026-12-20" } }), "an edit copies it").toBe(was);
    const paused = (over = {}) => at("2026-12-20", { status: "paused", pause_reason: "desktop_pause", updated_at: "1", ...over });
    expect(paused({ updated_at: "2" }), "resumed and paused again").not.toBe(paused());
    expect(paused({ pause_reason: "bounce_threshold" })).not.toBe(paused());
    for (const other of [at("2026-12-21"), at("2026-12-20", { status: "paused" }), at("2026-12-20", { needs_reapproval: true })])
      expect(other).not.toBe(was);
  });
  it("asks one plain question", () => {
    const q = approveQuestion(campaign({ status: "draft" }), detail(), preview(), null, now);
    expect(q).toEqual({
      title: "Approve 4 emails?",
      who: "They go to Ash, Birch, Cedar and Dogwood.",
      facts: [
        ["Starts", "Monday, January 4, 9 AM"],
        ["From", "hello@harbor.example"],
      ],
      later: "If the wording changes later, you’ll be asked again.",
    });
  });
  it("says what stays on hold, the daily limit and who a plan covers", () => {
    const d = detail(campaign({ status: "draft" }), { email_check: check([held(1)], 9) });
    const q = approveQuestion(d.summary, d, preview({ eligible_count: 10 }), null, now);
    expect(q.facts).toContainEqual(["Each day", "Up to 5 emails"]);
    expect(q.later).toMatch(/^1 is on hold and won’t go out until that’s settled\./);
    const plan = { sender_name: "Rae", assignments: [{}, {}], continuing: 1 } as unknown as CampaignPlan;
    // A waiting edit outlives the new wording, so that person is still on hold.
    const edited = detail(campaign(), { edits: [{ recipient_id: 1 }] });
    const planned = approveQuestion(campaign(), edited, preview(), plan, now);
    expect(planned.later).toMatch(/^1 is on hold/);
    expect(planned.facts).toContainEqual(["From", "Rae, hello@harbor.example"]);
    expect(planned.who).toBe(
      "It replaces the campaign’s earlier text for them. 1 person already emailed stays on the earlier wording.",
    );
  });
  it("counts only the new people when only they need it", () => {
    const p = preview({ needs_reapproval: true, reapproval_kind: "delta", delta_new_count: 2 });
    expect(approveAmount(campaign(), p)).toBe("2 new people");
    expect(approveAmount(campaign({}, { sends_sent: 3 }), preview())).toBe("the rest");
  });
});

describe("words", () => {
  it("fills placeholders once", () => {
    expect(fillParts("{{a}} {{ b }} {{c}}", { a: "$& {{b}}", b: " x " })).toBe("$& {{b}} x {{c}}");
  });
  it("marks the words that are new", () => {
    const pieces = marked("Hi Ana, your new blue pier.\n\nBye", "Hi Ana, your pier.\n\nBye");
    expect(pieces.filter((p) => p.isNew).map((p) => p.text)).toEqual(["new blue"]);
    expect(pieces.map((p) => p.text).join("")).toBe("Hi Ana, your new blue pier.\n\nBye");
    expect(marked("same", "same")).toEqual([{ text: "same", isNew: false }]);
    expect(marked("all new", "")).toEqual([{ text: "all new", isNew: true }]);
  });
  it("puts the email check and errors plainly", () => {
    expect(checkSentence({ state: "unchecked", reasons: [] })).toBe("Not checked yet. It won’t send until it is.");
    expect(checkSentence({ state: "allowed", reasons: ["too long"] })).toBe("You chose to send this anyway. Too long.");
    expect(checkSentence(null)).toBe("");
    expect(checkCounts(check([held(1), held(2, { state: "unchecked" })], 74))).toBe("74 passed · 1 held · 1 not checked yet");
    expect(plainError(Error("fingerprint_mismatch: this email changed."))).toBe("This email changed.");
  });
});
