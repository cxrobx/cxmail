import { useEffect, useState } from "react";
import { api } from "@/lib/tauri";

type Address = { name: string | null; email: string };
const domain = (email: string) => email.toLowerCase().split("@")[1] ?? "";
const name = (r: Address) => r.name?.trim().replace(/\s+/g, " ").toLowerCase();

// A single insertion, deletion, substitution or adjacent transposition.
// No network lookups and no automatic corrections.
function similar(a: string, b: string) {
  if (
    a === b ||
    Math.abs(a.length - b.length) > 1 ||
    Math.min(a.length, b.length) < 6
  )
    return false;
  if (a.length > b.length) return similar(b, a);
  let i = 0;
  while (i < a.length && a[i] === b[i]) ++i;
  if (a.length < b.length) return a.slice(i) === b.slice(i + 1);
  return (
    a.slice(i + 1) === b.slice(i + 1) ||
    (a[i] === b[i + 1] &&
      a[i + 1] === b[i] &&
      a.slice(i + 2) === b.slice(i + 2))
  );
}

export function recipientHint(
  known: Address[],
  incoming: Address[],
  sender: string,
) {
  const sent = new Set(known.map((r) => r.email.toLowerCase()));
  const domains = new Set(known.map((r) => domain(r.email)).filter(Boolean));
  const fresh = new Set<string>();
  for (const r of incoming) {
    const d = domain(r.email);
    if (!d || sent.has(r.email.toLowerCase())) continue;
    if (!domains.has(d) && d !== domain(sender)) {
      const match = Array.from(domains).find((earlier) => similar(d, earlier));
      if (match)
        return {
          warning: true,
          text: `Check ${d} · You’ve written to ${match} before.`,
        };
      if (domains.size) fresh.add(d);
    }
    const display = name(r);
    if (display?.includes(" ") && known.some((peer) => name(peer) === display))
      return {
        warning: true,
        text: `Check ${r.email} · You’ve used another address for ${r.name}.`,
      };
  }
  if (fresh.size)
    return {
      warning: false,
      text: `Not in recent Sent mail · ${Array.from(fresh).slice(0, 2).join(", ")}${fresh.size > 2 ? " +" + (fresh.size - 2) : ""}`,
    };
  return null;
}

export default function RecipientHint({
  accountId,
  sender,
  to,
  cc,
  bcc,
}: {
  accountId: string;
  sender: string;
  to: Address[];
  cc: Address[];
  bcc: Address[];
}) {
  const [history, setHistory] = useState<Address[]>([]);
  useEffect(() => {
    let live = true;
    if (api.messages.recentCorrespondents)
      void api.messages
        .recentCorrespondents(accountId)
        .then((rows) => {
          if (live && Array.isArray(rows)) setHistory(rows);
        })
        .catch(() => {});
    return () => {
      live = false;
    };
  }, [accountId]);
  const hint = recipientHint(history, [...to, ...cc, ...bcc], sender);
  return hint ? (
    <p
      role="status"
      className={`pb-2 text-xs break-words ${hint.warning ? "text-warning" : "text-content-muted"}`}
    >
      {hint.text}
    </p>
  ) : null;
}
