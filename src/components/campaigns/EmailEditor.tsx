import { useCallback, useEffect, useRef, useState } from "react";
import { ArrowLeft, Check, Pencil, Trash2 } from "lucide-react";
import { api } from "@/lib/tauri";
import type { CampaignEmail, SuggestedEdit, WordsCheck } from "@/types/campaigns";

type Parts = Record<string, string>;

/** One pass, so text somebody types can't be read as another placeholder. */
export function fillParts(text: string, parts: Parts): string {
  return text.replace(/\{\{\s*(\w+)\s*\}\}/g, (all, name: string) =>
    Object.prototype.hasOwnProperty.call(parts, name) ? parts[name].trim() : all,
  );
}

const capital = (text: string) => text.charAt(0).toUpperCase() + text.slice(1);

/** "subject_line" reads as "Subject line". A part that is a whole email says which. */
export function partLabel(email: CampaignEmail, name: string): string {
  const whole = email.steps.findIndex((s) => s.body.trim() === `{{${name}}}`);
  return whole < 0
    ? capital(name.replace(/_/g, " ").replace(/\burl\b/, "link"))
    : stepLabel(email, whole);
}

function stepLabel(email: CampaignEmail, index: number): string {
  if (index === 0) return "First email";
  return email.steps.length > 2 ? `Follow-up ${index}` : "Follow-up";
}

/** What the email check said about one email, in a sentence. */
export function checkSentence(check: WordsCheck | null): string {
  if (!check) return "";
  const why = capital(check.reasons.join("; "));
  switch (check.state) {
    case "passed":
      return "Passed the email check.";
    case "allowed":
      return `You chose to send this anyway.${why && ` ${why}.`}`;
    case "held":
      return `Held by the email check, so it won’t send. ${why}.`;
    default:
      return "Not checked yet. It won’t send until it is.";
  }
}

/** The backend names a stale screen for other callers. A person reads the rest. */
function plain(err: unknown): string {
  return capital((err instanceof Error ? err.message : String(err)).replace(/^.*fingerprint_mismatch: /, ""));
}

function WholeEmail({ email, parts }: { email: CampaignEmail; parts: Parts }) {
  const first = fillParts(email.steps[0]?.subject ?? "", parts);
  const reply = /^re:/i.test(first) ? first : `Re: ${first}`;
  return (
    <div className="space-y-2">
      {email.steps.map((s, i) => (
        <div key={s.step_order} className="rounded-lg border border-border-subtle bg-surface/60 p-3.5">
          <div className="text-[11px] text-content-muted">{stepLabel(email, i)}</div>
          <div className="mt-0.5 text-xs font-semibold text-content">
            {s.subject ? fillParts(s.subject, parts) : reply}
          </div>
          <pre className="mt-2 whitespace-pre-wrap break-words font-sans text-xs leading-relaxed text-content">
            {fillParts(s.body, parts)}
          </pre>
        </div>
      ))}
      <p className="text-[11px] text-content-muted">
        Your address and the unsubscribe line are added when it sends.
      </p>
    </div>
  );
}

/** Text typed before leaving comes back, unless the email or its suggestion changed. */
let kept: { seen: string; draft: Parts } | null = null;

const heading = "text-xs font-semibold uppercase tracking-wider text-content-muted";
const notice = "rounded-lg border border-warning/40 bg-warning/10 p-3 text-xs text-content";
const quiet =
  "inline-flex items-center gap-1.5 rounded-md bg-elevated px-3 py-1.5 text-xs font-medium text-content hover:bg-surface disabled:opacity-40";

type Props = {
  campaignId: string;
  recipientId: number;
  onClose: () => void;
  /** Something was saved or discarded, so the campaign behind this reads again. */
  onSaved: () => void;
};

