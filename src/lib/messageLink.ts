import { api } from "@/lib/tauri";
import { useMailStore } from "@/stores/mailStore";

/**
 * What a `cxmail://message/…` or `cxmail://thread/…` link names:
 *
 *   cxmail://message/<Message-ID>?account=<address>&folder=<name>&uid=<n>
 *
 * The MCP's read_email / read_thread / search_emails results carry these so an
 * agent citing an email can hand the user one click to it. The Message-ID
 * (unbracketed, percent-encoded) is the key: it survives a UID change, a move
 * and a different Mac. The query parameters are hints that pick the copy the
 * agent read; none of them is required. A thread link opens the newest message
 * of the conversation; the reading pane shows the rest.
 *
 * Resolved by the `resolve_message_id_link` command against this Mac's DB.
 * Not to be confused with `cxmail://message/<row id>/<sha256>` (Needs You's
 * single-Mac link, resolved by `resolve_message_link`); AppLayout checks that
 * exact form first, and `parseMessageLink` rejects it (no "@", two segments).
 */
export type MessageLink = {
  kind: "message" | "thread";
  messageId: string;
  account?: string;
  folder?: string;
  uid?: number;
};

const MESSAGE_LINK = /^cxmail:\/\/(message|thread)\/([^/?#]+)\/?(?:\?([^#]*))?(?:#.*)?$/i;

export function isMessageLinkUrl(url: string): boolean {
  return /^cxmail:\/\/(message|thread)\//i.test(url.trim());
}

export function parseMessageLink(url: string): MessageLink | null {
  const m = MESSAGE_LINK.exec(url.trim());
  if (!m) return null;
  let messageId: string;
  try {
    messageId = decodeURIComponent(m[2]);
  } catch {
    return null;
  }
  // RFC 5322 caps a header line at 998 bytes; a Message-ID has an "@".
  if (!messageId || messageId.length > 998 || !messageId.includes("@")) return null;
  const link: MessageLink = { kind: m[1].toLowerCase() as MessageLink["kind"], messageId };
  let query: URLSearchParams;
  try {
    // URLSearchParams reads "+" as a space; the MCP never emits a bare "+".
    query = new URLSearchParams(m[3] ?? "");
  } catch {
    return link;
  }
  const account = query.get("account")?.trim();
  if (account && account.length <= 320) link.account = account;
  const folder = query.get("folder");
  if (folder && folder.length <= 512) link.folder = folder;
  const uid = Number(query.get("uid"));
  if (query.has("uid") && Number.isSafeInteger(uid) && uid > 0 && uid <= 0xffffffff) link.uid = uid;
  return link;
}

/** Attempts × interval for a message that has not synced into this Mac's DB yet. */
const ATTEMPTS = 3;
const RETRY_MS = 750;

/** Put a message in the reading pane: its folder in the list, it selected. */
export function showMessage(accountId: string, folder: string, uid: number): void {
  const mail = useMailStore.getState();
  mail.setSelectedFolder(folder, accountId);
  mail.setSelectedMessage(uid, accountId, folder);
}

/**
 * Resolve a message link against this Mac's DB and show it. Resolves true
 * when it was shown, false when the message isn't known here.
 */
export async function openMessageLink(link: MessageLink): Promise<boolean> {
  for (let attempt = 0; attempt < ATTEMPTS; attempt++) {
    if (attempt > 0) await new Promise((r) => setTimeout(r, RETRY_MS));
    const loc = await api.messages.resolveMessageIdLink(link);
    if (loc) {
      showMessage(loc.account_id, loc.folder, loc.uid);
      return true;
    }
  }
  return false;
}
