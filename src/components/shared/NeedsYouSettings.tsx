import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { api } from "@/lib/tauri";
import {
  applyCorrections,
  correct,
  keyOf,
  preferences,
} from "@/lib/queuePreferences";
import { useMailStore } from "@/stores/mailStore";
import { useUIStore } from "@/stores/uiStore";
import type {
  NeedsYouHistory,
  NeedsYouItem,
  NeedsYouPattern,
} from "@/types/email";

const tabs = ["Marked", "Suggestions", "Rules"] as const;
type Tab = (typeof tabs)[number];
const link =
  "shrink-0 rounded px-2 py-1.5 text-accent hover:bg-accent/10 disabled:opacity-50";

function Row({
  title,
  detail,
  children,
}: {
  title: string;
  detail: ReactNode;
  children: ReactNode;
}) {
  return (
    <div className="flex items-center justify-between gap-3 border-b border-border-subtle py-3">
      <div className="min-w-0 space-y-1 [overflow-wrap:anywhere]">
        <p className="font-medium text-content">{title}</p>
        <div className="leading-relaxed">{detail}</div>
      </div>
      {children}
    </div>
  );
}

function Scope({ pattern }: { pattern: NeedsYouPattern }) {
  return (
    <>
      {pattern.account} · {pattern.sender}
      <br />
      {pattern.subject}
    </>
  );
}

