/**
 * What the campaign screens say, worked out from what the backend reports. No
 * React here, so every sentence can be tested. The iPhone says the same things
 * (`ios/CXMail/CampaignStory.swift`); change both together.
 */
import type {
  CampaignDetail,
  CampaignPlan,
  CampaignPreview,
  CampaignRecipient,
  CampaignSummary,
  CheckedEmail,
  EmailCheck,
  WordsCheck,
} from "@/types/campaigns";

// ── Words and dates ───────────────────────────────────────────────────────────

export const capital = (text: string) => text.charAt(0).toUpperCase() + text.slice(1);
const count = (n: number, one: string, many = `${one}s`) => `${n.toLocaleString()} ${n === 1 ? one : many}`;
export const emails = (n: number) => count(n, "email");
export const people = (n: number) => count(n, "person", "people");
export const sentence = (parts: (string | null | undefined | false)[]) => parts.filter(Boolean).join(" ");
/** "Ana, Bo and Cy" */
export function names(list: string[]): string {
  return list.length < 2 ? (list[0] ?? "") : `${list.slice(0, -1).join(", ")} and ${list[list.length - 1]}`;
}

/** One pass, so text somebody types can't be read as another placeholder. */
export function fillParts(text: string, parts: Record<string, string>): string {
  return text.replace(/\{\{\s*(\w+)\s*\}\}/g, (all, name: string) =>
    Object.prototype.hasOwnProperty.call(parts, name) ? parts[name].trim() : all,
  );
}

/** A start date is a local calendar day. Built in local time, so it never shifts
 * a day the way `new Date("2026-12-14")` (UTC midnight) can. */
export function parseDay(ymd: string | null | undefined): Date | null {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(ymd ?? "");
  return m ? new Date(Number(m[1]), Number(m[2]) - 1, Number(m[3])) : null;
}
/** SQLite's `datetime('now')` (UTC, no zone) or RFC 3339. */
export function parseTime(value: string | null | undefined): Date | null {
  if (!value) return null;
  const d = new Date(/^\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}$/.test(value) ? `${value.replace(" ", "T")}Z` : value);
  return Number.isNaN(d.getTime()) ? null : d;
}
const show = (d: Date, options: Intl.DateTimeFormatOptions) => d.toLocaleDateString(undefined, options);
/** "Tuesday, January 5" */
export const longDay = (d: Date) => show(d, { weekday: "long", month: "long", day: "numeric" });
export const monthDay = (d: Date) => show(d, { month: "long", day: "numeric" });
const clock = (d: Date) => d.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
/** "Jan 5, 8:00 AM" */
export const stamp = (d: Date) => `${show(d, { month: "short", day: "numeric" })}, ${clock(d)}`;
/** 8 reads "8 AM". */
export function hour(value: number): string {
  return new Date(2001, 0, 1, ((value % 24) + 24) % 24).toLocaleTimeString(undefined, { hour: "numeric" });
}
/** "2:30 PM" today, "Monday at 8:00 AM" this week, "January 5" after that. */
export function soon(d: Date, now = new Date()): string {
  if (d.toDateString() === now.toDateString() || d < now) return clock(d);
  return d.getTime() - now.getTime() < 6 * 86_400_000
    ? `${show(d, { weekday: "long" })} at ${clock(d)}`
    : monthDay(d);
}

/** `window_days` is ISO weekday numbers, 1 = Monday. */
const weekdays = (days: string) =>
  [...new Set(days.split(",").map((d) => Number(d.trim())))].filter((d) => d >= 1 && d <= 7).sort();
