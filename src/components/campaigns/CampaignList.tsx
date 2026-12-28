import { useState } from "react";
import { ChevronRight } from "lucide-react";
import { GROUPS, groupOf, listLine } from "@/lib/campaigns";
import { cn } from "@/lib/utils";
import type { CampaignSummary } from "@/types/campaigns";

export const heading = "px-2.5 pb-1 pt-3 text-xs font-semibold text-content-muted";
export const row =
  "block w-full rounded-lg px-2.5 py-2 text-left outline-none transition-colors focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-accent";
export const rowTone = (selected: boolean) => (selected ? "bg-accent/20" : "hover:bg-elevated/60");

type Props = { campaigns: CampaignSummary[]; selected: string | null; onSelect: (id: string) => void };

/** Every campaign, the ones that need a person first. */
export default function CampaignList({ campaigns, selected, onSelect }: Props) {
  const [opened, setOpened] = useState(false);
  return (
    <nav aria-label="Campaigns" className="flex-1 overflow-y-auto px-1.5 pb-3">
      {GROUPS.map(([group, title]) => {
        const rows = campaigns.filter((c) => groupOf(c) === group);
        if (!rows.length) return null;
        const items = rows.map((c) => (
          <button
            key={c.id}
            type="button"
            aria-current={c.id === selected || undefined}
            onClick={() => onSelect(c.id)}
            className={cn(row, rowTone(c.id === selected))}
          >
            <span className="line-clamp-2 break-words text-[13px] font-semibold leading-snug text-content">{c.name}</span>
            <span className={cn("mt-0.5 block truncate text-xs", group === "needs" ? "text-warning" : "text-content-secondary")}>
              {listLine(c)}
            </span>
          </button>
        ));
        if (group !== "rest")
          return (
            <section key={group} aria-label={title}>
              <h2 className={heading}>{title}</h2>
              {items}
            </section>
          );
        // Closed while there is something above it, unless the open campaign is in it.
        const open = opened || rows.length === campaigns.length || rows.some((c) => c.id === selected);
        return (
          <section key={group} aria-label={title}>
            <button
              type="button"
              aria-expanded={open}
              onClick={() => setOpened(!opened)}
              className="mt-2 flex w-full items-center gap-1.5 rounded-lg px-2.5 py-1.5 text-left text-xs font-semibold text-content-muted outline-none hover:text-content focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-accent"
            >
              <ChevronRight aria-hidden className={cn("h-3.5 w-3.5 shrink-0 transition-transform", open && "rotate-90")} />
              <span className="flex-1">{title}</span>
              <span className="tabular-nums">{rows.length}</span>
            </button>
            {open && items}
          </section>
        );
      })}
    </nav>
  );
}