export default function NeedsYouSettings() {
  const [tab, setTab] = useState<Tab>("Marked");
  const [history, setHistory] = useState<NeedsYouHistory>();
  const [queue, setQueue] = useState<NeedsYouItem[]>([]);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [limit, setLimit] = useState(30);
  const generation = useRef(0);
  const load = useCallback(async () => {
    const request = ++generation.current;
    try {
      const [data, items] = await Promise.all([
        api.needsYou.history(),
        api.needsYou.unfiltered(),
      ]);
      if (request !== generation.current) return;
      setHistory(data);
      setQueue(
        items.filter(
          (item) => (item.lane ?? "needs_response") === "needs_response",
        ),
      );
      setError("");
    } catch (e) {
      if (request === generation.current) setError(String(e));
    } finally {
      if (request === generation.current) setBusy(false);
    }
  }, []);
  useEffect(() => {
    void load();
    const events = [
      "cxmail:queue-refresh",
      "cxmail:refresh-messages",
      "cxmail:intelligence-updated",
    ];
    events.forEach((event) => window.addEventListener(event, load));
    return () => {
      generation.current++;
      events.forEach((event) => window.removeEventListener(event, load));
    };
  }, [load]);

  const change = async (commit: () => Promise<void> | void, next?: Tab) => {
    if (busy) return;
    // Invalidate any pending read. The refresh after commit releases the
    // controls once the new snapshot arrives, preventing duplicate actions.
    generation.current++;
    setBusy(true);
    try {
      await commit();
      if (next) setTab(next);
      window.dispatchEvent(new Event("cxmail:needs-you-changed"));
      window.dispatchEvent(new Event("cxmail:queue-refresh"));
    } catch (e) {
      setError(String(e));
      setBusy(false);
    }
  };
  const show = (item: NeedsYouItem) => {
    const mail = useMailStore.getState();
    if (mail.inlineComposeTarget) {
      setError("Finish your reply before opening another conversation.");
      return;
    }
    useUIStore.getState().setSettingsOpen(false);
    mail.setSpecialView("needs_you");
    mail.setSelectedMessage(item.uid, item.account_id, item.folder_name);
  };

  const prefs = preferences();
  const previous = queue.filter(
    (item) => prefs.overrides[keyOf(item)]?.wrongReason,
  );
  const suggested =
    history?.patterns.filter((p) => p.state === "suggested") ?? [];
  const rules = history?.patterns.filter((p) => p.state !== "suggested") ?? [];
  const current = applyCorrections(queue, prefs);
  return (
    <section className="space-y-3 text-xs text-content-secondary">
      <div className="flex items-center justify-between">
        <h2 className="text-base font-semibold tracking-tight text-content">
          Needs You
        </h2>
        <span className="text-content-muted">This Mac</span>
      </div>
      <p>Feedback changes Needs You only. Your mail stays in your inbox.</p>
      <div
        className="inline-flex gap-1 rounded-lg bg-elevated p-1"
        role="group"
        aria-label="Needs You feedback"
      >
        {tabs.map((name) => (
          <button
            key={name}
            aria-pressed={tab === name}
            onClick={() => setTab(name)}
            className={
              "rounded-md px-3 py-1 font-medium " +
              (tab === name ? "bg-accent/15 text-accent" : "hover:text-content")
            }
          >
            {name}
          </button>
        ))}
      </div>
      {error && (
        <p role="alert" className="text-error">
          {error}{" "}
          <button className={link} onClick={load}>
            Refresh
          </button>
        </p>
      )}
      {!history && !error && <p role="status">Loading feedback…</p>}
      {history && tab === "Marked" && (
        <div>
          {!history.marks.length && !previous.length && (
            <p className="mb-2">
              No messages marked yet. Open More on a request to give feedback.
            </p>
          )}
          {history.marks.slice(0, limit).map((m) => (
            <Row
              key={m.id}
              title={
                (m.sender_name || m.sender || "Unknown sender") +
                (m.member_count > 1 ? " ×" + m.member_count : "")
              }
              detail={
                <>
                  {m.subject || "(No subject)"}
                  <br />
                  {m.kind === "not_important"
                    ? "Not important"
                    : "False positive"}{" "}
                  · {m.account} · {new Date(m.marked_at).toLocaleDateString()}
                </>
              }
            >
              <button
                disabled={busy}
                className={link}
                onClick={() => change(() => api.needsYou.restoreMark(m.id))}
              >
                Restore
              </button>
            </Row>
          ))}
          {history.marks.length > limit && (
            <button className={link} onClick={() => setLimit(limit + 30)}>
              Show older marks
            </button>
          )}
          {previous.map((item) => (
            <Row
              key={keyOf(item)}
              title={item.from_name || item.from_email || "Unknown sender"}
              detail={
                <>
                  {item.subject || "(No subject)"}
                  <br />
                  Previously hidden · Wrong reason
                </>
              }
            >
              <button
                disabled={busy}
                className={link}
                onClick={() =>
                  change(() => {
                    correct(item, { wrongReason: false });
                  })
                }
              >
                Restore
              </button>
            </Row>
          ))}
          <p className="mt-3 leading-relaxed text-content-muted">
            Repeated marks can suggest a rule. Restoring a mark brings back
            messages that still qualify.
          </p>
        </div>
      )}
      {history && tab === "Suggestions" && (
        <div>
          {!suggested.length && (
            <p>
              Mark the same system alert twice to see a rule here. A group
              counts once.
            </p>
          )}
          {suggested.map((p) => (
            <Row
              key={JSON.stringify([p.account_id, p.sender, p.subject])}
              title="Hide similar system alerts?"
              detail={
                <>
                  <Scope pattern={p} /> · Marked {p.marks} times
                  <br />
                  Only matching alerts will be hidden. Starred mail stays
                  visible.
                </>
              }
            >
              <div className="flex shrink-0 flex-col gap-1">
                <button
                  disabled={busy}
                  className="rounded-md bg-accent/10 px-2 py-1.5 font-medium text-accent hover:bg-accent/20 disabled:opacity-50"
                  onClick={() =>
                    change(() => api.needsYou.decideRule(p, "apply"), "Rules")
                  }
                >
                  Apply rule
                </button>
                <button
                  disabled={busy}
                  className="rounded px-2 py-1 hover:bg-elevated"
                  onClick={() =>
                    change(() => api.needsYou.decideRule(p, "dismiss"))
                  }
                >
                  Dismiss
                </button>
              </div>
            </Row>
          ))}
          <h3 className="mt-5 font-semibold text-content">
            Suggested by CXMail
          </h3>
          {!current.length && <p className="mt-2">No current requests.</p>}
          {current.map((item) => (
            <Row
              key={keyOf(item)}
              title={item.from_name || item.from_email || "Unknown sender"}
              detail={
                <>
                  {item.subject || "(No subject)"}
                  <br />
                  {item.reason}
                </>
              }
            >
              <button className={link} onClick={() => show(item)}>
                Show source
              </button>
            </Row>
          ))}
        </div>
      )}
      {history && tab === "Rules" && (
        <div>
          {!rules.length && (
            <p>No active rules. Review repeat alerts in Suggestions.</p>
          )}
          {rules.map((p) => (
            <Row
              key={JSON.stringify([p.account_id, p.sender, p.subject])}
              title={
                p.state === "active"
                  ? "Hide matching alerts"
                  : "Dismissed suggestion"
              }
              detail={
                <>
                  <Scope pattern={p} />
                  <br />
                  {p.state === "active"
                    ? "Starred mail stays visible."
                    : "No messages are hidden by this suggestion."}
                </>
              }
            >
              <button
                disabled={busy}
                className={link}
                onClick={() =>
                  change(() => api.needsYou.decideRule(p, "remove"))
                }
              >
                {p.state === "active" ? "Remove" : "Allow suggestion"}
              </button>
            </Row>
          ))}
        </div>
      )}
    </section>
  );
}
