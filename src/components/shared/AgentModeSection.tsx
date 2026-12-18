import { useEffect, useState } from "react";
import { Bot, ExternalLink, Plus, RefreshCw, X } from "lucide-react";
import {
  api,
  type AgentModeActivity,
  type AgentModeConfig,
  type AgentModeRuntimeMode,
} from "@/lib/tauri";
import { useAccountStore } from "@/stores/accountStore";
import { cn } from "@/lib/utils";

const RUNTIME_MODES: { value: AgentModeRuntimeMode; label: string; hint: string }[] = [
  {
    value: "approval-required",
    label: "Ask before changes",
    hint: "T3's approval-required mode: the agent asks you before it edits files, and before commands its provider does not treat as safe reads (Codex runs those read-only without asking).",
  },
];

const STALE_SETTINGS = /changed somewhere else/i;

const STATUS_BADGE: Record<string, { label: string; cls: string }> = {
  queued: { label: "Queued", cls: "bg-surface text-content-secondary" },
  running: { label: "Working", cls: "bg-accent/15 text-accent" },
  ready: { label: "Ready", cls: "bg-emerald-500/15 text-emerald-400" },
  needs_input: { label: "Needs input", cls: "bg-amber-500/15 text-amber-400" },
  skipped: { label: "Skipped", cls: "bg-surface text-content-muted" },
  failed: { label: "Failed", cls: "bg-red-500/15 text-red-400" },
  cancelled: { label: "Cancelled", cls: "bg-surface text-content-muted" },
};

/** Settings → Integrations → Agent Mode: shared with CXMail Remote via
 *  `agent-mode.json`, plus a read-only view of recent background runs. */
/**
 * The account scope after toggling one account (N8). `[]` means every
 * active account, so it is only ever chosen explicitly ("All active
 * accounts"): deselecting from "all" narrows to the others, and deselecting
 * the last selected account is refused (null), never widened to all.
 */
export function nextAccountScope(current: string[], visible: string[], id: string): string[] | null {
  const effective = current.length === 0 ? visible : current;
  if (effective.includes(id)) {
    const next = effective.filter((a) => a !== id);
    return next.length === 0 ? null : next;
  }
  return [...effective, id];
}