type Hours = Pick<CampaignSummary, "window_days" | "window_start_hour" | "window_end_hour">;
/** "Weekdays, 8 AM to 6 PM" */
export function hoursText(c: Hours): string {
  const set = weekdays(c.window_days);
  const key = set.join("");
  const days =
    key === "" || key === "1234567"
      ? "Every day"
      : key === "12345"
        ? "Weekdays"
        : key === "67"
          ? "Weekends"
          : set.map((d) => ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][d - 1]).join(", ");
  return `${days}, ${hour(c.window_start_hour)} to ${hour(c.window_end_hour)}`;
}
/** "Up to 5 a day, 90 seconds to 3 minutes apart" */
export function paceText(c: Pick<CampaignSummary, "daily_cap" | "min_gap_seconds" | "max_gap_seconds">): string {
  const gap = (s: number) => (s < 120 ? `${s} seconds` : count(Math.round((s / 60) * 10) / 10, "minute"));
  const [min, max] = [gap(c.min_gap_seconds), gap(c.max_gap_seconds)];
  return `Up to ${c.daily_cap.toLocaleString()} a day, ${min === max ? min : `${min} to ${max}`} apart`;
}

/** The start date, or the next sending day after it. */
export function firstSendDay(c: Pick<CampaignSummary, "start_date" | "window_days">): Date | null {
  const start = parseDay(c.start_date);
  if (!start) return null;
  const sends = new Set(weekdays(c.window_days));
  for (let n = 0; n < 7; n++) {
    const day = new Date(start.getFullYear(), start.getMonth(), start.getDate() + n);
    if (sends.has(day.getDay() || 7)) return day;
  }
  return start;
}

export function pauseReason(reason: string): string {
  switch (reason) {
    case "needs_reapproval":
    case "fingerprint_mismatch":
    case "content_edited":
      return "Changed after approval";
    case "sender_disabled":
      return "Sending account switched off";
    case "bounce_threshold":
      return "Too many emails bounced";
    case "unsubscribe_threshold":
      return "Too many people unsubscribed";
    case "approval_expired":
      return "Your approval ran out";
    case "recipients_added":
      return "New people were added";
    case "experiment_review":
      return "New wording is ready";
    default:
      return capital(reason.replace(/_/g, " "));
  }
}
export function exclusionReason(reason: string): string {
  if (reason.startsWith("missing_slot:")) return `Missing ${reason.slice(13).replace(/_/g, " ")}`;
  switch (reason) {
    case "suppressed_address":
      return "On your do-not-email list";
    case "suppressed_domain":
      return "Company on your do-not-email list";
    case "previously_emailed":
      return "Already emailed from this account";
    default:
      return capital(reason.replace(/_/g, " "));
  }
}
const EVENTS: Record<string, string> = {
  campaign_created: "Created",
  campaign_updated: "Edited",
  campaign_updated_reapproval_required: "Edited, needs your approval again",
  campaign_approved: "Approved",
  campaign_delta_approved: "New people approved",
  campaign_resumed: "Resumed",
  recipients_removed: "Left out of this campaign",
  recipients_added: "People added",
  campaign_start_date_changed: "Start date changed",
  mailing_address_shown: "Mailing address shown",
  mailing_address_hidden: "Mailing address hidden",
  email_edited: "One email edited",
  email_edit_suggested: "New wording suggested for one email",
  email_edit_discarded: "Suggested wording dropped",
  campaign_paused: "Paused",
  campaign_stopped: "Stopped",
  campaign_completed: "Finished",
  approval_expired: "Approval ran out",
  recipient_replied: "Someone replied",
  recipient_bounced: "An email bounced",
  recipient_unsubscribed: "Someone unsubscribed",
  recipient_suppressed_pre_send: "Skipped before sending",
  send_failed: "An email failed to send",
  send_unknown: "An email may or may not have sent",
};
export const eventText = (type: string) => EVENTS[type] ?? capital(type.replace(/_/g, " "));
export function actorText(actor: string): string {
  switch (actor) {
    case "desktop":
      return "You, on the Mac";
    case "remote":
      return "You, on iPhone or the other Mac";
    case "mcp":
    case "agent":
      return "An agent";
    case "runner":
      return "CXMail";
    default:
      return capital(actor);
  }
}

// ── The email check ───────────────────────────────────────────────────────────

/** "The subject is too long; it asks for two things" */
export const why = (reasons: string[]) => capital(reasons.join("; "));

