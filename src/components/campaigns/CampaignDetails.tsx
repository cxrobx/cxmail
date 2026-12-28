import { useState, type ReactNode } from "react";
import { ChevronRight } from "lucide-react";
import {
  actorText,
  canMoveStart,
  checkCounts,
  emails,
  eventText,
  exclusionReason,
  firstSendDay,
  hoursText,
  isFinished,
  longDay,
  paceText,
  parseTime,
  skipped,
  stamp,
} from "@/lib/campaigns";
import { cn } from "@/lib/utils";
import type { CampaignDetail, CampaignSummary } from "@/types/campaigns";
import { Forecast, Results } from "./Results";
import { link, primary, quiet } from "./Question";

type Props = {
  detail: CampaignDetail;
  remote: boolean;
  busy: string | null;
  onStartDate: (day: string | null) => void;
  onShowAddress: (show: boolean) => void;
  onChanged: () => void;
};

/** The settings and the history: everything that isn't an email or a decision. */
export default function CampaignDetails({ detail, remote, busy, onStartDate, onShowAddress, onChanged }: Props) {
  const c = detail.summary;
  const ends = parseTime(c.latest_approval?.expires_at);
  const left = skipped(detail);
  return (
    <div className="flex-1 space-y-5 overflow-y-auto px-5 py-4 text-[13px] text-content">
      <Group title="Sending">
        <StartDate key={`${c.id}:${c.start_date ?? ""}`} campaign={c} busy={busy === "start-date"} onSave={onStartDate} />
        <Fact title="Hours">{hoursText(c)}</Fact>
        <Fact title="Pace">{paceText(c)}</Fact>
        {c.counts.sends_today_account > 0 && (
          <Fact title="Sent today from this address">
            {c.counts.sends_today_account.toLocaleString()} of {c.daily_cap.toLocaleString()}
          </Fact>
        )}
        {!isFinished(c) && (
          <Fact title="Your approval">
            {ends
              ? `${ends > new Date() ? "Lasts until" : "Ran out"} ${stamp(ends)}`
              : `Lasts ${c.approval_ttl_days} days once you approve`}
          </Fact>
        )}
        {detail.email_check && detail.email_check.passed + detail.email_check.emails.length > 0 && (
          <Fact title="Email check">{checkCounts(detail.email_check)}</Fact>
        )}
        {(detail.performance?.forecast.remaining ?? 0) > 0 && (
          <div className="px-3.5 py-2.5">
            <Forecast data={detail.performance?.forecast} />
          </div>
        )}
      </Group>

      {!isFinished(c) && (
        <Group title="Email ending">
          <AddressSwitch shown={c.show_postal_address !== false} busy={busy === "mailing-address"} onChange={onShowAddress} />
        </Group>
      )}

      <Group title="More">
        <More key={`results:${c.id}`} title="Results" value={c.counts.sends_sent ? `${c.counts.sends_sent.toLocaleString()} sent` : "Nothing sent yet"} startsOpen={c.counts.sends_sent > 0}>
          <Counts campaign={c} />
          <Results detail={detail} readOnly={remote} reload={onChanged} />
        </More>
        <More key={`template:${c.id}`} title="Template" value={emails(detail.steps.length)}>
          <p className="text-xs text-content-muted">
            {detail.subjects
              ? "Most emails here were written one by one and don’t use this. Pick a person to read theirs."
              : "Everyone’s email starts from this. Pick a person to read theirs finished."}
          </p>
          {detail.steps.map((step) => (
            <div key={step.step_order} className="mt-3">
              <div className="text-xs text-content-muted">
                {step.step_order === 1
                  ? "First email"
                  : step.delay_seconds_override
                    ? `Follow-up, ${step.delay_seconds_override} seconds later (test)`
                    : `Follow-up, ${step.delay_days} day${step.delay_days === 1 ? "" : "s"} later`}
              </div>
              <div className="font-semibold">{step.subject_template ?? "A reply to the first email"}</div>
              <pre className="mt-1 select-text whitespace-pre-wrap break-words font-sans leading-relaxed text-content-secondary">
                {step.body_template}
              </pre>
            </div>
          ))}
        </More>
        {left.length > 0 && (
          <More key={`skipped:${c.id}`} title="Skipped" value={left.reduce((n, g) => n + g.emails.length, 0).toLocaleString()}>
            {left.map((g) => (
              <div key={g.reason} className="mb-2 last:mb-0">
                <div className="font-semibold">{exclusionReason(g.reason)}</div>
                {g.emails.map((address) => (
                  <div key={address} className="select-text text-content-secondary">
                    {address}
                  </div>
                ))}
              </div>
            ))}
          </More>
        )}
        <More key={`activity:${c.id}`} title="Activity" value={detail.events.length.toLocaleString()}>
          {detail.events.length === 0 && <p className="text-content-muted">Nothing yet.</p>}
          <ul className="space-y-2">
            {detail.events.map((e) => {
              const at = parseTime(e.created_at);
              const who = typeof e.detail?.email === "string" ? e.detail.email : null;
              return (
                <li key={e.id} className="flex items-start justify-between gap-4">
                  <div className="min-w-0">
                    <div>{eventText(e.event_type)}</div>
                    <div className="break-words text-xs text-content-muted">{[actorText(e.actor), who].filter(Boolean).join(" · ")}</div>
                  </div>
                  <span className="shrink-0 text-xs tabular-nums text-content-muted">{at && stamp(at)}</span>
                </li>
              );
            })}
          </ul>
        </More>
      </Group>
    </div>
  );
}

