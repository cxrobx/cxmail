import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ArrowDown, Ban, CalendarDays, Check, ChevronDown, Clock } from "lucide-react";
import { api } from "@/lib/tauri";
import { useMailStore } from "@/stores/mailStore";
import { useUIStore } from "@/stores/uiStore";
import { useVisibleRows } from "@/hooks/useVisibleRows";
import { formatRelativeDate } from "@/lib/utils";
import EmptyState from "@/components/shared/EmptyState";
import DateTimePickerMenu, {
  formatPresetDate,
} from "@/components/shared/DateTimePickerMenu";
import LoadingSpinner from "@/components/shared/LoadingSpinner";
import { reviewSuggestedReply } from "@/lib/suggestedReply";
import { draftFollowup } from "@/lib/queueDraft";
import {
  applyCorrections,
  briefing,
  businessDays,
  correct,
  dueFirst,
  keyOf,
  localDay,
  preferences,
  reasonKey,
  savePreferences,
  senderKey,
} from "@/lib/queuePreferences";
import type { NeedsYouFeedback, NeedsYouItem } from "@/types/email";

const lanes = [
  ["needs_response", "Needs my response"],
  ["waiting", "Waiting on them"],
  ["briefing", "Briefing"],
] as const;
type Lane = (typeof lanes)[number][0];
const action =
  "rounded px-1.5 py-1 text-xs text-content-muted hover:bg-elevated hover:text-content focus-visible:outline-accent disabled:opacity-50";
const primary =
  "rounded bg-accent/10 px-2 py-1 text-xs font-medium text-accent hover:bg-accent/15 disabled:opacity-50";

function DateAction({
  item,
  track,
  onSelect,
}: {
  item: NeedsYouItem;
  track?: boolean;
  onSelect: (time: string) => void;
}) {
  const tomorrow = new Date();
  tomorrow.setDate(tomorrow.getDate() + 1);
  tomorrow.setHours(9, 0, 0, 0);
  const later = new Date(Date.now() + 3 * 3600000);
  const presets = [
    {
      label: "Later today",
      icon: Clock,
      date: later,
      sublabel: formatPresetDate(later),
    },
    {
      label: "Tomorrow",
      icon: CalendarDays,
      date: tomorrow,
      sublabel: formatPresetDate(tomorrow),
    },
  ];
  if (track && item.deadline) {
    const due = new Date(item.deadline + "T09:00:00");
    if (due.getTime() > Date.now() && due.getTime() !== tomorrow.getTime())
      presets.unshift({
        label: "Due date",
        icon: CalendarDays,
        date: due,
        sublabel: formatPresetDate(due),
      });
  }
  return (
    <DateTimePickerMenu
      title={track ? "Remind me" : "Snooze in Needs You"}
      presets={presets}
      confirmLabel={track ? "Track" : "Snooze"}
      onSelect={onSelect}
    >
      <button className={track ? primary : action}>
        {track ? "Track" : "Snooze"}
      </button>
    </DateTimePickerMenu>
  );
}

function same(item: NeedsYouItem) {
  const s = useMailStore.getState();
  return (
    s.selectedMessageUid === item.uid &&
    s.selectedMessageAccountId === item.account_id &&
    s.selectedMessageFolder === item.folder_name
  );
}

function refresh() {
  window.dispatchEvent(new Event("cxmail:needs-you-changed"));
  window.dispatchEvent(new Event("cxmail:queue-refresh"));
}

function undoToast(message: string, undo: () => Promise<void> | void) {
  useUIStore.getState().addToast({
    type: "info",
    message,
    action: {
      label: "Undo",
      onClick: () => {
        void Promise.resolve()
          .then(undo)
          .then(refresh)
          .catch((e) =>
            useUIStore
              .getState()
              .addToast({ type: "error", message: String(e) }),
          );
      },
    },
  });
}

