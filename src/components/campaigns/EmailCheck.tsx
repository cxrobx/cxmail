import { useState } from "react";
import { ShieldAlert, ShieldCheck } from "lucide-react";
import { api } from "@/lib/tauri";
import type { CampaignDetail, CheckedEmail, EmailCheck as Check } from "@/types/campaigns";

const SHOWN = 5;

/** "74 passed · 2 held". Zero counts are left out. */
export function checkCounts(c: Check): string {
  return (
    [
      [c.passed, "passed"],
      [c.held, "held"],
      [c.unchecked, "not checked yet"],
      [c.allowed, "sending anyway"],
    ] as const
  )
    .filter(([n]) => n > 0)
    .map(([n, word]) => `${n} ${word}`)
    .join(" · ");
}

/** "The subject is too long; it asks for two things". */
function why(reasons: string[]): string {
  const text = reasons.join("; ");
  return text.charAt(0).toUpperCase() + text.slice(1);
}

type Props = {
  check?: Check | null;
  campaignId: string;
  onChanged: (detail: CampaignDetail) => void;
  onError: (message: string) => void;
  onEdit?: (recipientId: number) => void;
};

/** What the owner's email check said about every email still to send. */
export default function EmailCheck({ check, campaignId, onChanged, onError, onEdit }: Props) {
  const [all, setAll] = useState(false);
  const [armed, setArmed] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  if (!check || check.passed + check.emails.length === 0) return null;
  const stopped = check.held + check.unchecked;
  const Icon = stopped ? ShieldAlert : ShieldCheck;

  async function sendAnyway(email: CheckedEmail) {
    if (armed !== email.recipient_id) return setArmed(email.recipient_id);
    setBusy(true);
    try {
      onChanged(
        await api.campaigns.sendAnyway(campaignId, email.recipient_id, email.content_sha256),
      );
    } catch (err) {
      onError(err instanceof Error ? err.message : String(err));
    } finally {
      setArmed(null);
      setBusy(false);
    }
  }

  return (
    <section
      aria-label="Email check"
      className="rounded-lg border border-border-subtle bg-surface/60 text-xs"
    >
      <div className="flex items-start gap-2 px-3.5 py-2.5">
        <Icon className={`mt-px h-4 w-4 shrink-0 ${stopped ? "text-warning" : "text-success"}`} />
        <div>
          <div className="font-semibold tabular-nums text-content">
            Email check: {checkCounts(check)}
          </div>
          {stopped > 0 && (
            <p className="mt-0.5 text-content-secondary">
              {check.held > 0 && "Held emails don’t send. "}
              {check.unchecked > 0 && "Emails not checked yet wait for the next check."}
            </p>
          )}
        </div>
      </div>
      {check.emails.length > 0 && (
        <ul className="divide-y divide-border-subtle border-t border-border-subtle">
          {(all ? check.emails : check.emails.slice(0, SHOWN)).map((e) => (
            <li key={e.recipient_id} className="flex items-start gap-3 px-3.5 py-2">
              <div className="min-w-0 flex-1">
                <div className="truncate text-content">
                  <span className="font-medium">{e.subject || "No subject"}</span>{" "}
                  <span className="font-mono text-[11px] text-content-muted">{e.email}</span>
                </div>
                <div className="mt-0.5 text-content-secondary">
                  {e.state === "allowed" && "You chose to send this anyway. "}
                  {e.state === "unchecked" && !e.reasons.length && "Not checked yet"}
                  {why(e.reasons)}
                </div>
              </div>
              {onEdit && (
                <button
                  type="button"
                  aria-label={`Edit the email to ${e.email}`}
                  onClick={() => onEdit(e.recipient_id)}
                  className="shrink-0 rounded-md px-2.5 py-1 text-[11px] font-medium text-accent hover:bg-accent/10"
                >
                  Edit
                </button>
              )}
              {e.can_allow && (
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void sendAnyway(e)}
                  onBlur={() => setArmed(null)}
                  className={`shrink-0 whitespace-nowrap rounded-md px-2.5 py-1 text-[11px] font-medium disabled:opacity-40 ${
                    armed === e.recipient_id
                      ? "bg-warning text-black"
                      : "bg-elevated text-content hover:bg-surface"
                  }`}
                >
                  {armed === e.recipient_id ? "Confirm send" : "Send anyway"}
                </button>
              )}
            </li>
          ))}
        </ul>
      )}
      {check.emails.length > SHOWN && (
        <button
          type="button"
          onClick={() => setAll(!all)}
          className="w-full border-t border-border-subtle px-3.5 py-2 text-left font-medium text-accent"
        >
          {all ? "Show fewer" : `Show all ${check.emails.length}`}
        </button>
      )}
    </section>
  );
}
