import type { CampaignPlan } from "@/types/campaigns";

/** Every message a plan would send, person by person. The samples above add the footer. */
export default function PlannedWording({ plan }: { plan: CampaignPlan }) {
  const followup = `Email 2, ${plan.delay_days} day${plan.delay_days === 1 ? "" : "s"} later if no reply`;
  return (
    <section className="space-y-2">
      <h3 className="text-xs font-semibold uppercase tracking-wider text-content-muted">
        Every message ({plan.assignments.length})
      </h3>
      <div className="divide-y divide-border-subtle rounded-lg border border-border-subtle bg-surface/60">
        {plan.assignments.map((a) => (
          <details key={a.id} className="group px-3.5 py-2 text-xs">
            <summary className="flex cursor-pointer items-baseline gap-3">
              <span className="min-w-0 flex-1 truncate font-mono text-[11px] text-content">
                {a.email}
              </span>
              <span className="shrink-0 text-[11px] text-content-muted">
                {[a.variant, a.district].filter(Boolean).join(" · ")}
              </span>
            </summary>
            {(
              [
                ["Email 1", a.subject, a.opener],
                [followup, a.followup_subject, a.followup],
              ] as const
            ).map(([label, subject, body]) => (
              <div key={label} className="mt-2.5 border-t border-border-subtle pt-2.5">
                <div className="text-[11px] text-content-muted">{label}</div>
                <div className="mt-0.5 font-medium text-content">{subject}</div>
                <pre className="mt-1.5 whitespace-pre-wrap break-words font-sans text-xs leading-relaxed text-content-secondary">
                  {body}
                </pre>
              </div>
            ))}
          </details>
        ))}
      </div>
    </section>
  );
}