/** What the email check said about one email. */
export function checkSentence(check: WordsCheck | null): string {
  if (!check) return "";
  const because = why(check.reasons);
  switch (check.state) {
    case "passed":
      return "Passed the email check.";
    case "allowed":
      return `You chose to send this anyway.${because && ` ${because}.`}`;
    case "held":
      return `Held by the email check, so it won’t send.${because && ` ${because}.`}`;
    default:
      return "Not checked yet. It won’t send until it is.";
  }
}
export const checkStops = (check: WordsCheck | null | undefined) =>
  Boolean(check) && check!.state !== "passed" && check!.state !== "allowed";

/** "74 passed · 2 held". Zero counts are left out. */
export function checkCounts(c: EmailCheck): string {
  return (
    [
      [c.passed, "passed"],
      [c.held, "held"],
      [c.unchecked, "not checked yet"],
      [c.allowed, "sending anyway"],
    ] as const
  )
    .filter(([n]) => n > 0)
    .map(([n, word]) => `${n} ${word}`)
    .join(" · ");
}

// ── Where a campaign stands ───────────────────────────────────────────────────

export const isFinished = (c: Pick<CampaignSummary, "status">) => c.status === "completed" || c.status === "stopped";
export const isActive = (c: Pick<CampaignSummary, "status">) => c.status === "approved" || c.status === "sending";
/** Zero send rows in any status: nothing was ever handed to SMTP. */
export const neverSent = (c: Pick<CampaignSummary, "counts">) => c.counts?.sends_total === 0;
/** A person may delete any campaign that never sent anything, unless it is mid-send. */
export const canDelete = (c: CampaignSummary) => neverSent(c) && c.status !== "sending";
/** The start date can change until anything is sent; the backend enforces the same rule. */
export const canMoveStart = (c: CampaignSummary) => !isFinished(c) && neverSent(c);
const ready = (c: CampaignSummary) => c.step_count > 0 && c.counts.eligible > 0;

const STOP_RULES = ["bounce_threshold", "unsubscribe_threshold", "sender_disabled"];
export const stoppedByRule = (c: CampaignSummary) =>
  c.status === "paused" && STOP_RULES.includes(c.pause_reason ?? "");
/** Paused, and its approval no longer covers it, so only a new approval restarts it. */
export function approvalLapsed(c: CampaignSummary, now = new Date()): boolean {
  if (c.status !== "paused") return false;
  if (c.pause_reason === "approval_expired" || c.pause_reason === "fingerprint_mismatch") return true;
  const ends = parseTime(c.latest_approval?.expires_at);
  return ends !== null && ends <= now;
}
/** What the button at the top offers. One paused before anybody approved it has
 * nothing to resume. */
export function reviewMode(c: CampaignSummary): "approve" | "resume" | null {
  if (isFinished(c)) return null;
  if (c.status === "draft") return ready(c) ? "approve" : null;
  if (c.needs_reapproval || approvalLapsed(c)) return "approve";
  if (c.status === "paused") return c.latest_approval ? "resume" : "approve";
  return null;
}

export type CampaignGroup = "needs" | "sending" | "soon" | "rest";
export const GROUPS: [CampaignGroup, string][] = [
  ["needs", "Needs you"],
  ["sending", "Sending"],
  ["soon", "Coming up"],
  ["rest", "Paused, drafts and finished"],
];
export function groupOf(c: CampaignSummary): CampaignGroup {
  if (isFinished(c)) return "rest";
  if ((c.edits_waiting ?? 0) > 0 || c.needs_reapproval || c.pause_reason === "approval_expired" || stoppedByRule(c))
    return "needs";
  if (c.status === "draft") return ready(c) ? "needs" : "rest";
  if (isActive(c)) return c.counts.sends_sent > 0 ? "sending" : "soon";
  return "rest";
}

/** In the order the list shows them. */
export const listed = (all: CampaignSummary[]) => GROUPS.flatMap(([g]) => all.filter((c) => groupOf(c) === g));

/** "3 emails", or "emails to 42 people" when each person can get more than one. */
export const amount = (c: Pick<CampaignSummary, "step_count">, n: number) =>
  c.step_count <= 1 ? emails(n) : `emails to ${people(n)}`;
