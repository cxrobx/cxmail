import { useEffect, useState } from "react";
import { api } from "@/lib/tauri";
import { cn } from "@/lib/utils";
import type { EmailCategory } from "@/types/email";

// Display order matches `notify::ALL_CATEGORIES` in Rust.
const CATEGORIES: { value: EmailCategory; label: string }[] = [
  { value: "primary", label: "Primary" },
  { value: "updates", label: "Updates" },
  { value: "social", label: "Social" },
  { value: "promotions", label: "Promotions" },
  { value: "junk", label: "Junk" },
];

/** Which inbox categories pop a macOS notification. Default: Primary only.
 *  The rest still count toward the unread badge. Per-account muting stays on
 *  the account's right-click menu. */
export default function NotificationsSection() {
  const [enabled, setEnabled] = useState<EmailCategory[]>([]);
  const [busy, setBusy] = useState(true);
  const [loaded, setLoaded] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    async function load() {
      try {
        const value = await api.system.getNotifyCategories();
        if (!cancelled) {
          if (!Array.isArray(value)) throw new Error(`unexpected reply: ${String(value)}`);
          setEnabled(value);
          setLoaded(true);
        }
      } catch (e) {
        if (!cancelled) setError("Could not load notification settings. Reopen Settings to retry.");
        void api.system.logClientError("notify-categories", String(e));
      } finally {
        if (!cancelled) setBusy(false);
      }
    }
    void load();
    return () => { cancelled = true; };
  }, []);

  async function toggle(category: EmailCategory) {
    const next = enabled.includes(category)
      ? enabled.filter((c) => c !== category)
      : [...enabled, category];
    setBusy(true);
    setError(null);
    try {
      setEnabled(await api.system.setNotifyCategories(next));
    } catch (e) {
      setError("Could not save notification settings. Please try again.");
      void api.system.logClientError("notify-categories", String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section>
      <h3 className="mb-2 text-xs font-medium uppercase tracking-wider text-content-muted">
        Notifications
      </h3>
      <p className="mb-2 text-[11px] text-content-secondary">
        Notify me about new mail in these categories. Others still count toward the unread badge.
      </p>
      <div className="space-y-2">
        {CATEGORIES.map(({ value, label }) => {
          const on = enabled.includes(value);
          const id = `notify-${value}-label`;
          return (
            <div key={value} className="flex items-center justify-between gap-3">
              <p id={id} className="text-xs text-content">{label}</p>
              <button
                type="button"
                role="switch"
                aria-checked={on}
                aria-labelledby={id}
                disabled={busy || !loaded}
                onClick={() => void toggle(value)}
                className={cn(
                  "flex h-5 w-9 shrink-0 items-center rounded-full p-0.5 transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent disabled:opacity-50",
                  on ? "bg-accent" : "bg-elevated border border-border",
                )}
              >
                <span className={cn(
                  "h-4 w-4 rounded-full bg-white shadow transition-transform",
                  on ? "translate-x-4" : "translate-x-0",
                )} />
              </button>
            </div>
          );
        })}
      </div>
      {error && <p role="alert" className="mt-2 text-[11px] text-red-400">{error}</p>}
    </section>
  );
}
