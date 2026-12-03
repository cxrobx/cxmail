import { useEffect, useState } from "react";
import { api, type SessionHarness } from "@/lib/tauri";
import { HARNESS_LABELS } from "@/lib/openInSession";
import { cn } from "@/lib/utils";

const OPTIONS: { value: SessionHarness; hint: string }[] = [
  { value: "t3", hint: "A T3 Code thread. On the phone, opens the thread in T3." },
  { value: "herdr", hint: "A new Herdr tab running Claude Code. On the phone, opens Rex." },
  { value: "ghostty", hint: "A Ghostty window on this Mac. The phone uses Herdr instead." },
];

/** Settings → Open sessions in: where "Open in Session" (menu, command palette,
 *  notification button, and the phone) starts Claude. Saved in a file the
 *  phone's server reads too, so one choice covers both. */
export default function SessionHarnessSection() {
  const [harness, setHarness] = useState<SessionHarness | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    api.system.getSessionHarness().then(
      (value) => { if (!cancelled) setHarness(value); },
      (e) => {
        if (!cancelled) setError("Could not load this setting. Reopen Settings to retry.");
        void api.system.logClientError("session-harness", String(e));
      },
    );
    return () => { cancelled = true; };
  }, []);

  async function choose(value: SessionHarness) {
    if (value === harness) return;
    setBusy(true);
    setError(null);
    try {
      setHarness(await api.system.setSessionHarness(value));
    } catch (e) {
      setError("Could not save this setting. Please try again.");
      void api.system.logClientError("session-harness", String(e));
    } finally {
      setBusy(false);
    }
  }

  const hint = OPTIONS.find((o) => o.value === harness)?.hint;

  return (
    <section>
      <h3 id="session-harness-label" className="mb-2 text-xs font-medium uppercase tracking-wider text-content-muted">
        Open sessions in
      </h3>
      <div role="radiogroup" aria-labelledby="session-harness-label" className="flex gap-1 rounded-lg bg-surface p-1">
        {OPTIONS.map(({ value }) => (
          <button
            key={value}
            type="button"
            role="radio"
            aria-checked={harness === value}
            disabled={busy || harness === null}
            onClick={() => void choose(value)}
            className={cn(
              "flex-1 rounded-md px-2 py-1.5 text-xs transition-colors disabled:opacity-50",
              harness === value
                ? "bg-elevated text-content shadow-sm"
                : "text-content-secondary hover:text-content",
            )}
          >
            {HARNESS_LABELS[value]}
          </button>
        ))}
      </div>
      {hint && <p className="mt-1.5 text-[11px] text-content-secondary">{hint}</p>}
      {error && <p role="alert" className="mt-2 text-[11px] text-red-400">{error}</p>}
    </section>
  );
}
