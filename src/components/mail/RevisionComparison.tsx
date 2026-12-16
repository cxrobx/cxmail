import { useMemo, useState } from "react";
import { compareRevision, chosenText } from "@/lib/writingRevisions";

export default function RevisionComparison({
  original,
  candidate,
  onApply,
}: {
  original: string;
  candidate: string;
  onApply: (text: string) => void;
}) {
  const lines = useMemo(
    () => compareRevision(original, candidate),
    [original, candidate],
  );
  const [accepted, setAccepted] = useState<Set<number>>(() => new Set());
  const text = chosenText(lines, accepted);
  const choose = (i: number, yes: boolean) =>
    setAccepted((current) => {
      const next = new Set(current);
      if (yes) next.add(i);
      else next.delete(i);
      return next;
    });
  return (
    <div className="space-y-3 text-[13px] leading-relaxed text-content-secondary">
      {lines.map(({ original, proposed }, i) =>
        original === proposed ? (
          <p key={i} className="whitespace-pre-wrap">
            {original}
          </p>
        ) : (
          <div key={i} className="space-y-1">
            {original && (
              <del className="block whitespace-pre-wrap text-content-muted">
                {original}
              </del>
            )}
            {proposed && (
              <ins className="block whitespace-pre-wrap rounded bg-accent/10 px-1 text-content no-underline">
                {proposed}
              </ins>
            )}
            <div className="flex gap-1 text-xs">
              <button
                type="button"
                className="rounded px-2 py-1 aria-pressed:bg-accent/15 aria-pressed:text-accent"
                aria-pressed={accepted.has(i)}
                onClick={() => choose(i, true)}
              >
                Accept change
              </button>
              <button
                type="button"
                className="rounded px-2 py-1 aria-pressed:bg-elevated"
                aria-pressed={!accepted.has(i)}
                onClick={() => choose(i, false)}
              >
                Keep original
              </button>
            </div>
          </div>
        ),
      )}
      <button
        type="button"
        disabled={!text.trim() || accepted.size === 0}
        className="rounded bg-accent px-2.5 py-1 text-xs font-medium text-white disabled:opacity-50"
        onClick={() => onApply(text)}
      >
        Apply selected ({accepted.size})
      </button>
    </div>
  );
}
