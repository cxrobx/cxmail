import { toLocalDateTimeInput } from "@/lib/dateInput";
import { openMessageWindow } from "@/lib/openMessageWindow";
import CompanionSchedules from "./CompanionSchedules";
import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "@/lib/tauri";
import { refreshOutbox, restoreDelivery, undoDelivery } from "@/lib/outbox";
import LoadingSpinner from "@/components/shared/LoadingSpinner";
import type { ScheduledEmail, OutgoingEmail } from "@/types/email";
import SendProposals from "./SendProposals";

const button =
  "rounded-md px-2 py-1 text-xs text-accent hover:bg-elevated disabled:opacity-50 focus-visible:outline-accent";
const localTime = (value: string) =>
  new Date(value).toLocaleString(undefined, {
    weekday: "short",
    month: "short",
    day: "numeric",
    hour: "numeric",
    minute: "2-digit",
    timeZoneName: "short",
  });

function Delivery({ item }: { item: ScheduledEmail }) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [editing, setEditing] = useState(false);
  const [date, setDate] = useState(() =>
    Number.isFinite(Date.parse(item.send_at))
      ? toLocalDateTimeInput(new Date(item.send_at))
      : "",
  );
  const [reviewing, setReviewing] = useState(false);
  const [removing, setRemoving] = useState(false);
  const [now, setNow] = useState(Date.now);
  const { status, id } = item;
  useEffect(() => {
    if (status !== "held") return;
    const timer = setInterval(() => setNow(Date.now()), 500);
    return () => clearInterval(timer);
  }, [status]);
  let email:
    | (OutgoingEmail & { delivery_message_id?: string; hold_if_late?: boolean })
    | undefined;
  try {
    email = JSON.parse(item.email_json);
  } catch {
    /* retain cancellation of a damaged schedule */
  }
  const remaining = Math.ceil((Date.parse(item.send_at) - now) / 1000);
  const uncertain = status === "uncertain" || status === "sending";
  const pending = status === "pending";
  const held = status === "held";
  const recoverable = ["recovered", "failed", "uncertain"].includes(status);
  const description: Record<string, string> = {
    pending:
      localTime(item.send_at) +
      (email?.hold_if_late ? " · Hold if over an hour late" : ""),
    held:
      remaining > 0
        ? `Sending in ${remaining}s`
        : "Waiting for delivery · Restore to stop",
    sending: "Sending · Check Sent if interrupted",
    uncertain: "Check Sent before sending again",
    recovered:
      item.error_message ||
      (email?.hold_if_late
        ? "Over an hour late · Held for review"
        : "Cancelled · Draft available"),
    sent: "Sent",
    failed: item.error_message || "Delivery failed",
  };
  const act = async (fn: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      await fn();
      setEditing(false);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
      refreshOutbox();
    }
  };
  return (
    <section className="border-b border-border-subtle px-4 py-3">
      <div className="flex items-center gap-2">
        <span
          className={`h-2 w-2 shrink-0 rounded-full ${uncertain || status === "failed" ? "bg-warning" : status === "sent" ? "bg-content-muted" : "bg-accent"}`}
        />
        <b className="min-w-0 flex-1 truncate text-sm font-medium text-content">
          {email?.subject || "(no subject)"}
        </b>
        {held && (
          <button
            className={button}
            disabled={busy}
            onClick={() => act(() => undoDelivery(String(id)))}
          >
            {remaining > 0 ? "Undo" : "Restore draft"}
          </button>
        )}
        {recoverable && (!uncertain || reviewing) && (
          <button
            className={button}
            disabled={busy}
            onClick={() => act(() => restoreDelivery(id))}
          >
            Restore draft
          </button>
        )}
        {uncertain && (
          <button className={button} onClick={() => setReviewing(!reviewing)}>
            {reviewing ? "Close" : "Review"}
          </button>
        )}
      </div>
      <div className="ml-4 mt-1 break-words text-xs text-content-secondary">
        {email?.to?.map((r) => r.email).join(", ") || "Unknown recipient"}
        <div
          className={
            uncertain || status === "failed"
              ? "mt-1 text-warning"
              : "mt-1 text-content-muted"
          }
        >
          This Mac · {description[status] ?? status}
        </div>
        {reviewing && (
          <div className="mt-2 rounded-lg bg-elevated p-2">
            Check Sent in {email?.from_email} for this message. Delivery may
            already have succeeded.
            <div className="mt-1 select-text break-all">
              {email?.delivery_message_id}
            </div>
            {email?.delivery_message_id && (
              <button
                className={button}
                disabled={busy}
                onClick={() =>
                  void act(async () => {
                    const sent = await api.schedule.findSent(id);
                    if (sent)
                      openMessageWindow(
                        item.account_id,
                        sent[0],
                        sent[1],
                        email.subject,
                      );
                    else
                      setError(
                        "No matching local copy yet. Check your provider’s Sent folder before sending again.",
                      );
                  })
                }
              >
                Check Sent
              </button>
            )}
          </div>
        )}
        {pending && (
          <div className="-ml-2 mt-1 flex flex-wrap">
            <button
              title="Send now"
              className={button}
              disabled={busy || !email}
              onClick={() => act(() => api.schedule.sendNow(item))}
            >
              Send now
            </button>
            <button
              className={button}
              disabled={busy}
              onClick={() => setEditing(!editing)}
            >
              Reschedule
            </button>
            <button
              title="Cancel"
              className={button}
              disabled={busy}
              onClick={() => act(() => api.schedule.cancel(item))}
            >
              Cancel
            </button>
          </div>
        )}
        {editing && pending && (
          <form
            className="mt-1 flex flex-wrap gap-1"
            onSubmit={(e) => {
              e.preventDefault();
              void act(() =>
                api.schedule.edit(item, new Date(date).toISOString()),
              );
            }}
          >
            <input
              aria-label="New delivery time"
              className="rounded bg-elevated p-1"
              type="datetime-local"
              required
              value={date}
              onChange={(e) => setDate(e.target.value)}
            />
            <button
              className={button}
              disabled={busy || !(Date.parse(date) > Date.now())}
            >
              Save time
            </button>
          </form>
        )}
        {(recoverable || status === "sent") && (
          <button
            className="-ml-2 mt-1 rounded px-2 py-1 text-content-muted hover:text-content"
            disabled={busy}
            onClick={() => {
              if (status === "sent" || removing)
                void act(() => api.schedule.dismiss(id));
              else setRemoving(true);
            }}
          >
            {removing ? "Confirm removing saved copy" : "Remove from Outbox"}
          </button>
        )}
        {error && (
          <p role="alert" className="mt-1 text-error">
            {error}
          </p>
        )}
      </div>
    </section>
  );
}