function results(c: CampaignSummary): string {
  const sent = `${c.counts.sends_sent.toLocaleString()} sent`;
  return c.counts.replied ? `${sent}, ${count(c.counts.replied, "reply", "replies")}` : sent;
}

/** The line under a campaign's name in the list. */
export function listLine(c: CampaignSummary, now = new Date()): string {
  const t = c.counts;
  if (c.status === "completed") return `Finished, ${results(c)}`;
  if (c.status === "stopped") return neverSent(c) ? "Stopped, never sent" : `Stopped, ${results(c)}`;
  if (c.edits_waiting) return `${emails(c.edits_waiting)} ${c.edits_waiting === 1 ? "has" : "have"} new wording`;
  if (c.pause_reason === "experiment_review") return "New wording to approve";
  if (c.needs_reapproval)
    return c.reapproval_kind === "delta"
      ? `${count(t.delta_new_recipients, "new person", "new people")} to approve`
      : "Changed since you approved it";
  if (c.status === "draft")
    return ready(c) ? `${capital(amount(c, t.pending))} to approve` : c.step_count ? "Draft, nobody on it yet" : "Draft, no emails yet";
  if (c.status === "paused") {
    if (stoppedByRule(c) || approvalLapsed(c, now)) return pauseReason(approvalLapsed(c, now) ? "approval_expired" : c.pause_reason!);
    const typed = c.pause_reason && !/^(desktop|remote)_pause$/.test(c.pause_reason);
    return typed ? `Paused: ${pauseReason(c.pause_reason!)}` : "Paused";
  }
  if (t.sends_sent > 0) return results(c);
  const day = firstSendDay(c);
  return `${capital(amount(c, t.pending))}, ${day && day > now ? longDay(day) : "ready to go"}`;
}

// ── Who is on it ──────────────────────────────────────────────────────────────

const ORGANIZATION = ["brand", "company", "school", "organization", "business", "artist"];
const PERSON = ["greeting_name", "first_name", "name", "greeting"];
/** Greetings for when nobody's name is known. */
const NOBODY = new Set(["there", "team", "all", "everyone", "folks", "friends"]);

/** Who an email is to: their company or act, then their own name, then the address. */
export function nameOf(r: Pick<CampaignRecipient, "slots" | "email">): string {
  for (const key of [...ORGANIZATION, ...PERSON]) {
    const value = r.slots?.[key]?.trim();
    if (value && value.length <= 80 && !value.includes("\n") && !NOBODY.has(value.toLowerCase())) return value;
  }
  return r.email;
}
export function subjectOf(d: CampaignDetail, r: CampaignRecipient): string {
  const first = d.steps.find((s) => s.step_order === 1) ?? d.steps[0];
  return d.subjects?.[r.id] ?? fillParts(first?.subject_template ?? "", r.slots ?? {});
}

/** People added since the approval, when only they need a new one. */
export function newPeople(d: CampaignDetail): CampaignRecipient[] {
  if (!d.summary.needs_reapproval || d.summary.reapproval_kind !== "delta") return [];
  return d.recipients.filter((r) => r.status !== "excluded" && !r.approved_at);
}

export interface Row {
  id: number;
  name: string;
  line: string;
  status: string | null;
  /** Someone the campaign can't move on for until a person decides. */
  needs: boolean;
  search: string;
}
export interface Everyone {
  needs: Row[];
  /** New people first. */
  emails: Row[];
  leftOut: Row[];
}

const STATUS: Record<string, string | null> = { pending: null, active: "Sent", done: "Sent" };

/** Everyone on a campaign, as the list beside the email shows them. `check` is the
 * check on the words on screen, which a waiting plan replaces. */
