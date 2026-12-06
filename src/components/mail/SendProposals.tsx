import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "@/lib/tauri";
import { useUIStore } from "@/stores/uiStore";
import type { ProposalRecipient, SendProposal } from "@/types/email";
import { cn } from "@/lib/utils";
import { ShieldCheck } from "lucide-react";

/**
 * Agent-proposed scheduled sends awaiting approval
 * (specs/scheduled-send-proposals.md). An agent's `propose_scheduled_send`
 * only snapshots drafts; nothing is scheduled until the person approves here
 * (or in CXMail Remote). Every recipient is shown — To, Cc and Bcc, never
 * truncated — because this is the last place a wrong address is visible.
 */

let pendingFocus: string | null = null;

/** Ask the Scheduled view to scroll to and highlight one proposal (deep links). */
export function requestProposalFocus(id: string) {
  pendingFocus = id;
  window.dispatchEvent(new CustomEvent("cxmail:send-proposal-focus", { detail: id }));
}

function fmtWhen(iso: string) {
  return new Date(iso).toLocaleString(undefined, {
    weekday: "short",
    month: "short",
    day: "numeric",
    hour: "numeric",
    minute: "2-digit",
    timeZoneName: "short",
  });
}

function addrs(list: ProposalRecipient[]) {
  return list.map((r) => (r.name ? `${r.name} <${r.email}>` : r.email)).join(", ");
}

function RecipientLine({ label, list }: { label: string; list: ProposalRecipient[] }) {
  if (list.length === 0) return null;
  return (
    <div className="flex gap-2 text-xs">
      <span className="w-8 shrink-0 text-content-muted">{label}</span>
      <span className="min-w-0 break-words text-content">{addrs(list)}</span>
    </div>
  );
}

