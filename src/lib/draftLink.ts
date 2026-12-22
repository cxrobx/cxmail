import { api } from "@/lib/tauri";
import { openDraftForEdit } from "@/lib/draftCompose";
import { lookUpOrFetch, notFoundMessage } from "@/lib/fetchMissing";

/**
 * What a `cxmail://draft/…` link names. Two forms:
 *
 *  - `cxmail://draft/<draft_id>` — the stable id (survives every re-save, and
 *    means the same draft on every Mac, whose account ids differ).
 *  - `cxmail://draft/<account_id>/<uid>` — one revision, for a draft with no
 *    CXMail identity.
 *
 * Agents hand these out (the MCP's compose_draft / edit_draft / open_draft
 * results); the MCP's own `open_draft` normally goes over the socket bridge
 * instead and only falls back to the link when the app isn't running.
 */
export type DraftLink = { draftId: string } | { accountId: string; uid: number };

const DRAFT_LINK = /^cxmail:\/\/draft\/([^/?#]+)(?:\/(\d+))?\/?(?:[?#].*)?$/i;

export function parseDraftLink(url: string): DraftLink | null {
  const m = DRAFT_LINK.exec(url.trim());
  if (!m) return null;
  let first: string;
  try {
    first = decodeURIComponent(m[1]);
  } catch {
    return null;
  }
  if (!first || first.length > 128) return null;
  if (m[2] === undefined) return { draftId: first };
  const uid = Number(m[2]);
  if (!Number.isSafeInteger(uid) || uid <= 0 || uid > 0xffffffff) return null;
  return { accountId: first, uid };
}

/**
 * Open a draft link's compose window. A draft this Mac doesn't know yet is
 * fetched first (every account's Drafts folder: the link names no account).
 * Resolves to null once the window is open, or to the line saying why it isn't.
 */
export async function openDraftLink(link: DraftLink): Promise<string | null> {
  const got = await lookUpOrFetch(
    () => api.compose.resolveDraftLink("draftId" in link ? { draftId: link.draftId } : link),
    "draftId" in link ? { draftId: link.draftId } : null,
    "draft",
  );
  if (got.value === null) return notFoundMessage("draft", got.outcome);
  const { account_id, folder, uid } = got.value;
  const opened = await openDraftForEdit(account_id, folder, uid);
  return opened ? null : "Couldn't open that draft";
}