export function everyone(d: CampaignDetail, plan: CampaignPlan | null, check: EmailCheck | null | undefined): Everyone {
  const planned = new Map(plan?.assignments.map((a) => [a.id, a.subject]));
  const edits = new Map((d.edits ?? []).map((e) => [e.recipient_id, e]));
  const checked = new Map((check?.emails ?? []).map((e) => [e.recipient_id, e]));
  const fresh = new Set(newPeople(d).map((r) => r.id));
  const done = isFinished(d.summary);
  const seen = new Map<string, number>();
  for (const r of d.recipients) seen.set(nameOf(r), (seen.get(nameOf(r)) ?? 0) + 1);

  const out: Everyone = { needs: [], emails: [], leftOut: [] };
  const added: Row[] = [];
  for (const r of d.recipients) {
    const name = nameOf(r);
    const subject = planned.get(r.id) ?? subjectOf(d, r);
    // Two people at one place read the same, so those show the address.
    const line = !subject || ((seen.get(name) ?? 0) > 1 && name !== r.email) ? r.email : subject;
    const row: Row = { id: r.id, name, line, status: null, needs: false, search: `${name}\n${r.email}\n${subject}`.toLowerCase() };
    if (r.status === "excluded") {
      if (r.exclude_reason === "removed") out.leftOut.push(row);
      continue;
    }
    const edit = edits.get(r.id);
    const state = checked.get(r.id)?.state;
    const isNew = fresh.has(r.id);
    const label = r.status in STATUS ? STATUS[r.status] : capital(r.status);
    const waits = !done && state === "unchecked" && "not checked yet";
    row.status = isNew ? (waits ? `New, ${waits}` : "New") : waits ? capital(waits) : label;
    row.search += `\n${row.status ?? ""}`.toLowerCase();
    if (!done && (edit || state === "held")) {
      const held = edit?.stale ? "The email changed since" : edit ? "New wording is ready" : "Held by the email check";
      out.needs.push({ ...row, line: held, needs: true });
      continue;
    }
    (isNew ? added : out.emails).push(row);
  }
  // New wording before what the check held.
  out.needs.sort((a, b) => Number(edits.has(b.id)) - Number(edits.has(a.id)));
  out.emails.unshift(...added);
  return out;
}

/** People skipped by a rule, by reason. Not the ones a person left out. */
export function skipped(d: CampaignDetail): { reason: string; emails: string[] }[] {
  const groups = new Map<string, string[]>();
  for (const r of d.recipients) {
    if (r.status !== "excluded" || r.exclude_reason === "removed") continue;
    const reason = r.exclude_reason ?? "excluded";
    groups.set(reason, [...(groups.get(reason) ?? []), r.email]);
  }
  return [...groups].map(([reason, list]) => ({ reason, emails: list }));
}

/** What the check stopped, or hasn't read yet, and a person can release. It can be a
 * follow-up, after their first email went out and nothing can be edited. */
export function releasable(d: CampaignDetail, check: EmailCheck | null | undefined, id: number): CheckedEmail | null {
  if (isFinished(d.summary)) return null;
  return check?.emails.find((e) => e.recipient_id === id && e.state !== "allowed" && e.can_allow) ?? null;
}

/** People whose first email won't go out as things stand. */
export function onHold(d: CampaignDetail, check: EmailCheck | null | undefined): number {
  const held = new Set([
    ...(d.edits ?? []).map((e) => e.recipient_id),
    ...(check?.emails ?? []).filter((e) => e.state !== "allowed").map((e) => e.recipient_id),
  ]);
  return d.recipients.filter((r) => r.status === "pending" && held.has(r.id)).length;
}

// ── The headline ──────────────────────────────────────────────────────────────

export interface Headline {
  state: string;
  tone: "good" | "warn" | "bad" | "quiet";
  big: string;
  note: string;
}

/** What goes out, when, and whether it needs you. `detail` is null while it loads, and
 * stays null if it can't: what the check holds isn't known then, so nothing is promised. */
