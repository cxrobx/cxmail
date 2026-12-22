import { api } from "@/lib/tauri";
import { useUIStore } from "@/stores/uiStore";
import type { FetchOutcome } from "@/types/email";

/** What a link was looking for: `fetch_missing_mail`'s arguments. */
export type MissingMail =
  | { draftId: string }
  | { messageId: string; account?: string; folder?: string };

export type Fetched<T> = { value: T } | { value: null; outcome: FetchOutcome | null };

/**
 * Look something up here; on a miss, sync the folders that could hold it and
 * look once more. The background sync is up to 5 minutes behind, which is how a
 * draft saved on one Mac used to be "not on this Mac yet" on the other.
 *
 * `noun` names it in the toast that stays up while the sync runs. The Rust
 * side (`fetch_missing.rs`) picks the accounts, shares syncs already running
 * and gives up after 25 seconds.
 */
export async function lookUpOrFetch<T>(
  lookUp: () => Promise<T | null>,
  missing: MissingMail | null,
  noun: "draft" | "email",
): Promise<Fetched<T>> {
  const here = await lookUp();
  if (here !== null) return { value: here };
  if (!missing) return { value: null, outcome: null };

  const { addToast, removeToast } = useUIStore.getState();
  const toast = addToast({ message: `Fetching ${noun}…`, type: "info", duration: null });
  let outcome: FetchOutcome | null = null;
  try {
    outcome = await api.messages.fetchMissing(missing);
  } catch (e) {
    console.error(`fetching a missing ${noun} failed`, e);
  } finally {
    removeToast(toast);
  }
  // Look even after a miss or a timeout: a sync still running may have landed it.
  const now = await lookUp();
  return now !== null ? { value: now } : { value: null, outcome };
}

/** Why the thing still isn't here, in one line a person can act on. */
export function notFoundMessage(noun: "draft" | "email", outcome: FetchOutcome | null): string {
  if (!outcome || outcome.total === 0) return `Couldn't find that ${noun} on this Mac`;
  const { unreachable } = outcome;
  if (unreachable.length > 0) {
    const who = unreachable.length === 1 ? unreachable[0] : `${unreachable.length} accounts`;
    return `Couldn't find that ${noun}. ${who} couldn't be reached.`;
  }
  if (outcome.timed_out) return `Still fetching mail. Try that ${noun} link again in a moment.`;
  return outcome.total === 1
    ? `Couldn't find that ${noun}. Its account is up to date, so it may have been moved or deleted.`
    : `Couldn't find that ${noun} in any of your ${outcome.total} accounts. It may have been moved or deleted.`;
}
