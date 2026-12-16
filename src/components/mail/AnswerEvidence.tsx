import { useRef, useState } from "react";
import type { MailAnswer, SearchResult } from "@/types/email";

export default function AnswerEvidence({
  answer,
  onOpen,
}: {
  answer: MailAnswer;
  onOpen: (message: SearchResult) => void;
}) {
  const [active, setActive] = useState<number | null>(null);
  const items = useRef<Array<HTMLButtonElement | null>>([]);
  const cited = [
    ...new Set(
      Array.from(answer.text.matchAll(/\[(\d+)\]/g), (m) => Number(m[1]) - 1),
    ),
  ].filter((i) => i >= 0 && i < answer.sources.length);
  const ordered = [
    ...cited,
    ...answer.sources.map((_, i) => i).filter((i) => !cited.includes(i)),
  ];
  return (
    <>
      <p className="whitespace-pre-wrap text-[13px] leading-relaxed text-content">
        {answer.text.split(/(\[\d+\])/).map((part, i) => {
          const index = Number(part.slice(1, -1)) - 1;
          if (i % 2 === 0 || !answer.sources[index]) return part;
          return (
            <button
              key={i}
              type="button"
              aria-label={`Show evidence ${index + 1}`}
              className="rounded px-0.5 font-medium text-accent hover:bg-elevated"
              onClick={() => {
                setActive(index);
                items.current[index]?.focus();
              }}
            >
              {part}
            </button>
          );
        })}
      </p>
      {answer.uncited && (
        <p className="mt-2 text-[11px] text-warning">
          This answer doesn't cite any of the messages below. Treat it as
          unverified.
        </p>
      )}
      {answer.warning && (
        <p className="mt-2 text-[11px] text-content-muted">
          Meaning search was unavailable. This answer uses keyword and document
          matches. Check Mail intelligence in Settings.
        </p>
      )}
      <div className="mt-2 space-y-2">
        {ordered.map((index) => {
          const { result, source, text } = answer.sources[index];
          const date = new Date(result.date);
          const stamp = Number.isNaN(date.getTime())
            ? result.date
            : date.toLocaleString(undefined, {
                dateStyle: "medium",
                timeStyle: "short",
              });
          return (
            <button
              key={index}
              ref={(el) => {
                items.current[index] = el;
              }}
              aria-label={`[${index + 1}] ${result.subject || "(no subject)"} · ${source}`}
              className={`block w-full rounded-r-md border-l-2 p-2 text-left text-xs hover:bg-elevated ${cited.includes(index) ? "border-accent" : "border-border-subtle"}`}
              onClick={() => onOpen(result)}
            >
              <span className="block break-words text-accent">
                [{index + 1}] {result.subject || "(no subject)"} · {source}
              </span>
              <span className="mt-1 block break-words text-[11px] text-content-muted">
                {result.from_name || result.from_email || "Unknown sender"} ·{" "}
                {stamp}
              </span>
              {text && (
                <span
                  className={`mt-1 whitespace-pre-wrap break-words leading-relaxed text-content-secondary ${index === active ? "block" : "line-clamp-3"}`}
                >
                  {text}
                </span>
              )}
            </button>
          );
        })}
      </div>
      {answer.sources.length > 0 && (
        <p className="mt-2 text-[10px] text-content-muted">
          Select a citation to read the passage. Open a source to verify it.
        </p>
      )}
    </>
  );
}