export function headline(
  c: CampaignSummary,
  detail: CampaignDetail | null,
  plan: CampaignPlan | null,
  check: EmailCheck | null | undefined,
  now = new Date(),
): Headline {
  const t = c.counts;
  const hold = Math.min(detail ? onHold(detail, check) : (c.edits_waiting ?? 0), t.pending);
  const going = t.pending - hold;
  const held = detail !== null && hold > 0 && `${hold.toLocaleString()} ${going > 0 ? "more " : ""}${hold === 1 ? "is" : "are"} on hold.`;
  const day = firstSendDay(c);
  const ahead = day !== null && day > now;
  const left = t.pending > 0 && `${people(t.pending)} still to email.`;
  const say = (state: string, tone: Headline["tone"], big: string, ...note: (string | false | null | undefined)[]): Headline => ({
    state,
    tone,
    big,
    note: sentence(note),
  });

  if (c.status === "completed") return say("Finished", "quiet", results(c), "Nothing more goes out.");
  if (c.status === "stopped")
    return say("Stopped", "quiet", neverSent(c) ? "Stopped before anything went out" : results(c), "Nothing more goes out.");
  if (plan || (c.pause_reason === "experiment_review" && c.needs_reapproval))
    return isActive(c) && plan
      ? say("Waiting for your approval", "warn", `New wording is ready for ${people(plan.assignments.length)}`, "The earlier wording keeps sending until you approve it.")
      : say("Waiting for your approval", "warn", "New wording is ready", "Nothing sends until you approve it.");
  if (c.needs_reapproval || (approvalLapsed(c, now) && c.pause_reason === "fingerprint_mismatch"))
    return say(
      "Needs your approval again",
      "warn",
      c.reapproval_kind === "delta" ? `${count(t.delta_new_recipients, "new person", "new people")} added` : "It changed after you approved it",
      "Nothing sends until you approve it again.",
    );
  if (approvalLapsed(c, now))
    return say(
      "Your approval ran out",
      "warn",
      t.pending > 0 ? `${people(t.pending)} still to email` : "Some follow-ups are still to go",
      "Nothing sends until you approve it again.",
    );
  if (c.status === "paused") {
    if (stoppedByRule(c))
      return say(
        "Paused to protect your address",
        "bad",
        pauseReason(c.pause_reason!),
        c.pause_reason === "bounce_threshold" && `${t.bounced} of ${t.sends_sent} came back.`,
        left,
      );
    const reason = c.pause_reason && !/^(desktop|remote)_pause$/.test(c.pause_reason) && pauseReason(c.pause_reason);
    return say("Paused", "warn", "Nothing is going out", reason && reason.replace(/[.!?]?$/, "."), left);
  }
  if (c.status === "draft") {
    if (!ready(c)) return say("Draft", "quiet", "Not ready to approve", c.step_count ? "It has nobody to send to yet." : "It has no emails yet.");
    const fine = check?.passed ?? 0;
    const allowed = check?.allowed ?? 0;
    const stopped = check ? check.held + check.unchecked : 0;
    const finish = parseDay(detail?.performance?.forecast.finish?.slice(0, 10));
    return say(
      "Waiting for your approval",
      "warn",
      going <= 0
        ? "Nothing would go out yet"
        : detail
          ? `${capital(amount(c, going))} would start ${ahead ? longDay(day) : "as soon as you approve"}`
          : `${capital(amount(c, t.pending))} ${t.pending === 1 && c.step_count <= 1 ? "is" : "are"} waiting for you`,
      check && fine + allowed + stopped > 0 &&
        (stopped || allowed
          ? sentence([
              `${fine.toLocaleString()} passed the email check.`,
              allowed > 0 && `${allowed.toLocaleString()} ${allowed === 1 ? "goes" : "go"} out anyway.`,
              stopped > 0 && `${stopped.toLocaleString()} won’t send yet.`,
            ])
          : fine === 1
            ? "It passed the email check."
            : `All ${fine.toLocaleString()} passed the email check.`),
      finish && finish > (day ?? now) && `Should finish by ${monthDay(finish)}.`,
    );
  }
  // Approved, or already sending.
  // The list's own time comes from the schedule alone, so it can name one when nothing may send.
  const next = parseTime(detail && (detail.performance?.forecast.next ?? detail.summary.next_send_at));
  if (t.sends_sent > 0)
    return say("Sending", "good", results(c), next && `Next one around ${soon(next, now)}.`, going > 0 && `${people(detail ? going : t.pending)} still to email.`, held);
  // Handed to the mail server, and the answer isn't recorded yet.
  if (t.sends_total - t.sends_unknown - t.sends_failed > 0) return say("Sending", "good", "The first email is going out now", held);
  if (going <= 0)
    return hold > 0
      ? say("Approved", "good", "Nothing can go out yet", `${capital(amount(c, hold))} ${hold === 1 && c.step_count <= 1 ? "is" : "are"} on hold.`)
      : say("Approved", "good", "Nobody is waiting for a first email");
  if (!detail)
    return ahead
      ? say("Approved", "good", `Set to start ${longDay(day)}`, `Starting at ${hour(c.window_start_hour)}.`)
      : say("Approved", "good", "Ready to go");
  const calm = hold === 0 && "Nothing needs you.";
  const one = going === 1 && c.step_count <= 1;
  if (ahead) {
    // More than a day's worth only starts then.
    const verb = going > c.daily_cap ? "start" : one ? "goes out" : "go out";
    return say("Approved", "good", `${capital(amount(c, going))} ${verb} ${longDay(day)}`, `Starting at ${hour(c.window_start_hour)}.`, held, calm);
  }
  return say("Approved", "good", `${capital(amount(c, going))} ${one ? "is" : "are"} ready to go`, next && `The first goes around ${soon(next, now)}.`, held, calm);
}