function ProposalCard({
  proposal,
  focused,
  onDone,
}: {
  proposal: SendProposal;
  focused: boolean;
  onDone: () => void;
}) {
  const [skipped, setSkipped] = useState<Set<number>>(new Set());
  const [expanded, setExpanded] = useState<Set<number>>(new Set());
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (focused) ref.current?.scrollIntoView({ block: "start", behavior: "smooth" });
  }, [focused]);

  const keep = proposal.items.length - skipped.size;
  const open = proposal.items.filter((i) => i.status === "pending");
  // The live review read flagged every undecided draft: approving would schedule nothing.
  const nothingSendable = open.length > 0 && open.every((i) => i.draft_changed);
  const toggle = (pos: number) =>
    setSkipped((prev) => {
      const next = new Set(prev);
      if (next.has(pos)) next.delete(pos);
      else next.add(pos);
      return next;
    });

  const approve = async () => {
    setBusy(true);
    setError(null);
    try {
      const out = await api.schedule.approveProposal(proposal.id, proposal.proposal_sha256, [...skipped]);
      const parts = [`${out.scheduled} scheduled for ${fmtWhen(proposal.send_at)}`];
      if (out.stale) parts.push(`${out.stale} changed since proposed — not scheduled`);
      if (out.failed) parts.push(`${out.failed} could not be scheduled`);
      if (out.rejected) parts.push(`${out.rejected} skipped`);
      useUIStore.getState().addToast({
        type: out.stale || out.failed ? "error" : "success",
        message: parts.join(" · "),
        duration: 8000,
      });
      window.dispatchEvent(new CustomEvent("cxmail:scheduled-changed"));
      onDone();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const reject = async () => {
    setBusy(true);
    setError(null);
    try {
      await api.schedule.rejectProposal(proposal.id);
      useUIStore.getState().addToast({ type: "success", message: "Proposal rejected. Nothing was scheduled.", duration: 4000 });
      onDone();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div
      ref={ref}
      className={cn(
        "m-3 rounded-lg border bg-surface",
        focused ? "border-accent" : "border-border-subtle",
      )}
    >
      <div className="border-b border-border-subtle px-3 py-2.5">
        <div className="flex items-center gap-2 text-sm font-medium text-content">
          <ShieldCheck className="h-4 w-4 text-accent" />
          {proposal.items.length} email{proposal.items.length === 1 ? "" : "s"} proposed to send {fmtWhen(proposal.send_at)}
        </div>
        <div className="mt-0.5 text-xs text-content-muted">
          Proposed by an agent · nothing is scheduled until you approve · expires {fmtWhen(proposal.expires_at)}
        </div>
        {proposal.note && <div className="mt-1 text-xs text-content-secondary">“{proposal.note}”</div>}
        {nothingSendable && (
          <div className="mt-1.5 text-xs text-warning">
            Nothing here can send: every draft changed or was deleted after it was proposed. Reject it, or let it expire.
          </div>
        )}
      </div>

      {proposal.items.map((item) => {
        const off = skipped.has(item.position);
        return (
          <label
            key={item.position}
            className={cn(
              "flex cursor-pointer gap-3 border-b border-border-subtle px-3 py-2.5 last:border-b-0",
              off && "opacity-50",
            )}
          >
            <input
              type="checkbox"
              className="mt-1"
              checked={!off}
              onChange={() => toggle(item.position)}
              aria-label={`Send “${item.subject || "(no subject)"}”`}
            />
            <div className="min-w-0 flex-1 space-y-0.5">
              <div className="text-sm font-medium text-content">{item.subject || "(no subject)"}</div>
              <RecipientLine label="From" list={[{ name: item.from_name, email: item.from_email }]} />
              <RecipientLine label="To" list={item.to} />
              <RecipientLine label="Cc" list={item.cc} />
              <RecipientLine label="Bcc" list={item.bcc} />
              {item.draft_changed && (
                <div className="pt-1 text-xs text-warning">
                  This draft changed or was deleted after it was proposed. Approving won't send it.
                </div>
              )}
              <div
                className={cn(
                  "whitespace-pre-wrap pt-1 text-xs text-content-secondary",
                  !expanded.has(item.position) && "line-clamp-3",
                )}
              >
                {item.body_preview}
              </div>
              {(item.body_preview.length > 240 || item.body_preview.split("\n").length > 3) && (
                <button
                  type="button"
                  className="pt-0.5 text-xs font-medium text-accent hover:underline"
                  aria-expanded={expanded.has(item.position)}
                  onClick={(e) => {
                    // Inside the item's <label>: don't toggle its checkbox.
                    e.preventDefault();
                    e.stopPropagation();
                    setExpanded((prev) => {
                      const next = new Set(prev);
                      if (next.has(item.position)) next.delete(item.position);
                      else next.add(item.position);
                      return next;
                    });
                  }}
                >
                  {expanded.has(item.position) ? "Show less" : "Show full email"}
                </button>
              )}
            </div>
          </label>
        );
      })}

      {error && <div className="px-3 py-2 text-xs text-error">{error}</div>}
      <div className="flex items-center justify-end gap-2 px-3 py-2.5">
        <button
          onClick={reject}
          disabled={busy}
          className="rounded px-3 py-1.5 text-sm text-content-secondary hover:bg-base disabled:opacity-50"
        >
          Reject all
        </button>
        {!nothingSendable && (
          <button
            onClick={approve}
            disabled={busy || keep === 0}
            className="rounded bg-accent px-3 py-1.5 text-sm font-medium text-content hover:bg-accent-hover disabled:opacity-50"
          >
            {keep === proposal.items.length ? "Approve all" : `Approve ${keep}`}
          </button>
        )}
      </div>
    </div>
  );
}

export default function SendProposals({ onChanged }: { onChanged: () => void }) {
  const [proposals, setProposals] = useState<SendProposal[]>([]);
  const [focus, setFocus] = useState<string | null>(pendingFocus);

  const load = useCallback(async () => {
    try {
      setProposals(await api.schedule.listProposals("pending"));
    } catch (e) {
      console.error("Failed to load send proposals:", e);
    }
  }, []);

  useEffect(() => {
    void load();
    const onFocus = (e: Event) => {
      setFocus((e as CustomEvent<string>).detail);
      void load();
    };
    const onMutated = () => void load();
    window.addEventListener("cxmail:send-proposal-focus", onFocus);
    window.addEventListener("cxmail:scheduled-changed", onMutated);
    return () => {
      window.removeEventListener("cxmail:send-proposal-focus", onFocus);
      window.removeEventListener("cxmail:scheduled-changed", onMutated);
    };
  }, [load]);

  useEffect(() => {
    pendingFocus = null;
  }, []);

  if (proposals.length === 0) return null;
  return (
    <section aria-label="Awaiting your approval">
      <div className="px-3 pt-3 text-xs font-semibold uppercase tracking-wide text-content-muted">
        Awaiting your approval
      </div>
      {proposals.map((p) => (
        <ProposalCard
          key={p.id}
          proposal={p}
          focused={focus === p.id}
          onDone={() => {
            void load();
            onChanged();
          }}
        />
      ))}
    </section>
  );
}
