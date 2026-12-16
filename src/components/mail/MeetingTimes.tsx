import { useEffect, useRef, useState } from "react";
import { api } from "@/lib/tauri";
import type { GoogleCalendar } from "@/types/email";

type Interval = { start: number; end: number };
const timeZone = Intl.DateTimeFormat().resolvedOptions().timeZone;
const time = (ms: number) =>
  new Date(ms).toLocaleTimeString(undefined, {
    hour: "numeric",
    minute: "2-digit",
  });
const range = (ms: number) => time(ms) + " – " + time(ms + 30 * 60000);
const dayKey = (day: Date) =>
  [
    day.getFullYear(),
    String(day.getMonth() + 1).padStart(2, "0"),
    String(day.getDate()).padStart(2, "0"),
  ].join("-");
const action =
  "rounded-md px-2 py-1 text-xs font-medium text-accent hover:bg-elevated disabled:opacity-50";

export function daySlots(day: string, busy: Interval[], now: number) {
  const first = Date.parse(day + "T09:00:00");
  return Array.from({ length: 16 }, (_, i) => first + i * 1800000).filter(
    (start) =>
      start > now &&
      !busy.some((span) => start < span.end && start + 1800000 > span.start),
  );
}

interface Props {
  accountId: string;
  subject: string;
  recipient?: string;
  onInsert: (suggestion: string) => void;
  onClose: () => void;
}

/** Mounted only after a person opens Find a time. Never present unknown
 * calendars as free, and never invite someone in the course of drafting. */
