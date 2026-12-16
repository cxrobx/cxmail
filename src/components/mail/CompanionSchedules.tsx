import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

interface Schedule {
  id: number;
  account: string;
  folder: string;
  uid: number;
  send_at: string;
  recipients: string;
  subject: string;
  status: "pending" | "sending" | "uncertain" | "cancelled" | "sent";
  revision: string;
}
interface Queue {
  active: boolean;
  rows: Schedule[];
}

const states = {
  pending: "Scheduled",
  sending: "Sending",
  uncertain: "Check Sent before sending again",
  cancelled: "Cancelled",
  sent: "Sent",
};

const action =
  "rounded-md px-2 py-1 text-xs text-accent hover:bg-elevated disabled:opacity-50";

/** This Mac can inspect its own companion database. No queue here does not
 * imply that an iPhone connected to a different host has no schedules. */
export default function CompanionSchedules({ history }: { history: boolean }) {
  const [queue, setQueue] = useState<Queue | null>();
  const [failed, setFailed] = useState(false);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [review, setReview] = useState<Schedule>();
  const request = useRef(0);
  const refresh = useCallback(async () => {
    const generation = ++request.current;
    try {
      const current = await invoke<Queue | null>("list_companion_schedules");
      if (generation !== request.current) return;
      setQueue(current ?? null);
      setFailed(false);
    } catch {
      if (generation === request.current) setFailed(true);
    }
  }, []);
  useEffect(() => {
    void refresh();
    const timer = window.setInterval(() => {
      if (!document.hidden) void refresh();
    }, 15000);
    window.addEventListener("focus", refresh);
    return () => {
      request.current++;
      window.clearInterval(timer);
      window.removeEventListener("focus", refresh);
    };
  }, [refresh]);
  useEffect(() => {
    setReview(undefined);
  }, [history]);

  const cancel = async (snapshot: Schedule) => {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      await invoke("cancel_companion_schedule", { row: snapshot });
    } catch {
      setError(
        "Cancellation wasn’t confirmed. Check the schedule before trying again.",
      );
    } finally {
      setReview(undefined);
      await refresh();
      setBusy(false);
    }
  };

  const visible = queue?.rows.filter(
    (item) => history === ["sent", "cancelled"].includes(item.status),
  );
  return (
    <section
      aria-label="Phone schedules"
      className="border-t border-border-subtle px-4 py-3 text-xs text-content-muted"
    >
      <div className="flex items-center justify-between">
        <h3 className="font-medium text-content-secondary">Phone schedules</h3>
        {failed && (
          <button className={action} onClick={refresh}>
            Refresh
          </button>
        )}
      </div>
      <p className="mt-1">
        {failed
          ? "Couldn’t refresh. Check Outbox on iPhone."
          : queue === undefined
            ? "Checking this Mac…"
            : !queue
              ? "No companion queue on this Mac. Check Drafts on iPhone."
              : queue.active
                ? "Mac mini · Sender active"
                : "Mac mini · Sender hasn’t checked in recently"}
      </p>
      {error && (
        <p role="alert" className="mt-2 text-warning">
          {error}
        </p>
      )}
      {visible?.map((row) => {
        const reviewing =
          review?.id === row.id &&
          review.revision === row.revision &&
          review.send_at === row.send_at;
        return (
          <div className="mt-3 border-t border-border-subtle pt-3" key={row.id}>
            <div className="flex items-center gap-2">
              <b className="min-w-0 flex-1 truncate text-sm font-medium text-content">
                {row.subject}
              </b>
              {row.status === "pending" && (
                <button
                  disabled={busy || failed}
                  className={action}
                  onClick={() => {
                    setError("");
                    setReview(reviewing ? undefined : row);
                  }}
                >
                  {reviewing ? "Close" : "Manage"}
                </button>
              )}
            </div>
            <div className="mt-1 break-words text-content-secondary">
              {row.recipients}
            </div>
            <div
              className={
                row.status === "uncertain" ? "mt-1 text-warning" : "mt-1"
              }
            >
              {states[row.status]} ·{" "}
              {new Date(row.send_at).toLocaleString(undefined, {
                month: "short",
                day: "numeric",
                hour: "numeric",
                minute: "2-digit",
                timeZoneName: "short",
              })}
            </div>
            {reviewing && row.status === "pending" && (
              <div className="mt-2 rounded-lg bg-elevated p-2">
                Cancelling leaves the original in Drafts.
                <button
                  className={action}
                  disabled={busy || failed}
                  onClick={() => cancel(review)}
                >
                  Cancel schedule
                </button>
              </div>
            )}
          </div>
        );
      })}
    </section>
  );
}