/** One person's email: change the parts written for them, or decide on a suggested edit. */
export default function EmailEditor({ campaignId, recipientId, onClose, onSaved }: Props) {
  const [email, setEmail] = useState<CampaignEmail | null>(null);
  const [draft, setText] = useState<Parts | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState<string | null>(null);
  const open = useRef(true);

  const load = useCallback(async () => {
    try {
      const next = await api.campaigns.openEmail(campaignId, recipientId);
      if (!open.current) return;
      setEmail(next);
      if (kept?.seen === next.revision) setText(kept.draft);
    } catch (err) {
      if (open.current) setError(plain(err));
    }
  }, [campaignId, recipientId]);

  useEffect(() => {
    open.current = true;
    void load();
    return () => {
      open.current = false;
    };
  }, [load]);

  const now: Parts = Object.fromEntries((email?.parts ?? []).map((p) => [p.name, p.value]));
  const s = email?.suggestion ?? null;
  const reviewing = Boolean(email && s && !s.stale && !draft && !email.blocked);
  const parts = draft ?? (reviewing && s ? s.parts : now);
  const changed = Boolean(email?.parts.some((p) => parts[p.name].trim() !== p.value));

  function setDraft(text: Parts) {
    if (email) kept = { seen: email.revision, draft: text };
    setText(text);
    setSaved(null);
  }

  async function decide(run: () => Promise<CampaignEmail>, done: string) {
    setBusy(true);
    setError(null);
    setSaved(null);
    try {
      const out = await run();
      if (kept?.seen === email?.revision) kept = null;
      onSaved();
      if (!open.current) return;
      setEmail(out);
      setText(null);
      setSaved(done);
    } catch (err) {
      if (open.current) setError(plain(err));
    } finally {
      if (open.current) setBusy(false);
    }
  }

  function save() {
    if (!email) return;
    void decide(
      () =>
        api.campaigns.saveEmail({
          campaign_id: campaignId,
          recipient_id: recipientId,
          revision: email.revision,
          parts,
        }),
      "Saved.",
    );
  }

  function discard() {
    if (!email) return;
    void decide(
      () => api.campaigns.discardEdit(campaignId, recipientId, email.revision),
      "Suggestion discarded. The email stays as it was.",
    );
  }

  return (
    <section aria-label="Edit email" className="flex flex-1 flex-col overflow-hidden">
      <div className="flex items-center gap-3 border-b border-border-subtle px-5 py-3">
        <button
          type="button"
          onClick={onClose}
          className="inline-flex shrink-0 items-center gap-1 whitespace-nowrap rounded-md px-2 py-1 text-xs text-content-secondary hover:bg-surface hover:text-content"
        >
          <ArrowLeft className="h-3.5 w-3.5" />
          Back to campaign
        </button>
        <div className="min-w-0 flex-1">
          <h2 className="truncate text-sm font-semibold text-content">
            {reviewing ? "Suggested edit" : "Edit email"}
          </h2>
          <p className="truncate text-[11px] text-content-secondary">
            {email && (
              <>
                <span className="font-mono">{email.email}</span> · {email.campaign_name}
              </>
            )}
          </p>
        </div>
        {email && reviewing && (
          <button type="button" className={quiet} disabled={busy} onClick={() => setDraft({ ...parts })}>
            <Pencil className="h-3.5 w-3.5" />
            Change it
          </button>
        )}
        {email && s && !s.stale && !reviewing && !email.blocked && (
          <button
            type="button"
            className={quiet}
            disabled={busy}
            onClick={() => {
              kept = null;
              setText(null);
            }}
          >
            <ArrowLeft className="h-3.5 w-3.5" />
            Back to suggestion
          </button>
        )}
        {email && s && (reviewing || s.stale || email.blocked) && (
          <button type="button" className={quiet} disabled={busy} onClick={discard}>
            <Trash2 className="h-3.5 w-3.5" />
            Discard
          </button>
        )}
        {email && !email.blocked && (
          <button
            type="button"
            disabled={busy || !(reviewing || changed)}
            onClick={save}
            className="inline-flex items-center gap-1.5 whitespace-nowrap rounded-md bg-accent px-3 py-1.5 text-xs font-semibold text-white disabled:opacity-40"
          >
            <Check className="h-3.5 w-3.5" />
            {busy ? (email.check ? "Saving and checking…" : "Saving…") : reviewing ? "Use this" : "Save"}
          </button>
        )}
      </div>

      <div className="flex-1 space-y-4 overflow-y-auto px-5 py-4">
        {error && (
          <div role="alert" className="rounded-lg border border-error/40 bg-error/10 p-3 text-xs text-error">
            {error}
          </div>
        )}
        {!email && !error && <p className="text-xs text-content-muted">Loading email…</p>}
        {email && (
          <>
            {email.blocked && <div className={notice}>{email.blocked}</div>}
            {s?.stale && (
              <div className={notice}>
                The email changed after an edit was suggested, so that suggestion can’t be used.
                Discard it, or save your own change.
              </div>
            )}
            {s && !s.stale && !reviewing && !email.blocked && (
              <div className={notice}>Saving your version replaces the suggested edit.</div>
            )}
            {/* The check read the saved words, not the ones being typed. */}
            {(saved || (!reviewing && !changed && email.check)) && (
              <p role="status" className="text-xs text-content-secondary">
                {[saved, reviewing ? "" : checkSentence(email.check)].filter(Boolean).join(" ")}
              </p>
            )}

            {reviewing && s ? (
              <div className="space-y-2">
                <h3 className={heading}>What would change</h3>
                {email.parts
                  .filter((p) => s.parts[p.name] !== p.value)
                  .map((p) => (
                    <div
                      key={p.name}
                      aria-label={partLabel(email, p.name)}
                      role="group"
                      className="rounded-lg border border-border-subtle bg-surface/60 p-3.5 text-xs"
                    >
                      <div className="font-semibold text-content">{partLabel(email, p.name)}</div>
                      <div className="mt-2 grid gap-3 md:grid-cols-2">
                        {(
                          [
                            ["Now", p.value, "text-content-secondary"],
                            ["Suggested", s.parts[p.name], "text-content"],
                          ] as const
                        ).map(([label, text, tone]) => (
                          <div key={label}>
                            <div className="text-[11px] text-content-muted">{label}</div>
                            <pre className={`mt-0.5 whitespace-pre-wrap break-words font-sans leading-relaxed ${tone}`}>
                              {text}
                            </pre>
                          </div>
                        ))}
                      </div>
                    </div>
                  ))}
                {s.check && <p className="text-xs text-content-secondary">{checkSentence(s.check)}</p>}
                <p className="text-xs text-content-secondary">
                  This email waits until you decide. Everyone else’s is unaffected.
                </p>
              </div>
            ) : (
              !email.blocked && (
                <div className="space-y-3">
                  {email.parts.map((p) => {
                    const label = partLabel(email, p.name);
                    const field = {
                      value: parts[p.name],
                      disabled: busy,
                      onChange: (e: { target: { value: string } }) => {
                        setSaved(null);
                        setDraft({ ...parts, [p.name]: e.target.value });
                      },
                      className:
                        "mt-1 w-full resize-none rounded-md border border-border bg-input px-2.5 py-1.5 text-xs leading-relaxed text-content outline-none focus:border-accent [field-sizing:content]",
                    };
                    return (
                      <label key={p.name} className="block text-xs font-medium text-content">
                        {label}
                        {p.single_line ? (
                          <input type="text" maxLength={250} {...field} />
                        ) : (
                          <textarea rows={Math.min(12, parts[p.name].split("\n").length + 1)} {...field} />
                        )}
                      </label>
                    );
                  })}
                  <p className="text-[11px] text-content-muted">
                    Only this person’s email changes.
                    {email.approved && " Saving approves the new words for them."}
                    {email.check && " The email check reads it as soon as you save."}
                  </p>
                </div>
              )
            )}

            <div className="space-y-2">
              <h3 className={heading}>
                {reviewing ? "The whole email, with the change" : "The whole email"}
              </h3>
              <WholeEmail email={email} parts={parts} />
            </div>
          </>
        )}
      </div>
    </section>
  );
}