// ── Approving ─────────────────────────────────────────────────────────────────

/** Only exactly what is on screen can be approved. Wording that isn't applied yet has
 * the fingerprints of the campaign as it will be, so its people are compared instead. */
export function covers(p: CampaignPreview | null, d: CampaignDetail | null, plan: CampaignPlan | null = null): boolean {
  if (!p || !d || p.campaign_id !== d.summary.id || p.terms_sha256 !== d.terms_sha256) return false;
  if (!plan || plan.staged) return p.steps_sha256 === d.steps_sha256 && p.list_sha256 === d.list_sha256;
  const pending = new Map(d.recipients.filter((r) => r.status === "pending").map((r) => [r.id, r.email]));
  return plan.assignments.length === pending.size && plan.assignments.every((a) => pending.get(a.id) === a.email);
}

/** "4 emails", "emails to 42 people", or only the new people when just they need it. */
export function approveAmount(c: CampaignSummary, p: CampaignPreview | null): string {
  if (p?.needs_reapproval && p.reapproval_kind === "delta" && p.delta_new_count > 0)
    return count(p.delta_new_count, "new person", "new people");
  // The approval also covers people already emailed, so a count would not match the headline.
  if (c.counts.sends_sent > 0) return "the rest";
  return amount(c, p?.eligible_count ?? c.counts.pending);
}

export interface Question {
  title: string;
  who: string;
  facts: [string, string][];
  later: string;
}
/** The one question before anything is approved. */
export function approveQuestion(
  c: CampaignSummary,
  d: CampaignDetail | null,
  p: CampaignPreview,
  plan: CampaignPlan | null,
  now = new Date(),
): Question {
  const mode = plan ? "approve" : reviewMode(c);
  const steps = Math.max(1, plan ? 2 : p.steps.length);
  const ahead = firstSendDay(c);
  const facts: Question["facts"] = [
    ["Starts", ahead && ahead > now ? `${longDay(ahead)}, ${hour(c.window_start_hour)}` : "As soon as sending hours allow"],
    // Prepared wording can change the name people see.
    ["From", plan ? `${plan.sender_name}, ${p.sender_email}` : p.sender_email],
  ];
  if (p.eligible_count > p.daily_cap) facts.push(["Each day", `Up to ${emails(p.daily_cap)}`]);
  const check = plan ? p.email_check : d?.email_check;
  const hold = d ? onHold(d, check) : 0;
  const held = hold > 0 && `${hold.toLocaleString()} ${hold === 1 ? "is" : "are"} on hold and won’t go out until that’s settled.`;
  const later = sentence([held, mode === "resume" ? "You can pause it again at any time." : "If the wording changes later, you’ll be asked again."]);

  if (plan) {
    const n = plan.assignments.length;
    return {
      title: `Approve the new wording for ${people(n)}?`,
      who: sentence([
        "It replaces the campaign’s earlier text for them.",
        plan.continuing > 0 &&
          `${people(plan.continuing)} already emailed ${plan.continuing === 1 ? "stays" : "stay"} on the earlier wording.`,
      ]),
      facts,
      later,
    };
  }
  const title = mode === "resume" ? "Resume sending?" : `Approve ${approveAmount(c, p)}?`;
  if (p.needs_reapproval && p.reapproval_kind === "delta") {
    const added = d ? newPeople(d).map(nameOf) : [];
    const who =
      added.length === p.delta_new_count && added.length > 0 && added.length <= 4
        ? `It adds ${names(added)}.`
        : "The new people are marked in the list.";
    return { title, who: `${who} Everyone you approved before stays approved.`, facts, later };
  }
  if (mode === "resume" || c.counts.sends_sent > 0) {
    const n = c.counts.pending;
    const who = n === 0 ? "Follow-ups go out to the people already emailed." : `${people(n)} ${n === 1 ? "hasn’t" : "haven’t"} had an email yet.`;
    return { title, who, facts, later };
  }
  const all = (d?.recipients ?? []).filter((r) => r.status !== "excluded").map(nameOf);
  const n = p.eligible_count;
  const to =
    all.length === n && n > 0 && n <= 4 ? `${n === 1 ? "It goes" : "They go"} to ${names(all)}` : `${n === 1 ? "It goes" : "They go"} to ${people(n)}`;
  return { title, who: `${to}${steps > 1 ? `, up to ${emails(n * steps)} counting follow-ups` : ""}.`, facts, later };
}

