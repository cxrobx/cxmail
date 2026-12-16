import { isPlausibleAddress } from "./draftValidation";
import type { EmailAddress } from "@/types/email";

/** Parse the editable part of a recipient field as a unit. If any part is
 * incomplete, keep the input intact instead of silently accepting a subset.
 * Supports bare addresses and pasted display names, including quoted commas. */
export function parseRecipientInput(input: string): EmailAddress[] | null {
  if (!input.trim()) return [];
  if (/[\r\n\0]/.test(input)) return null;
  const result: EmailAddress[] = [];
  let start = 0;
  let quoted = false;
  for (let i = 0; i <= input.length; i++) {
    const char = input[i];
    if (quoted && char === "\\") {
      i++;
      continue;
    }
    if (char === '"') quoted = !quoted;
    if (i !== input.length && (quoted || (char !== "," && char !== ";")))
      continue;
    const part = input.slice(start, i).trim();
    start = i + 1;
    if (!part) continue;
    const named = part.match(/^([^<>]*)<([^<>]+)>$/);
    const email = (named?.[2] ?? part).trim();
    if (!isPlausibleAddress(email) || /[<>"\\]/.test(email)) return null;
    const label = named?.[1].trim() ?? "";
    // An unseparated second address is never a display name.
    if (label.includes("@") && !/^".*"$/.test(label)) return null;
    const name = label.replace(/^"(.*)"$/, "$1").replace(/\\(["\\])/g, "$1");
    result.push({ name: name || null, email });
  }
  return !quoted && result.length ? result : null;
}