/** Edits an agent suggested. Each of those emails waits for a person. */
export function SuggestedEdits({ edits, onOpen }: { edits?: SuggestedEdit[]; onOpen: (recipientId: number) => void }) {
  if (!edits?.length) return null;
  const one = edits.length === 1;
  return (
    <section
      aria-label="Suggested edits"
      className="rounded-lg border border-warning/40 bg-warning/10 text-xs"
    >
      <div className="px-3.5 py-2.5">
        <div className="font-semibold text-content">
          Suggested edits: {one ? "1 email waits for you" : `${edits.length} emails wait for you`}
        </div>
        <p className="mt-0.5 text-content-secondary">
          {one ? "It won’t" : "They won’t"} send until you decide. Everyone else’s email is unaffected.
        </p>
      </div>
      <ul className="divide-y divide-border-subtle border-t border-border-subtle">
        {edits.map((e) => (
          <li key={e.recipient_id} className="flex items-start gap-3 px-3.5 py-2">
            <div className="min-w-0 flex-1">
              <div className="truncate text-content">
                <span className="font-medium">{e.subject || "The email changed since"}</span>{" "}
                <span className="font-mono text-[11px] text-content-muted">{e.email}</span>
              </div>
              <div className="mt-0.5 text-content-secondary">
                {e.stale ? "Out of date" : checkSentence(e.check)}
              </div>
            </div>
            <button
              type="button"
              aria-label={`Review the edit to ${e.email}`}
              onClick={() => onOpen(e.recipient_id)}
              className="shrink-0 rounded-md bg-elevated px-2.5 py-1 text-[11px] font-medium text-content hover:bg-surface"
            >
              Review
            </button>
          </li>
        ))}
      </ul>
    </section>
  );
}