export default function AgentModeSection() {
  const accounts = useAccountStore((s) => s.accounts);
  const [config, setConfig] = useState<AgentModeConfig | null>(null);
  const [activity, setActivity] = useState<AgentModeActivity | null>(null);
  const [entry, setEntry] = useState("");
  const [busy, setBusy] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const loadActivity = async () => {
    setRefreshing(true);
    try {
      setActivity(await api.system.listAgentModeRuns());
    } catch {
      // Companion service may not run on this Mac (e.g. laptop pointing at mini).
    } finally {
      setRefreshing(false);
    }
  };

  useEffect(() => {
    let cancelled = false;
    api.system.getAgentModeConfig().then(
      (cfg) => {
        if (!cancelled) setConfig(cfg);
      },
      (e) => {
        if (!cancelled) setError("Could not load Agent Mode settings.");
        void api.system.logClientError("agent-mode", String(e));
      },
    );
    void loadActivity();
    return () => {
      cancelled = true;
    };
  }, []);

  const save = async (next: AgentModeConfig) => {
    setBusy(true);
    setError(null);
    try {
      const saved = await api.system.setAgentModeConfig(next);
      setConfig(saved);
      return true;
    } catch (e) {
      const message = String(e).replace(/^Error:\s*/, "");
      setError(message);
      if (STALE_SETTINGS.test(message)) {
        // Changed from the phone or an agent: show the current settings, so
        // the next save starts from them instead of undoing that change.
        try {
          setConfig(await api.system.getAgentModeConfig());
        } catch (reloadError) {
          void api.system.logClientError("agent-mode", String(reloadError));
        }
      }
      return false;
    } finally {
      setBusy(false);
    }
  };

  const addAllowlist = async () => {
    if (!config || !entry.trim()) return;
    const ok = await save({ ...config, allowlist: [...config.allowlist, entry.trim()] });
    if (ok) setEntry("");
  };

  const removeAllowlist = (item: string) => {
    if (!config) return;
    void save({ ...config, allowlist: config.allowlist.filter((e) => e !== item) });
  };

  const visibleAccountIds = accounts.filter((a) => !a.hidden_from_aggregates).map((a) => a.id);

  const toggleAccount = (accountId: string) => {
    if (!config) return;
    const next = nextAccountScope(config.accounts, visibleAccountIds, accountId);
    if (next === null) {
      setError("Keep at least one account selected, or choose All active accounts. To stop Agent Mode, turn it off.");
      return;
    }
    void save({ ...config, accounts: next });
  };

  const openSession = async (url: string) => {
    setError(null);
    try {
      await api.system.openAgentSessionUrl(url);
    } catch (e) {
      setError(String(e).replace(/^Error:\s*/, ""));
    }
  };

  return (
    <section className="space-y-3 border-t border-border-subtle pt-4">
      <div className="flex items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <Bot className="h-3.5 w-3.5 text-accent" />
          <h3 className="text-xs font-medium uppercase tracking-wider text-content-muted">
            Agent Mode
          </h3>
        </div>
        {config && (
          <label className="flex items-center gap-2 text-xs text-content">
            <input
              type="checkbox"
              aria-label="Enable Agent Mode"
              disabled={busy}
              checked={config.enabled}
              onChange={(e) => void save({ ...config, enabled: e.target.checked })}
            />
            <span>{config.enabled ? "On" : "Off"}</span>
          </label>
        )}
      </div>

      <p className="text-[11px] leading-relaxed text-content-secondary">
        Automatically starts a background T3 Code session for mail from allowlisted senders or
        active threads, when the sender is verified and the message passed the risk check. It
        prepares a draft reply and notifies your phone when ready or when your input is needed.
        Never sends email automatically.
      </p>

      {config && (
        <div className="space-y-3 rounded-lg bg-surface/60 p-3 text-xs">
          {/* Allowlist */}
          <div className="space-y-1.5">
            <div className="font-medium text-content">Allowlisted senders &amp; domains</div>
            <div className="flex gap-1.5">
              <input
                type="text"
                value={entry}
                disabled={busy}
                placeholder="dana@kestrel.example or @kestrel.example"
                onChange={(e) => setEntry(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    void addAllowlist();
                  }
                }}
                className="flex-1 rounded-md border border-border-subtle bg-input px-2 py-1 text-xs text-content placeholder:text-content-muted focus:border-accent focus:outline-none"
              />
              <button
                type="button"
                disabled={busy || !entry.trim()}
                onClick={() => void addAllowlist()}
                className="inline-flex items-center gap-1 rounded-md bg-elevated px-2.5 py-1 text-xs text-content hover:bg-surface disabled:opacity-40"
              >
                <Plus className="h-3 w-3" />
                Add
              </button>
            </div>
            {config.allowlist.length > 0 ? (
              <div className="flex flex-wrap gap-1.5 pt-1">
                {config.allowlist.map((item) => (
                  <span
                    key={item}
                    className="inline-flex items-center gap-1 rounded-full bg-elevated px-2 py-0.5 text-[11px] text-content"
                  >
                    {item}
                    <button
                      type="button"
                      aria-label={`Remove ${item}`}
                      disabled={busy}
                      onClick={() => removeAllowlist(item)}
                      className="text-content-muted hover:text-content"
                    >
                      <X className="h-3 w-3" />
                    </button>
                  </span>
                ))}
              </div>
            ) : (
              <p className="text-[11px] text-content-muted">
                No allowlisted senders yet. Add an exact address or @domain.
              </p>
            )}
          </div>

          {/* Behavior toggles */}
          <div className="space-y-2 border-t border-border-subtle pt-2.5">
            <label className="flex items-start justify-between gap-3">
              <div>
                <div className="text-content">Threads I&apos;ve replied to</div>
                <div className="text-[11px] text-content-muted">
                  Run Agent Mode when a new reply arrives on a conversation you already responded to.
                </div>
              </div>
              <input
                type="checkbox"
                aria-label="Threads I've replied to"
                disabled={busy}
                checked={config.replied_threads}
                onChange={(e) => void save({ ...config, replied_threads: e.target.checked })}
              />
            </label>

            {config.replied_threads && (
              <label className="flex items-start justify-between gap-3 pl-3">
                <div>
                  <div className="text-content">Only when actionable</div>
                  <div className="text-[11px] text-content-muted">
                    Skip simple FYI or &ldquo;thanks&rdquo; replies using Luna triage.
                  </div>
                </div>
                <input
                  type="checkbox"
                  aria-label="Only when actionable"
                  disabled={busy}
                  checked={config.require_actionable_for_replied}
                  onChange={(e) =>
                    void save({ ...config, require_actionable_for_replied: e.target.checked })
                  }
                />
              </label>
            )}

            <label className="flex items-start justify-between gap-3">
              <div>
                <div className="text-content">Suppress initial phone alert while working</div>
                <div className="text-[11px] text-content-muted">
                  Notify once the outcome is ready or input is needed (falls back to a normal alert
                  on error or skip).
                </div>
              </div>
              <input
                type="checkbox"
                aria-label="Suppress initial phone alert while working"
                disabled={busy}
                checked={config.suppress_initial_push}
                onChange={(e) => void save({ ...config, suppress_initial_push: e.target.checked })}
              />
            </label>
          </div>

          {/* Runtime mode */}
          <div className="space-y-1.5 border-t border-border-subtle pt-2.5">
            <label className="flex items-center justify-between gap-3">
              <span className="font-medium text-content">What the agent may do</span>
              <select
                aria-label="What the agent may do"
                disabled={busy}
                value={config.runtime_mode}
                onChange={(e) =>
                  void save({ ...config, runtime_mode: e.target.value as AgentModeRuntimeMode })
                }
                className="rounded bg-elevated px-1.5 py-0.5 text-xs text-content"
              >
                {RUNTIME_MODES.map((m) => (
                  <option key={m.value} value={m.value}>
                    {m.label}
                  </option>
                ))}
              </select>
            </label>
            <p className="text-[11px] text-content-muted">
              {RUNTIME_MODES.find((m) => m.value === config.runtime_mode)?.hint ??
                RUNTIME_MODES[0].hint}{" "}
              Its instructions tell it to stop and ask before sending, deleting or working outside the project; that is an instruction, not a T3 control.
            </p>
          </div>

          {/* Account scope */}
          {accounts.length > 0 && (
            <div className="space-y-1.5 border-t border-border-subtle pt-2.5">
              <div className="flex items-center justify-between">
                <span className="font-medium text-content">Account scope</span>
                <span className="text-[11px] text-content-muted">
                  {config.accounts.length === 0 ? "All active accounts" : `${config.accounts.length} selected`}
                </span>
              </div>
              <div className="flex flex-wrap gap-1.5">
                <button
                  type="button"
                  disabled={busy || config.accounts.length === 0}
                  aria-pressed={config.accounts.length === 0}
                  onClick={() => void save({ ...config, accounts: [] })}
                  className={cn(
                    "rounded-md px-2 py-1 text-[11px] transition-colors",
                    config.accounts.length === 0
                      ? "bg-accent/15 text-accent"
                      : "bg-elevated text-content-secondary hover:text-content",
                  )}
                >
                  All active accounts
                </button>
                {accounts
                  .filter((a) => !a.hidden_from_aggregates)
                  .map((acct) => {
                    const selected = config.accounts.length === 0 || config.accounts.includes(acct.id);
                    return (
                      <button
                        key={acct.id}
                        type="button"
                        disabled={busy}
                        aria-pressed={selected}
                        onClick={() => toggleAccount(acct.id)}
                        className={cn(
                          "rounded-md px-2 py-1 text-[11px] transition-colors",
                          selected
                            ? "bg-accent/15 text-accent"
                            : "bg-elevated text-content-secondary hover:text-content",
                        )}
                      >
                        {acct.email}
                      </button>
                    );
                  })}
              </div>
            </div>
          )}

          {/* Limits */}
          <div className="grid grid-cols-2 gap-2 border-t border-border-subtle pt-2.5">
            <label className="flex items-center justify-between gap-2">
              <span className="text-content-secondary">Max parallel</span>
              <select
                aria-label="Max parallel sessions"
                disabled={busy}
                value={config.max_concurrent}
                onChange={(e) => void save({ ...config, max_concurrent: Number(e.target.value) })}
                className="rounded bg-elevated px-1.5 py-0.5 text-xs text-content"
              >
                {[1, 2, 3, 4].map((n) => (
                  <option key={n} value={n}>
                    {n}
                  </option>
                ))}
              </select>
            </label>
            <label className="flex items-center justify-between gap-2">
              <span className="text-content-secondary">Daily cap</span>
              <select
                aria-label="Daily run cap"
                disabled={busy}
                value={config.max_daily_runs}
                onChange={(e) => void save({ ...config, max_daily_runs: Number(e.target.value) })}
                className="rounded bg-elevated px-1.5 py-0.5 text-xs text-content"
              >
                {[10, 25, 50, 100].map((n) => (
                  <option key={n} value={n}>
                    {n}/day
                  </option>
                ))}
              </select>
            </label>
          </div>
        </div>
      )}

      {/* Companion activity */}
      {activity && (
        <div className="space-y-2 rounded-lg bg-surface/60 p-3 text-xs">
          <div className="flex items-center justify-between">
            <div className="flex items-center gap-2">
              <span className="font-medium text-content">Recent activity</span>
              <span
                className={cn(
                  "rounded-full px-1.5 py-0.5 text-[10px]",
                  activity.active
                    ? "bg-emerald-500/15 text-emerald-400"
                    : "bg-surface text-content-muted",
                )}
              >
                {activity.active ? "Remote active" : "Remote idle"}
              </span>
              <span className="text-[11px] text-content-muted">
                {activity.daily_runs} today
              </span>
            </div>
            <button
              type="button"
              onClick={() => void loadActivity()}
              disabled={refreshing}
              className="inline-flex items-center gap-1 text-[11px] text-content-secondary hover:text-content"
            >
              <RefreshCw className={cn("h-3 w-3", refreshing && "animate-spin")} />
              Refresh
            </button>
          </div>

          {activity.runs.length === 0 ? (
            <p className="text-[11px] text-content-muted">No Agent Mode runs yet.</p>
          ) : (
            <div className="space-y-1.5">
              {activity.runs.slice(0, 8).map((run) => {
                const badge = STATUS_BADGE[run.status] ?? {
                  label: run.status,
                  cls: "bg-surface text-content-secondary",
                };
                return (
                  <div
                    key={run.id}
                    className="flex items-start justify-between gap-2 rounded-md bg-elevated/70 p-2"
                  >
                    <div className="min-w-0 flex-1 space-y-0.5">
                      <div className="flex items-center gap-1.5">
                        <span className={cn("rounded px-1.5 py-0.5 text-[10px] font-medium", badge.cls)}>
                          {badge.label}
                        </span>
                        <span className="truncate font-medium text-content">
                          {run.subject || "(no subject)"}
                        </span>
                      </div>
                      <div className="truncate text-[11px] text-content-secondary">
                        {run.from_name || run.from_email || "Unknown sender"} · {run.trigger_reason}
                      </div>
                      {(run.question || run.summary || run.error) && (
                        <p className="line-clamp-2 text-[11px] text-content-muted">
                          {run.question || run.summary || run.error}
                        </p>
                      )}
                    </div>
                    {run.session_url && (
                      <button
                        type="button"
                        onClick={() => void openSession(run.session_url!)}
                        className="shrink-0 inline-flex items-center gap-1 rounded bg-surface px-2 py-1 text-[11px] text-accent hover:bg-surface/80"
                      >
                        T3
                        <ExternalLink className="h-3 w-3" />
                      </button>
                    )}
                  </div>
                );
              })}
            </div>
          )}
        </div>
      )}

      {error && (
        <p role="alert" className="text-[11px] text-red-400">
          {error}
        </p>
      )}
    </section>
  );
}