export default function MeetingTimes({
  accountId,
  subject,
  recipient,
  onInsert,
  onClose,
}: Props) {
  const [day, setDay] = useState(() => {
    const next = new Date();
    do {
      next.setDate(next.getDate() + 1);
    } while ([0, 6].includes(next.getDay()));
    return dayKey(next);
  });
  const [calendars, setCalendars] = useState<GoogleCalendar[]>([]);
  const [ids, setIds] = useState<string[]>([]);
  const [slots, setSlots] = useState<number[]>([]);
  const [selected, setSelected] = useState<number[]>([]);
  const [error, setError] = useState("");
  const [message, setMessage] = useState("");
  const [loading, setLoading] = useState(true);
  const [review, setReview] = useState(false);
  const sequence = useRef(0);
  const locked = useRef(false);
  const primary = calendars.find(
    (c) =>
      c.is_primary &&
      ids.includes(c.gcal_calendar_id) &&
      ["owner", "writer"].includes(c.access_role ?? ""),
  );
  useEffect(() => {
    const req = ++sequence.current;
    api.calendar
      .listGoogleCalendars(accountId)
      .then((res) => {
        if (req !== sequence.current) return;
        if (!res.connected || !res.calendars.length)
          throw new Error(
            "Connect a Google calendar for this account to check availability.",
          );
        setCalendars(res.calendars);
        setIds(
          res.calendars
            .filter((c) => c.selected)
            .map((c) => c.gcal_calendar_id),
        );
      })
      .catch((e) => {
        if (req === sequence.current) setError(String(e));
      })
      .finally(() => {
        if (req === sequence.current) setLoading(false);
      });
    return () => {
      sequence.current++;
    };
  }, [accountId]);

  const run = async (mode: "check" | "insert" | "hold" | "invite") => {
    if (locked.current || !day || !ids.length) return;
    locked.current = true;
    const req = ++sequence.current;
    setLoading(true);
    setError("");
    setMessage("");
    const start = new Date(day + "T00:00:00"),
      end = new Date(start);
    end.setDate(end.getDate() + 1);
    try {
      const busy = await api.calendar.busyIntervals(
        accountId,
        ids,
        start.toISOString(),
        end.toISOString(),
      );
      if (req !== sequence.current) return;
      const fresh = daySlots(day, busy, Date.now());
      setSlots(fresh);
      if (selected.some((t) => !fresh.includes(t))) {
        setSelected(selected.filter((t) => fresh.includes(t)));
        setReview(false);
        throw new Error("Availability changed. Choose a new time.");
      }
      if (mode === "check") {
        if (!fresh.length) setMessage("No openings between 9 AM and 5 PM.");
        else if (!selected.length)
          setSelected([
            fresh[0],
            ...fresh.filter((s) => s >= fresh[0] + 2 * 3600000).slice(0, 1),
          ]);
        return;
      }
      if (!selected.length) return;
      const date = start.toLocaleDateString(undefined, {
        weekday: "long",
        month: "long",
        day: "numeric",
        year: "numeric",
      });
      if (mode === "insert") {
        onInsert(
          date +
            " at " +
            selected.map(range).join(" or ") +
            " (" +
            timeZone +
            ")",
        );
        return;
      }
      if (
        !primary ||
        selected.length !== 1 ||
        (mode === "invite" && (!recipient || !review))
      )
        return;
      const event = (await api.calendar.create({
        account_id: accountId,
        calendar_id: primary.gcal_calendar_id,
        summary:
          (mode === "hold" ? "Hold · " : "") + (subject.trim() || "Meeting"),
        start: new Date(selected[0]).toISOString(),
        end: new Date(selected[0] + 1800000).toISOString(),
        time_zone: timeZone,
        attendees: mode === "invite" && recipient ? [recipient] : [],
        add_meet: false,
      })) as { id: number };
      if (mode === "invite") {
        if (!event?.id || req !== sequence.current) return;
        await api.calendar.sendInvites(event.id);
      }
      setMessage(
        mode === "hold"
          ? "Held on your calendar. No invitations sent."
          : "Invitation sent.",
      );
      setReview(false);
      setSlots([]);
      setSelected([]);
    } catch (e) {
      if (req === sequence.current)
        setError(
          String(e) +
            (mode === "hold" || mode === "invite"
              ? " Check your calendar before trying again."
              : ""),
        );
    } finally {
      locked.current = false;
      if (req === sequence.current) setLoading(false);
    }
  };
  const reset = () => {
    setSlots([]);
    setSelected([]);
    setReview(false);
    setMessage("");
    setError("");
  };
  return (
    <section className="max-h-64 shrink-0 space-y-2 overflow-y-auto border-b border-border-subtle bg-surface px-4 py-3 text-xs text-content-secondary">
      <div className="flex items-center gap-2">
        <b className="text-content">Find a time</b>
        <span>{timeZone} · 30 min</span>
        <button className={action + " ml-auto"} onClick={onClose}>
          Close
        </button>
      </div>
      <div className="flex flex-wrap items-center gap-2">
        <input
          aria-label="Meeting date"
          type="date"
          value={day}
          min={dayKey(new Date())}
          className="rounded bg-elevated p-1"
          disabled={loading}
          onChange={(e) => {
            setDay(e.target.value);
            reset();
          }}
        />
        {calendars.map((c) => (
          <label key={c.id} className="flex items-center gap-1">
            <input
              type="checkbox"
              disabled={loading}
              checked={ids.includes(c.gcal_calendar_id)}
              onChange={(e) => {
                reset();
                setIds(
                  e.target.checked
                    ? [...ids, c.gcal_calendar_id]
                    : ids.filter((id) => id !== c.gcal_calendar_id),
                );
              }}
            />
            {c.summary ?? c.gcal_calendar_id}
          </label>
        ))}
        <button
          className={action}
          disabled={!ids.length || !day || loading}
          onClick={() => void run("check")}
        >
          {loading ? "Checking…" : "Check availability"}
        </button>
      </div>
      {!!slots.length && (
        <>
          <div className="flex flex-wrap gap-1">
            {slots.map((t) => (
              <button
                key={t}
                disabled={loading}
                aria-pressed={selected.includes(t)}
                className={action + " aria-pressed:bg-accent/15"}
                onClick={() => {
                  setReview(false);
                  setSelected(
                    selected.includes(t)
                      ? selected.filter((x) => x !== t)
                      : [...selected.slice(-1), t].sort((a, b) => a - b),
                  );
                }}
              >
                {time(t)}
              </button>
            ))}
          </div>
          <div className="flex flex-wrap items-center gap-1">
            <button
              className={action}
              disabled={!selected.length || loading}
              onClick={() => void run("insert")}
            >
              Insert times
            </button>
            {primary && selected.length === 1 && (
              <>
                <button
                  className={action}
                  disabled={loading}
                  onClick={() => void run("hold")}
                >
                  Hold without guests
                </button>
                {recipient && (
                  <button
                    className={action}
                    disabled={loading}
                    onClick={() => setReview(!review)}
                  >
                    Review invitation
                  </button>
                )}
              </>
            )}
          </div>
          {review && (
            <p>
              {subject || "Meeting"} · {day} · {range(selected[0])} · {timeZone}{" "}
              · {recipient}
              <button
                className={action}
                disabled={loading}
                onClick={() => void run("invite")}
              >
                Send invitation
              </button>
            </p>
          )}
        </>
      )}
      {error && (
        <p role="alert" className="text-warning">
          {error}
        </p>
      )}
      {message && <p role="status">{message}</p>}
    </section>
  );
}
