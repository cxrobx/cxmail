import { useCallback, useEffect, useMemo, useState } from "react";
import { AlertTriangle, Check, Plus, Search, ShieldBan, Trash2 } from "lucide-react";
import { api } from "@/lib/tauri";
import { useCampaignHost } from "@/hooks/useCampaignHost";
import { useAccountStore } from "@/stores/accountStore";
import { cn } from "@/lib/utils";
import type { Suppression } from "@/types/campaigns";

function extractDomain(email: string): string {
  const at = email.indexOf("@");
  return at >= 0 ? email.slice(at + 1).toLowerCase() : "";
}

export default function CampaignsSection() {
  const host = useCampaignHost();
  // This Mac's own senders and block list do nothing when campaigns run elsewhere.
  if (host.remote) {
    return (
      <section id="settings-campaigns-section" className="space-y-2">
        <h3 className="text-xs font-semibold text-content">Campaigns</h3>
        <p className="text-[11px] leading-snug text-content-muted">
          Campaigns run on {host.name}. Review, approve and pause them here. Change senders, the
          postal address and the suppression list in CXMail on that Mac.
        </p>
      </section>
    );
  }
  return <LocalCampaignSettings />;
}

function LocalCampaignSettings() {
  const accounts = useAccountStore((s) => s.accounts);
  const setAccounts = useAccountStore((s) => s.setAccounts);

  const [postalAddress, setPostalAddress] = useState("");
  const [savedPostalAddress, setSavedPostalAddress] = useState("");
  const [postalStatus, setPostalStatus] = useState<"idle" | "saving" | "saved" | "error">("idle");
  const [protectedDomains, setProtectedDomains] = useState<string | null>(null);
  const [savedProtectedDomains, setSavedProtectedDomains] = useState<string | null>(null);
  const [savingDomains, setSavingDomains] = useState(false);
  const [domainNotice, setDomainNotice] = useState<string | null>(null);
  const [senderNotice, setSenderNotice] = useState<string | null>(null);
  const [togglingId, setTogglingId] = useState<string | null>(null);

  const [suppressions, setSuppressions] = useState<Suppression[]>([]);
  const [searchQuery, setSearchQuery] = useState("");
  const [newTarget, setNewTarget] = useState("");
  const [newReason, setNewReason] = useState("");
  const [suppressionError, setSuppressionError] = useState<string | null>(null);
  const [addingSuppression, setAddingSuppression] = useState(false);
  const [confirmRemoveId, setConfirmRemoveId] = useState<number | null>(null);

  const loadSettings = useCallback(async () => {
    try {
      const [addr, list] = await Promise.all([
        Promise.resolve(api.campaigns.getPostalAddress()).catch(() => null),
        Promise.resolve(api.campaigns.listSuppressions()).catch(() => []),
      ]);
      const text = typeof addr === "string" ? addr : "";
      setPostalAddress(text);
      setSavedPostalAddress(text);
      setSuppressions(Array.isArray(list) ? list : []);
    } catch {
      // Non-fatal in test/browser preview environments
    }
  }, []);

  useEffect(() => {
    void loadSettings();
    void (async () => {
      try {
        const domains = await api.campaigns.getProtectedSenderDomains();
        if (typeof domains === "string") {
          setProtectedDomains(domains);
          setSavedProtectedDomains(domains);
        }
      } catch {
        setDomainNotice("Could not load protected domains.");
      }
    })();
  }, [loadSettings]);

  const sortedAccounts = useMemo(
    () =>
      [...accounts].sort(
        (a, b) =>
          Number(Boolean(b.campaign_sender)) - Number(Boolean(a.campaign_sender)) ||
          a.sort_order - b.sort_order,
      ),
    [accounts],
  );

  // Detect if a campaign-sender account shares a domain with a non-campaign primary account
  const sharedDomainWarnings = useMemo(() => {
    const warnings = new Set<string>();
    const nonCampaignDomains = new Set(
      accounts.filter((a) => !a.campaign_sender).map((a) => extractDomain(a.email)),
    );
    for (const acct of accounts) {
      if (acct.campaign_sender) {
        const dom = extractDomain(acct.email);
        if (dom && nonCampaignDomains.has(dom)) {
          warnings.add(acct.id);
        }
      }
    }
    return warnings;
  }, [accounts]);

  const filteredSuppressions = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    if (!q) return suppressions;
    return suppressions.filter(
      (s) =>
        s.pattern.toLowerCase().includes(q) ||
        (s.reason ?? "").toLowerCase().includes(q) ||
        s.source.toLowerCase().includes(q),
    );
  }, [suppressions, searchQuery]);

  const handleToggleSender = async (accountId: string, next: boolean) => {
    setTogglingId(accountId);
    setSenderNotice(null);
    try {
      const pausedCount = await api.campaigns.setAccountCampaignSender(accountId, next);
      setAccounts(
        accounts.map((a) => (a.id === accountId ? { ...a, campaign_sender: next } : a)),
      );
      if (!next && pausedCount > 0) {
        setSenderNotice(
          `Disabled campaign sender and paused ${pausedCount} active campaign${pausedCount === 1 ? "" : "s"}.`,
        );
      }
    } catch (err) {
      setSenderNotice(err instanceof Error ? err.message : String(err));
    } finally {
      setTogglingId(null);
    }
  };

  const handleSaveDomains = async (event: React.FormEvent) => {
    event.preventDefault();
    if (protectedDomains === null) return;
    setSavingDomains(true);
    setDomainNotice(null);
    try {
      const domains = await api.campaigns.setProtectedSenderDomains(protectedDomains);
      setProtectedDomains(domains);
      setSavedProtectedDomains(domains);
      setDomainNotice("Protected domains saved.");
    } catch (err) {
      setDomainNotice(err instanceof Error ? err.message : String(err));
    } finally {
      setSavingDomains(false);
    }
  };

  const handleSavePostal = async () => {
    const trimmed = postalAddress.trim();
    if (trimmed === savedPostalAddress.trim()) return;
    setPostalStatus("saving");
    try {
      await api.campaigns.setPostalAddress(trimmed);
      setPostalAddress(trimmed);
      setSavedPostalAddress(trimmed);
      setPostalStatus("saved");
      setTimeout(() => setPostalStatus((cur) => (cur === "saved" ? "idle" : cur)), 2000);
    } catch {
      setPostalStatus("error");
    }
  };

  const handleAddSuppression = async (e: React.FormEvent) => {
    e.preventDefault();
    const target = newTarget.trim();
    if (!target) return;
    setAddingSuppression(true);
    setSuppressionError(null);
    try {
      const created = await api.campaigns.addSuppression(target, newReason.trim() || null);
      setSuppressions((prev) => [created, ...prev.filter((s) => s.id !== created.id)]);
      setNewTarget("");
      setNewReason("");
    } catch (err) {
      setSuppressionError(err instanceof Error ? err.message : String(err));
    } finally {
      setAddingSuppression(false);
    }
  };

  const handleRemoveSuppression = async (id: number) => {
    try {
      await api.campaigns.removeSuppression(id);
      setSuppressions((prev) => prev.filter((s) => s.id !== id));
      setConfirmRemoveId(null);
    } catch (err) {
      setSuppressionError(err instanceof Error ? err.message : String(err));
    }
  };

  return (
    <section id="settings-campaigns-section" className="space-y-4 border-t border-border-subtle pt-4">
      <div>
        <h3 className="text-xs font-medium uppercase tracking-wider text-content-muted">
          Campaigns
        </h3>
        <p className="mt-1 text-[11px] leading-snug text-content-secondary">
          Cold outreach can only send from accounts explicitly opted in here, ideally on a
          dedicated subdomain so primary domain reputation stays isolated.
        </p>
      </div>

      {/* Campaign sender accounts */}
      <div className="space-y-1.5">
        <div className="text-[11px] font-medium text-content">Campaign sender accounts</div>
        <div className="divide-y divide-border-subtle rounded-lg border border-border bg-surface/60">
          {sortedAccounts.length === 0 ? (
            <div className="px-3 py-2 text-[11px] text-content-muted">No accounts connected.</div>
          ) : (
            sortedAccounts.map((acct) => {
              const enabled = Boolean(acct.campaign_sender);
              const domainWarn = sharedDomainWarnings.has(acct.id);
              return (
                <label
                  key={acct.id}
                  className="flex cursor-pointer flex-col gap-1 px-3 py-2 text-xs hover:bg-surface"
                >
                  <div className="flex items-center justify-between gap-2">
                    <span
                      className={cn(
                        "min-w-0 flex-1 truncate",
                        enabled ? "font-medium text-content" : "text-content-secondary",
                      )}
                    >
                      {acct.email}
                    </span>
                    <input
                      type="checkbox"
                      aria-label={`Allow campaigns from ${acct.email}`}
                      checked={enabled}
                      disabled={togglingId === acct.id}
                      onChange={(e) => handleToggleSender(acct.id, e.target.checked)}
                      className="h-3.5 w-3.5 rounded border-border accent-accent"
                    />
                  </div>
                  {domainWarn && (
                    <p className="flex items-start gap-1 text-[11px] leading-snug text-warning">
                      <AlertTriangle className="mt-0.5 h-3 w-3 shrink-0" />
                      <span>
                        Shares a domain with another account. A dedicated subdomain (such as{" "}
                        <code className="font-mono">try.</code>) is safer for cold outreach.
                      </span>
                    </p>
                  )}
                </label>
              );
            })
          )}
        </div>
        {senderNotice && (
          <p className="text-[11px] leading-snug text-warning">{senderNotice}</p>
        )}
      </div>

      <form className="space-y-1.5" onSubmit={handleSaveDomains}>
        <label htmlFor="campaign-protected-domains" className="text-[11px] font-medium text-content">
          Protected sender domains
        </label>
        <p id="campaign-protected-domains-help" className="text-[11px] text-content-muted">
          Enter one domain per line. MCP agents can only enable senders outside these domains
          and the built-in consumer domain list. Each entry matches the exact domain.
        </p>
        <textarea
          id="campaign-protected-domains"
          aria-describedby="campaign-protected-domains-help"
          rows={5}
          value={protectedDomains ?? ""}
          onChange={(event) => {
            setProtectedDomains(event.target.value);
            setDomainNotice(null);
          }}
          disabled={protectedDomains === null || savingDomains}
          className="w-full rounded-md border border-border bg-input px-2.5 py-1.5 text-xs text-content outline-none focus:border-accent"
        />
        <button
          type="submit"
          disabled={protectedDomains === null || protectedDomains === savedProtectedDomains || savingDomains}
          className="rounded-md border border-border px-2.5 py-1 text-xs text-content disabled:opacity-50"
        >
          {savingDomains ? "Saving…" : "Save protected domains"}
        </button>
        {domainNotice && <p role="status" className="text-[11px] text-content-muted">{domainNotice}</p>}
      </form>

      {/* CAN-SPAM postal address */}
      <div className="space-y-1.5">
        <div className="flex items-baseline justify-between">
          <label
            htmlFor="campaign-postal-address"
            className="text-[11px] font-medium text-content"
          >
            Physical postal address (CAN-SPAM footer)
          </label>
          <span className="text-[11px] text-content-muted">
            {postalStatus === "saving"
              ? "Saving…"
              : postalStatus === "saved"
                ? "Saved"
                : postalStatus === "error"
                  ? "Save failed"
                  : !postalAddress.trim()
                    ? "Required to approve"
                    : ""}
          </span>
        </div>
        <textarea
          id="campaign-postal-address"
          rows={3}
          value={postalAddress}
          onChange={(e) => setPostalAddress(e.target.value)}
          onBlur={handleSavePostal}
          placeholder={"Example Co.\n123 Main St, Suite 400\nAustin, TX 78701"}
          className="w-full rounded-md border border-border bg-input px-2.5 py-1.5 text-xs text-content placeholder:text-content-faint outline-none focus:border-accent"
        />
        <p className="text-[11px] leading-snug text-content-faint">
          Appended below the unsubscribe line on every campaign email. Campaigns cannot be
          approved while this is blank.
        </p>
      </div>

      {/* Global suppression list */}
      <div className="space-y-2">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-1.5 text-[11px] font-medium text-content">
            <ShieldBan className="h-3.5 w-3.5 text-content-muted" />
            <span>Global suppression list</span>
            <span className="tabular-nums text-content-muted">({suppressions.length})</span>
          </div>
        </div>

        <form onSubmit={handleAddSuppression} className="flex gap-1.5">
          <input
            type="text"
            value={newTarget}
            onChange={(e) => setNewTarget(e.target.value)}
            placeholder="person@domain.com or @domain.com"
            aria-label="Suppress email or domain"
            className="min-w-0 flex-1 rounded-md border border-border bg-input px-2 py-1 text-xs text-content placeholder:text-content-faint outline-none focus:border-accent"
          />
          <input
            type="text"
            value={newReason}
            onChange={(e) => setNewReason(e.target.value)}
            placeholder="Reason (optional)"
            aria-label="Suppression reason"
            className="w-28 rounded-md border border-border bg-input px-2 py-1 text-xs text-content placeholder:text-content-faint outline-none focus:border-accent"
          />
          <button
            type="submit"
            disabled={addingSuppression || !newTarget.trim()}
            className="inline-flex items-center gap-1 rounded-md bg-elevated px-2.5 py-1 text-xs font-medium text-content hover:bg-surface disabled:opacity-40"
          >
            <Plus className="h-3 w-3" />
            Add
          </button>
        </form>
        {suppressionError && (
          <p className="text-[11px] text-error">{suppressionError}</p>
        )}

        {suppressions.length > 3 && (
          <div className="relative">
            <Search className="pointer-events-none absolute left-2 top-1/2 h-3 w-3 -translate-y-1/2 text-content-faint" />
            <input
              type="text"
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
              placeholder="Filter suppressions…"
              aria-label="Filter suppressions"
              className="w-full rounded-md border border-border bg-input py-1 pl-6 pr-2 text-xs text-content placeholder:text-content-faint outline-none focus:border-accent"
            />
          </div>
        )}

        <div className="max-h-44 divide-y divide-border-subtle overflow-y-auto rounded-lg border border-border bg-surface/60">
          {filteredSuppressions.length === 0 ? (
            <div className="px-3 py-2 text-[11px] text-content-muted">
              {suppressions.length === 0
                ? "No suppressed addresses or domains yet."
                : "No matches."}
            </div>
          ) : (
            filteredSuppressions.map((item) => {
              const confirming = confirmRemoveId === item.id;
              return (
                <div
                  key={item.id}
                  className="flex flex-col gap-1 px-2.5 py-1.5 text-xs"
                >
                  <div className="flex items-center gap-2">
                    <span className="min-w-0 flex-1 truncate font-mono text-[11px] text-content">
                      {item.kind === "domain" ? `@${item.pattern}` : item.pattern}
                    </span>
                    <span
                      className={cn(
                        "shrink-0 rounded-full px-1.5 py-0.5 text-[10px] font-medium",
                        item.source === "unsubscribe"
                          ? "bg-error/15 text-error"
                          : item.source === "bounce"
                            ? "bg-warning/15 text-warning"
                            : "bg-elevated text-content-secondary",
                      )}
                    >
                      {item.source}
                    </span>
                    {!confirming ? (
                      <button
                        type="button"
                        onClick={() => setConfirmRemoveId(item.id)}
                        title="Remove suppression"
                        aria-label={`Remove ${item.pattern}`}
                        className="rounded p-1 text-content-muted hover:bg-surface hover:text-error"
                      >
                        <Trash2 className="h-3 w-3" />
                      </button>
                    ) : (
                      <div className="flex items-center gap-1">
                        <button
                          type="button"
                          onClick={() => handleRemoveSuppression(item.id)}
                          className="inline-flex items-center gap-0.5 rounded bg-error px-1.5 py-0.5 text-[10px] font-medium text-white"
                        >
                          <Check className="h-2.5 w-2.5" />
                          Remove
                        </button>
                        <button
                          type="button"
                          onClick={() => setConfirmRemoveId(null)}
                          className="rounded px-1.5 py-0.5 text-[10px] text-content-secondary hover:bg-surface"
                        >
                          Cancel
                        </button>
                      </div>
                    )}
                  </div>
                  {confirming && item.source === "unsubscribe" && (
                    <p className="text-[10px] leading-snug text-error">
                      This recipient asked to unsubscribe. Removing them allows future
                      campaigns to email them again.
                    </p>
                  )}
                  {item.reason && !confirming && (
                    <p className="truncate text-[10px] text-content-faint">{item.reason}</p>
                  )}
                </div>
              );
            })
          )}
        </div>
      </div>
    </section>
  );
}
