import type { NeedsYouItem } from "@/types/email";
import { toLocalDateTimeInput } from "./dateInput";

type Correction = {
  /** Only row IDs and overrides live here. Message content stays in SQLite. */
  until?: number;
  deadline?: string | null;
  wrongReason?: boolean;
};

export type QueuePreferences = {
  overrides: Record<string, Correction>;
  briefingFirst: boolean;
  notifyAt: string;
  notified: string;
  mutedReasons: string[];
  mutedSenders: string[];
};

const STORAGE = "cxmail.queue.v1";
const defaults: QueuePreferences = {
  overrides: {},
  briefingFirst: false,
  notifyAt: "",
  notified: "",
  mutedReasons: [],
  mutedSenders: [],
};

export function preferences(): QueuePreferences {
  try {
    const parsed = JSON.parse(localStorage.getItem(STORAGE) || "{}");
    if (
      !Array.isArray(parsed.mutedReasons) ||
      !Array.isArray(parsed.mutedSenders) ||
      !parsed.overrides ||
      typeof parsed.overrides !== "object"
    )
      return defaults;
    return { ...defaults, ...parsed };
  } catch {
    return defaults;
  }
}

export function savePreferences(patch: Partial<QueuePreferences>) {
  const next = { ...preferences(), ...patch };
  localStorage.setItem(STORAGE, JSON.stringify(next));
  window.dispatchEvent(new CustomEvent("cxmail:queue-preferences"));
  return next;
}

export function keyOf(item: NeedsYouItem) {
  return JSON.stringify([
    item.lane ?? "needs_response",
    item.account_id,
    item.source_id ?? [item.folder_name, item.uid, item.date],
  ]);
}

/** Undo changes only the fields touched by that operation. A subsequent
 * change to the same field always wins over an older Undo notification. */
export function correct(item: NeedsYouItem, patch: Correction) {
  const { overrides } = preferences();
  const key = keyOf(item);
  const previous = overrides[key] ?? {};
  const value = { ...previous, ...patch };
  const entries = Object.entries(overrides)
    .filter(([k]) => k !== key)
    .slice(-1999);
  savePreferences({
    overrides: { ...Object.fromEntries(entries), [key]: value },
  });
  return () => {
    const latest = preferences().overrides;
    const current = { ...latest[key] };
    for (const name of Object.keys(patch) as (keyof Correction)[]) {
      if (current[name] !== patch[name]) continue;
      Object.assign(current, { [name]: previous[name] });
    }
    savePreferences({ overrides: { ...latest, [key]: current } });
  };
}

export function applyCorrections(
  items: NeedsYouItem[],
  prefs = preferences(),
  now = Date.now(),
): NeedsYouItem[] {
  return items.flatMap((item) => {
    const value = prefs.overrides[keyOf(item)];
    if (!value) return [item];
    if (value.wrongReason || (value.until ?? 0) > now) return [];
    return [
      value.deadline === undefined
        ? item
        : {
            ...item,
            deadline: value.deadline,
            deadline_source: "Your correction",
          },
    ];
  });
}

export const localDay = (date = new Date()) =>
  toLocalDateTimeInput(date).slice(0, 10);

/** Count local weekday boundaries, not 24-hour intervals (DST). */
export function businessDays(date: string, now = new Date()) {
  const day = new Date(date);
  if (!Number.isFinite(day.getTime())) return 0;
  const ordinal = (value: Date) =>
    Date.UTC(value.getFullYear(), value.getMonth(), value.getDate()) / 86400000;
  const days = Math.max(0, ordinal(now) - ordinal(day));
  let count = Math.floor(days / 7) * 5;
  for (let i = 1; i <= days % 7; i++) {
    const weekday = (day.getDay() + i) % 7;
    if (weekday && weekday !== 6) count++;
  }
  return count;
}

export function dueFirst(a: NeedsYouItem, b: NeedsYouItem) {
  return (a.deadline || "9999").localeCompare(b.deadline || "9999");
}

export function reasonKey(item: NeedsYouItem) {
  return item.lane === "promise" ? "promise" : item.action_type;
}

export function senderKey(item: NeedsYouItem) {
  return JSON.stringify([item.account_id, item.from_email?.toLowerCase()]);
}

export function briefing(
  items: NeedsYouItem[],
  prefs = preferences(),
  now = new Date(),
) {
  const today = localDay(now);
  const since = new Date(now);
  since.setDate(since.getDate() - 1);
  since.setHours(0, 0, 0, 0);
  return items
    .filter((i) => {
      if (
        prefs.mutedReasons.includes(reasonKey(i)) ||
        prefs.mutedSenders.includes(senderKey(i))
      )
        return false;
      return (
        i.lane === "promise" ||
        (i.deadline && i.deadline <= today) ||
        (i.lane === "waiting"
          ? businessDays(i.date, now) >= 3
          : Date.parse(i.date) >= since.getTime())
      );
    })
    .sort(dueFirst);
}

export function inNotificationWindow(prefs: QueuePreferences, now: Date) {
  if (
    !/^([01]\d|2[0-3]):[0-5]\d$/.test(prefs.notifyAt) ||
    prefs.notified === localDay(now)
  )
    return false;
  const [hour, minute] = prefs.notifyAt.split(":").map(Number);
  const elapsed = (now.getHours() - hour) * 60 + now.getMinutes() - minute;
  return elapsed >= 0 && elapsed < 30;
}