function Group({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section aria-label={title}>
      <h3 className="mb-1.5 text-xs font-semibold text-content-muted">{title}</h3>
      <div className="divide-y divide-border-subtle rounded-lg border border-border-subtle bg-surface-solid">{children}</div>
    </section>
  );
}

function Fact({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div className="flex flex-wrap items-baseline justify-between gap-x-6 gap-y-0.5 px-3.5 py-2.5">
      <span className="font-semibold">{title}</span>
      <span className="tabular-nums text-content-secondary">{children}</span>
    </div>
  );
}

function More({ title, value, startsOpen = false, children }: { title: string; value: string; startsOpen?: boolean; children: ReactNode }) {
  const [open, setOpen] = useState(startsOpen);
  return (
    <div>
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
        className="flex w-full items-center gap-3 rounded-lg px-3.5 py-2.5 text-left outline-none hover:bg-elevated/60 focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-accent"
      >
        <span className="flex-1 font-semibold">{title}</span>
        <span className="tabular-nums text-content-secondary">{value}</span>
        <ChevronRight aria-hidden className={cn("h-4 w-4 text-content-muted transition-transform", open && "rotate-90")} />
      </button>
      {open && <div className="space-y-3 px-3.5 pb-3.5 pt-1">{children}</div>}
    </div>
  );
}

function Counts({ campaign: { counts: t } }: { campaign: CampaignSummary }) {
  if (!t.sends_sent) return null;
  return (
    <dl className="grid grid-cols-4 gap-2 tabular-nums">
      {(
        [
          ["Sent", t.sends_sent],
          ["Replied", t.replied],
          ["Bounced", t.bounced],
          ["Unsubscribed", t.unsubscribed],
        ] as const
      ).map(([label, n]) => (
        <div key={label}>
          <dt className="text-xs text-content-muted">{label}</dt>
          <dd className="font-semibold">{n.toLocaleString()}</dd>
        </div>
      ))}
    </dl>
  );
}

function todayYmd(): string {
  const d = new Date();
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

/** The day sending may begin. A person may bring it earlier or clear it until the
 * first send; agents may only push it later (enforced in Rust). */
function StartDate({ campaign: c, busy, onSave }: { campaign: CampaignSummary; busy: boolean; onSave: (day: string | null) => void }) {
  const [editing, setEditing] = useState(false);
  const [value, setValue] = useState(c.start_date ?? "");
  const day = firstSendDay(c);
  const editable = canMoveStart(c);
  if (!editable) return day && <Fact title="Started">{longDay(day)}</Fact>;
  return (
    <div data-testid="campaign-start-date">
      <Fact title="Start date">
        {day ? longDay(day) : "As soon as it’s approved"}
        {!editing && (
          <button type="button" className={cn(link, "ml-3")} onClick={() => setEditing(true)}>
            Change
          </button>
        )}
      </Fact>
      {editing && (
        <div className="px-3.5 pb-3">
          <div className="flex flex-wrap items-center gap-2">
            <input
              type="date"
              aria-label="Start date"
              min={todayYmd()}
              value={value}
              disabled={busy}
              onChange={(e) => setValue(e.target.value)}
              className="rounded-md border border-border bg-input px-2 py-1 text-[13px] text-content [color-scheme:light_dark]"
            />
            <button type="button" className={primary} disabled={busy || !value || value === c.start_date} onClick={() => onSave(value)}>
              {c.start_date ? "Move" : "Set"}
            </button>
            {c.start_date && (
              <button type="button" className={quiet} disabled={busy} onClick={() => onSave(null)}>
                Clear
              </button>
            )}
            <button type="button" className={link} disabled={busy} onClick={() => setEditing(false)}>
              Cancel
            </button>
          </div>
          <p className="mt-2 text-xs text-content-muted">Nothing sends before this day. Changing it never needs a new approval.</p>
        </div>
      )}
    </div>
  );
}

/** Whether this campaign's emails print the postal address. People only: agents
 * have no way to change it. */
function AddressSwitch({ shown, busy, onChange }: { shown: boolean; busy: boolean; onChange: (show: boolean) => void }) {
  return (
    <div className="flex items-center gap-4 px-3.5 py-2.5">
      <div className="min-w-0 flex-1">
        <div id="mailing-address-label" className="font-semibold">
          Show mailing address
        </div>
        <div id="mailing-address-hint" className="text-xs text-content-secondary">
          {shown
            ? "Printed under the “no thanks” line."
            : "Hidden in this campaign’s emails. Your saved address isn’t deleted."}{" "}
          US law requires a mailing address in sales emails.
        </div>
      </div>
      <button
        type="button"
        role="switch"
        aria-checked={shown}
        aria-labelledby="mailing-address-label"
        aria-describedby="mailing-address-hint"
        disabled={busy}
        onClick={() => onChange(!shown)}
        className={cn(
          "flex h-5 w-9 shrink-0 items-center rounded-full border p-px outline-none transition-colors focus-visible:ring-2 focus-visible:ring-accent disabled:opacity-50",
          shown ? "border-accent bg-accent" : "border-border bg-elevated",
        )}
      >
        <span className={cn("h-4 w-4 rounded-full bg-white shadow transition-transform", shown ? "translate-x-4" : "translate-x-0")} />
      </button>
    </div>
  );
}
