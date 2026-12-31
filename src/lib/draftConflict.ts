/**
 * The newer revision named in a `Draft conflict:` error (`… (now UID N) …`), or null. Both
 * `edit_draft` conflict errors use this wording.
 */
export function draftConflictTarget(error: unknown): number | null {
  const text = typeof error === "string" ? error : error instanceof Error ? error.message : String(error ?? "");
  if (!text.includes("Draft conflict:")) return null;
  const m = /\(now UID (\d+)\)/.exec(text);
  if (!m) return null;
  const uid = Number(m[1]);
  return Number.isSafeInteger(uid) && uid > 0 ? uid : null;
}
