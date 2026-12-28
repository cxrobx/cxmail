import { useRef, useState, type KeyboardEvent } from "react";
import { ChevronRight } from "lucide-react";
import { people as countPeople, type Everyone, type Row } from "@/lib/campaigns";
import { cn } from "@/lib/utils";
import { heading, row, rowTone } from "./CampaignList";

/** With more people than this, finding one by name is quicker than scrolling. */
const SEARCHABLE = 12;

type Props = {
  everyone: Everyone;
  selected: number | null;
  onSelect: (id: number) => void;
  onDetails: () => void;
};

/** Who gets an email. Up and down move through them, and the email beside follows. */
export default function CampaignPeople({ everyone, selected, onSelect, onDetails }: Props) {
  const [query, setQuery] = useState("");
  const [showsOut, setShowsOut] = useState(false);
  const list = useRef<HTMLDivElement>(null);
  const q = query.trim().toLowerCase();
  const match = (r: Row) => !q || r.search.includes(q);
  const needs = everyone.needs.filter(match);
  const emails = everyone.emails.filter(match);
  const out = everyone.leftOut.filter(match);
  const total = everyone.needs.length + everyone.emails.length + everyone.leftOut.length;

  function move(e: KeyboardEvent) {
    if ((e.key !== "ArrowDown" && e.key !== "ArrowUp") || e.metaKey || e.altKey || e.ctrlKey) return;
    const order = [...needs, ...emails];
    const at = order.findIndex((r) => r.id === selected);
    const next = order[at < 0 ? 0 : at + (e.key === "ArrowDown" ? 1 : -1)];
    e.preventDefault();
    if (!next) return;
    onSelect(next.id);
    list.current?.querySelector<HTMLElement>(`[data-person="${next.id}"]`)?.focus();
  }

  const item = (r: Row) => (
    <button
      key={r.id}
      type="button"
      data-person={r.id}
      aria-current={r.id === selected || undefined}
      onClick={() => onSelect(r.id)}
      className={cn(row, rowTone(r.id === selected))}
    >
      <span className="flex items-baseline gap-2">
        <span className="min-w-0 flex-1 truncate text-[13px] font-semibold text-content">{r.name}</span>
        {r.status && <span className="shrink-0 text-xs text-content-muted">{r.status}</span>}
      </span>
      <span className={cn("block truncate text-xs", r.needs ? "text-warning" : "text-content-secondary")}>{r.line}</span>
    </button>
  );

  return (
    <div className="flex w-[clamp(168px,33%,264px)] shrink-0 flex-col border-r border-border-subtle">
      {total > SEARCHABLE && (
        <div className="px-3 pt-3">
          <input
            type="search"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            aria-label="Find a person"
            placeholder="Name, address or subject"
            className="w-full rounded-md border border-border bg-input px-2.5 py-1 text-[13px] text-content outline-none placeholder:text-content-faint focus:border-accent"
          />
        </div>
      )}
      <div ref={list} onKeyDown={move} className="flex-1 overflow-y-auto px-1.5 pb-3">
        {needs.length > 0 && (
          <section aria-label="Needs you">
            <h3 className={heading}>Needs you</h3>
            {needs.map(item)}
          </section>
        )}
        <section aria-label="Emails">
          <h3 className={heading}>Emails</h3>
          {emails.map(item)}
          {emails.length === 0 && (
            <p className="px-2.5 py-1 text-[13px] text-content-muted">
              {q ? "Nobody matches." : needs.length ? "Nobody else." : "Nobody is on this campaign yet."}
            </p>
          )}
        </section>
        {out.length > 0 && (
          <section aria-label="Left out">
            <h3 className={heading}>Left out</h3>
            <button type="button" aria-expanded={showsOut || q !== ""} onClick={() => setShowsOut(!showsOut)} className={cn(row, "flex items-start gap-1.5 hover:bg-elevated/60")}>
              <ChevronRight aria-hidden className={cn("mt-0.5 h-3.5 w-3.5 shrink-0 text-content-muted transition-transform", (showsOut || q) && "rotate-90")} />
              <span className="min-w-0">
                <span className="block text-[13px] text-content-secondary">{countPeople(out.length)}</span>
                <span className="block text-xs text-content-muted">{out.length === 1 ? "Gets" : "They get"} nothing from this</span>
              </span>
            </button>
            {(showsOut || q !== "") && (
              <ul className="pl-7 pr-2.5 text-[13px] text-content-muted">
                {out.map((r) => (
                  <li key={r.id} className="truncate py-0.5">
                    {r.name}
                  </li>
                ))}
              </ul>
            )}
          </section>
        )}
      </div>
      <button
        type="button"
        onClick={onDetails}
        className="flex items-center gap-2 border-t border-border-subtle px-4 py-3 text-left text-[13px] font-medium text-accent outline-none hover:bg-elevated/60 focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-accent"
      >
        <span className="flex-1">Details</span>
        <ChevronRight aria-hidden className="h-3.5 w-3.5" />
      </button>
    </div>
  );
}