export default function ScheduledView() {
  const [rows, setRows] = useState<ScheduledEmail[]>([]);
  const [history, setHistory] = useState(false);
  const [helper, setHelper] = useState(false);
  useEffect(() => {
    void api.schedule
      .summary?.()
      .then(([, installed]) => setHelper(installed))
      .catch(() => {});
  }, []);
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(true);
  const generation = useRef(0);
  const refresh = useCallback(async () => {
    const request = ++generation.current;
    try {
      const next = await api.schedule.list();
      if (request === generation.current) {
        setRows(next);
        setError("");
      }
    } catch (e) {
      if (request === generation.current) setError(String(e));
    } finally {
      if (request === generation.current) setLoading(false);
    }
  }, []);
  useEffect(() => {
    void refresh();
    window.addEventListener("cxmail:scheduled-changed", refresh);
    window.addEventListener("focus", refresh);
    const timer = window.setInterval(refresh, 30000);
    return () => {
      generation.current++;
      window.removeEventListener("cxmail:scheduled-changed", refresh);
      window.removeEventListener("focus", refresh);
      window.clearInterval(timer);
    };
  }, [refresh]);
  const visible = rows.filter((row) => (row.status === "sent") === history);
  return (
    <div className="h-full overflow-auto">
      <header className="flex items-center justify-between px-4 pt-4">
        <h2 className="text-lg font-semibold tracking-tight text-content">
          {history ? "Recent deliveries" : "Outbox"}
        </h2>
        <button className={button} onClick={() => setHistory(!history)}>
          {history ? "Outbox" : "History"}
        </button>
      </header>
      {!history && (
        <>
          <p className="px-4 py-2 text-xs text-content-muted">
            This Mac ·{" "}
            {helper
              ? "Background helper installed. Keep this Mac awake."
              : "Keep CXMail open and this Mac awake."}
          </p>
          <SendProposals onChanged={refresh} />
        </>
      )}
      {loading ? (
        <LoadingSpinner />
      ) : error ? (
        <p role="alert" className="p-4 text-sm text-error">
          {error}{" "}
          <button className={button} onClick={refresh}>
            Retry
          </button>
        </p>
      ) : (
        !visible.length && (
          <p className="p-4 text-sm text-content-muted">
            {history ? "No recent deliveries" : "No pending mail on this Mac"}
          </p>
        )
      )}
      <CompanionSchedules history={history} />
      {visible.map((item) => (
        <Delivery key={item.id + item.send_at} item={item} />
      ))}
    </div>
  );
}