/** The backend names a stale screen for other callers. A person reads the rest. */
/** The change was sent and its answer never arrived, so it may have gone through. Anything
 * else is a refusal: nothing was approved, whatever the campaign does now. */
export function answerLost(err: unknown): boolean {
  return /may have gone through|outcome unknown|version can’t read/i.test(plainError(err));
}

/** After a lost answer: it runs on an approval of these words and people, on the schedule
 * that was on screen. */
export function runsAsShown(c: CampaignSummary, p: CampaignPreview): boolean {
  const same = (["start_date", "window_days", "window_start_hour", "window_end_hour", "daily_cap", "min_gap_seconds", "max_gap_seconds", "approval_ttl_days"] as const).every(
    (key) => (c[key] ?? null) === (p[key] ?? null),
  );
  return (
    same &&
    isActive(c) &&
    !c.needs_reapproval &&
    c.latest_approval?.steps_sha256 === p.steps_sha256 &&
    c.latest_approval.list_sha256 === p.list_sha256
  );
}

export function plainError(err: unknown): string {
  return capital((err instanceof Error ? err.message : String(err)).replace(/^.*fingerprint_mismatch: /, ""));
}

// ── Which words are new ───────────────────────────────────────────────────────

/** `next` in pieces, with the words that aren't in `old` marked. */
export function marked(next: string, old: string): { text: string; isNew: boolean }[] {
  const a = old.match(/\S+/g) ?? [];
  const b = next.match(/\s+|\S+/g) ?? [];
  const words = b.flatMap((piece, at) => (/\S/.test(piece) ? [{ piece, at }] : []));
  // Longest common run of words, from the end.
  const best = Array.from({ length: a.length + 1 }, () => new Uint16Array(words.length + 1));
  for (let i = a.length - 1; i >= 0; i--)
    for (let j = words.length - 1; j >= 0; j--)
      best[i][j] = a[i] === words[j].piece ? best[i + 1][j + 1] + 1 : Math.max(best[i + 1][j], best[i][j + 1]);
  const fresh = new Set<number>();
  for (let i = 0, j = 0; j < words.length; ) {
    if (i < a.length && a[i] === words[j].piece) i++, j++;
    else if (i < a.length && best[i + 1][j] >= best[i][j + 1]) i++;
    else fresh.add(words[j++].at);
  }
  // The space between two new words is part of the mark; line breaks aren't.
  const out: { text: string; isNew: boolean }[] = [];
  b.forEach((text, at) => {
    const isNew = fresh.has(at) || (/^ +$/.test(text) && fresh.has(at - 1) && fresh.has(at + 1));
    const last = out[out.length - 1];
    if (last?.isNew === isNew) last.text += text;
    else out.push({ text, isNew });
  });
  return out;
}