export default function NeedsYouList() {
  const [items, setItems] = useState<NeedsYouItem[]>([]);
  const [loading, setLoading] = useState(true);
  const [prefs, setPrefs] = useState(preferences);
  const [lane, setLane] = useState<Lane>(() =>
    sessionStorage.getItem("cxmail.openBriefing") || prefs.briefingFirst
      ? "briefing"
      : "needs_response",
  );
  const [options, setOptions] = useState(false);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState<string | null>(null);
  const [expanded, setExpanded] = useState<string | null>(null);
  const [today, setToday] = useState(localDay);
  const generation = useRef(0);
  const selectedUid = useMailStore((s) => s.selectedMessageUid);
  const selectedAccount = useMailStore((s) => s.selectedMessageAccountId);
  const selectedFolder = useMailStore((s) => s.selectedMessageFolder);
  const setSelectedMessage = useMailStore((s) => s.setSelectedMessage);
  const load = useCallback(async () => {
    const request = ++generation.current;
    try {
      const data = await api.needsYou.list();
      if (request === generation.current) {
        setItems(data);
        setError("");
      }
    } catch (e) {
      if (request === generation.current) setError(String(e));
    } finally {
      if (request === generation.current) setLoading(false);
    }
  }, []);
  useEffect(() => {
    const events = [
      "cxmail:refresh-messages",
      "cxmail:intelligence-updated",
      "cxmail:queue-refresh",
      "focus",
    ];
    const open = () => {
      sessionStorage.removeItem("cxmail.openBriefing");
      setLane("briefing");
    };
    const settings = () => setPrefs(preferences());
    if (sessionStorage.getItem("cxmail.openBriefing")) open();
    void load();
    events.forEach((event) => window.addEventListener(event, load));
    window.addEventListener("cxmail:open-briefing", open);
    window.addEventListener("cxmail:queue-preferences", settings);
    const tick = setInterval(() => setToday(localDay()), 60_000);
    return () => {
      generation.current++;
      clearInterval(tick);
      events.forEach((event) => window.removeEventListener(event, load));
      window.removeEventListener("cxmail:open-briefing", open);
      window.removeEventListener("cxmail:queue-preferences", settings);
    };
  }, [load]);

  const rows = useMemo(() => {
    const all = applyCorrections(items, prefs);
    return {
      needs_response: all
        .filter((i) => (i.lane ?? "needs_response") === "needs_response")
        .sort(dueFirst),
      waiting: all.filter((i) => i.lane === "waiting").sort(dueFirst),
      briefing: briefing(all, prefs),
    };
  }, [items, prefs, today]);
  const visible = rows[lane];
  const navigation = useMemo(() => {
    const seen = new Set<string>();
    return visible
      .filter((item) => {
        const id = JSON.stringify([
          item.account_id,
          item.folder_name,
          item.uid,
        ]);
        if (seen.has(id)) return false;
        seen.add(id);
        return true;
      })
      .map((item) => ({ ...item, thread_root_id: item.thread_key }));
  }, [visible]);
  useVisibleRows(navigation);

  const perform = async (item: NeedsYouItem, command: () => Promise<void>) => {
    if (busy) return;
    setBusy(keyOf(item));
    setError("");
    try {
      await command();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(null);
    }
  };
  const hide = (
    item: NeedsYouItem,
    patch: Parameters<typeof correct>[1],
    message: string,
  ) => {
    const undo = correct(item, patch);
    undoToast(message, undo);
    window.dispatchEvent(new Event("cxmail:needs-you-changed"));
    setExpanded(null);
    if (same(item) && !useMailStore.getState().inlineComposeTarget)
      setSelectedMessage(null);
  };
  const mark = (item: NeedsYouItem, kind: NeedsYouFeedback) =>
    perform(item, async () => {
      const id = await api.needsYou.mark(item.members, kind);
      undoToast(
        kind === "not_important" ? "Marked as not important" : "Marked as a false positive",
        () => api.needsYou.restoreMark(id),
      );
      setExpanded(null);
      setItems((old) => old.filter((i) => keyOf(i) !== keyOf(item)));
      if (same(item) && !useMailStore.getState().inlineComposeTarget)
        setSelectedMessage(null);
      refresh();
    });
  const done = (item: NeedsYouItem) =>
    perform(item, async () => {
      if (item.lane === "promise" && !item.reminder_id) {
        hide(item, { wrongReason: true }, "Promise dismissed");
        return;
      }
      if (item.lane === "promise" && item.reminder_id) {
        await api.followup.dismiss(item.reminder_id);
        undoToast("Promise completed", () =>
          api.needsYou.restorePromise(item.reminder_id!),
        );
      } else {
        const { account_id, folder_name, uid } = item;
        const token = await api.needsYou.dismissGroup(
          item.members?.length
            ? item.members
            : [{ account_id, folder_name, uid, source_id: item.source_id }],
        );
        undoToast("Done in Needs You", () => api.needsYou.restoreGroup(token));
      }
      generation.current++;
      setItems((old) => old.filter((i) => keyOf(i) !== keyOf(item)));
      window.dispatchEvent(new Event("cxmail:needs-you-changed"));
      if (same(item) && !useMailStore.getState().inlineComposeTarget)
        setSelectedMessage(null);
    });
  const choose = (item: NeedsYouItem) =>
    setSelectedMessage(item.uid, item.account_id, item.folder_name);
  const saveNotify = async (time: string) => {
    if (
      time &&
      (typeof Notification === "undefined" ||
        (Notification.permission !== "granted" &&
          (await Notification.requestPermission()) !== "granted"))
    ) {
      setError("Enable notifications for CXMail to receive a briefing.");
      return;
    }
    setError("");
    savePreferences({ notifyAt: time });
  };

  if (loading) return <LoadingSpinner className="h-full" />;
  return (
    <div className="h-full overflow-auto">
      <div className="border-b border-border-subtle px-3 pb-2 pt-3">
        <div className="flex items-center justify-between px-1">
          <h2 className="text-base font-semibold tracking-tight text-content">
            {lane === "briefing" ? "Today" : "Needs You"}
          </h2>
          {lane === "briefing" && (
            <button
              className={action}
              aria-expanded={options}
              onClick={() => setOptions(!options)}
            >
              Briefing options
            </button>
          )}
        </div>
        <div
          className="mt-2 flex flex-wrap gap-1"
          role="tablist"
          aria-label="Action queue"
        >
          {lanes.map(([value, label]) => (
            <button
              key={value}
              role="tab"
              aria-selected={lane === value}
              onClick={() => {
                setLane(value);
                setExpanded(null);
              }}
              className={lane === value ? primary : action}
            >
              {label} <span className="tabular-nums">{rows[value].length}</span>
            </button>
          ))}
        </div>
        {lane === "briefing" && (
          <div className="px-1 pt-2 text-xs text-content-muted">
            Due, new since yesterday, promises and requests waiting 3+ weekdays
            {options && (
              <div className="mt-2 grid gap-2 rounded-lg bg-surface p-3">
                <label>
                  <input
                    type="checkbox"
                    checked={prefs.briefingFirst}
                    onChange={(e) =>
                      savePreferences({ briefingFirst: e.target.checked })
                    }
                  />{" "}
                  Open Needs You here
                </label>
                <label>
                  <input
                    type="checkbox"
                    checked={!!prefs.notifyAt}
                    onChange={(e) =>
                      void saveNotify(e.target.checked ? "09:00" : "")
                    }
                  />{" "}
                  Daily notification
                </label>
                {prefs.notifyAt && (
                  <label>
                    For 30 minutes from{" "}
                    <input
                      aria-label="Daily briefing time"
                      type="time"
                      className="rounded bg-elevated p-1"
                      value={prefs.notifyAt}
                      onChange={(e) => void saveNotify(e.target.value)}
                    />{" "}
                    while CXMail is open
                  </label>
                )}
                {prefs.mutedSenders.length + prefs.mutedReasons.length > 0 && (
                  <button
                    className={action}
                    onClick={() =>
                      savePreferences({ mutedSenders: [], mutedReasons: [] })
                    }
                  >
                    Unmute all senders and reasons
                  </button>
                )}
              </div>
            )}
          </div>
        )}
      </div>
      {error && (
        <div role="alert" className="px-4 py-2 text-xs text-error">
          {error}{" "}
          <button className="underline" onClick={() => void load()}>
            Retry
          </button>
        </div>
      )}
      {!visible.length && !error && (
        <EmptyState
          icon={Check}
          title={
            lane === "waiting" ? "No outstanding replies" : "You’re caught up"
          }
          description={
            lane === "briefing"
              ? "Nothing needs your attention today."
              : lane === "waiting"
                ? "Tracked requests and unanswered messages to past correspondents appear here."
                : "New requests and decisions will appear here."
          }
        />
      )}
      {visible.map((item, index) => {
        const key = keyOf(item);
        const selected =
          selectedUid === item.uid &&
          selectedAccount === item.account_id &&
          selectedFolder === item.folder_name;
        const promise = item.lane === "promise";
        const waiting = item.lane === "waiting";
        const age = businessDays(item.date);
        const repeats = item.duplicate_count ?? 1;
        const next = visible
          .slice(index + 1)
          .find((i) => i.source_id !== item.source_id || i.uid !== item.uid);
        return (
          <article
            key={key}
            className={`border-b border-border-subtle ${selected ? "bg-accent/10" : ""}`}
          >
            <button
              onClick={() => choose(item)}
              className="block w-full min-w-0 px-4 pb-1 pt-3 text-left hover:bg-surface"
            >
              <span className="flex items-center gap-2 text-sm">
                <span
                  className={`truncate text-content ${item.is_read ? "font-medium" : "font-semibold"}`}
                >
                  {promise ? "Promised to " : waiting ? "To " : ""}
                  {item.from_name || item.from_email || "Unknown sender"}
                </span>
                {repeats > 1 && (
                  <span className="text-xs text-content-muted">×{repeats}</span>
                )}
                <span className="ml-auto shrink-0 text-xs text-content-muted">
                  {waiting
                    ? `${age} business day${age === 1 ? "" : "s"}`
                    : formatRelativeDate(item.date)}
                </span>
              </span>
              <span className="mt-1 line-clamp-2 text-sm text-content">
                {item.request ||
                  (item.evidence ? `“${item.evidence}”` : item.reason)}
              </span>
              <span className="mt-0.5 block truncate text-xs text-content-muted">
                {item.subject || "(no subject)"}
              </span>
              {item.deadline && (
                <span
                  className={`mt-1 block text-xs font-medium ${item.deadline <= today ? "text-warning" : "text-content-secondary"}`}
                >
                  {item.deadline < today ? "Overdue" : "Due"} · {item.deadline}
                </span>
              )}
              {item.remind_at && (
                <span className="mt-1 block text-xs text-accent">
                  Reminder · {formatPresetDate(new Date(item.remind_at))}
                </span>
              )}
            </button>
            <div className="flex flex-wrap items-center gap-1 px-3 pb-2 pt-1">
              {item.suggestion && (
                <button
                  className={primary}
                  disabled={!!busy}
                  onClick={() =>
                    perform(item, () => reviewSuggestedReply(item))
                  }
                >
                  Review suggested reply
                </button>
              )}
              {waiting && (
                <button
                  className={primary}
                  disabled={!!busy}
                  onClick={() => perform(item, () => draftFollowup(item))}
                >
                  Draft follow-up
                </button>
              )}
              {promise && !item.reminder_id && (
                <DateAction
                  item={item}
                  track
                  onSelect={(time) =>
                    perform(item, async () => {
                      if (!item.source_id || !item.request)
                        throw new Error("Refresh Needs You before tracking.");
                      await api.needsYou.trackPromise(
                        item.source_id,
                        item.request,
                        time,
                      );
                      refresh();
                    })
                  }
                />
              )}
              <button
                className={action}
                disabled={!!busy}
                aria-label={
                  repeats > 1
                    ? `Dismiss all ${repeats} messages from Needs You`
                    : "Done in Needs You"
                }
                onClick={() => done(item)}
              >
                Done
              </button>
              <DateAction
                item={item}
                onSelect={(time) =>
                  hide(
                    item,
                    { until: Date.parse(time) },
                    "Snoozed in Needs You",
                  )
                }
              />
              <button
                className={action + " inline-flex items-center gap-1"}
                aria-expanded={expanded === key}
                onClick={() => setExpanded(expanded === key ? null : key)}
              >
                More <ChevronDown size={12} />
              </button>
              {selected && next && (
                <button
                  className={action + " ml-auto"}
                  onClick={() => choose(next)}
                >
                  Next
                </button>
              )}
            </div>
            {expanded === key && (
              <div className="mx-3 mb-3 rounded-lg bg-surface p-2 text-xs text-content-secondary">
                {item.deadline_source && (
                  <p className="mb-2 break-words">{item.deadline_source}</p>
                )}
                <label>
                  Due{" "}
                  <input
                    type="date"
                    className="rounded bg-elevated p-1"
                    value={item.deadline ?? ""}
                    onChange={(e) => {
                      correct(item, { deadline: e.target.value || null });
                    }}
                  />
                </label>
                <button className={action} onClick={() => choose(item)}>
                  Show source
                </button>
                {waiting || promise ? (
                  <button className={action} onClick={() =>
                    hide(item, { wrongReason: true }, "Hidden from Needs You")
                  }>
                    Hide suggestion
                  </button>
                ) : (
                  <div className="mt-1.5 flex flex-wrap items-center gap-x-1 border-t border-border-subtle pt-1.5">
                    <button className={action + " inline-flex items-center gap-1"}
                      disabled={!!busy} onClick={() => mark(item, "not_important")}
                      title="A real request that doesn’t need your attention">
                      <ArrowDown size={13} /> Not important
                    </button>
                    <button className={action + " inline-flex items-center gap-1"}
                      disabled={!!busy} onClick={() => mark(item, "false_positive")}
                      title="This message didn’t ask you to act">
                      <Ban size={13} /> False positive
                    </button>
                    <button className="ml-auto rounded px-1.5 py-1 text-accent hover:bg-accent/10"
                      onClick={() => {
                        useUIStore.getState().setSettingsOpen(true);
                        window.dispatchEvent(new Event("cxmail:needs-you-settings"));
                      }}>
                      Tune Needs You
                    </button>
                  </div>
                )}
                {item.lane === "promise" && item.source_id && (
                  <button className={action} onClick={()=>perform(item,async()=>{
                    const link=await api.messages.link(item.source_id!,item.account_id,item.folder_name,item.uid);
                    const task=(item.request || item.subject || "Follow up").replace(/\s+/g," ").trim();
                    await writeText(task+"\n"+link);
                    useUIStore.getState().addToast({type:"success",message:"Copied task and message link"});
                  })}>Copy task with link</button>
                )}
                {lane === "briefing" && (
                  <div>
                    {item.from_email && (
                      <button
                        className={action}
                        onClick={() =>
                          savePreferences({
                            mutedSenders: [
                              ...prefs.mutedSenders,
                              senderKey(item),
                            ],
                          })
                        }
                      >
                        Mute sender in briefing
                      </button>
                    )}
                    <button
                      className={action}
                      onClick={() =>
                        savePreferences({
                          mutedReasons: [
                            ...prefs.mutedReasons,
                            reasonKey(item),
                          ],
                        })
                      }
                    >
                      Mute {reasonKey(item).replace("_", " ")} in briefing
                    </button>
                  </div>
                )}
              </div>
            )}
          </article>
        );
      })}
    </div>
  );
}
