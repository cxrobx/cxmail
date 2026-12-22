import { api } from "@/lib/tauri";
import { useMailStore } from "@/stores/mailStore";
import { useUIStore } from "@/stores/uiStore";
import { lookUpOrFetch, notFoundMessage } from "@/lib/fetchMissing";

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

/** Put a message in the reading pane: its folder in the list, it selected. */
export function showMessage(accountId: string, folder: string, uid: number): void {
  const mail = useMailStore.getState();
  mail.setSelectedFolder(folder, accountId);
  mail.setSelectedMessage(uid, accountId, folder);
}

/** What the reader is looking at, to tell whether they moved on meanwhile. */
function whereTheReaderIs(): string {
  const m = useMailStore.getState();
  return JSON.stringify([
    m.selectedAccountId, m.selectedAccountGroup, m.selectedFolder, m.specialView, m.searchQuery,
    m.selectedMessageUid, m.selectedMessageAccountId, m.selectedMessageFolder,
  ]);
}

let latestLink = 0;

/**
 * Show the message a link names. One this Mac doesn't have yet is fetched
 * first, which can take a while: if a newer link was clicked by then this one
 * gives way, and if the reader opened something else it is offered, not forced
 * on them. Resolves to null, or to the line saying why it couldn't be shown.
 */
export async function openMessageLink(link: MessageLink): Promise<string | null> {
  const { messageId, account, folder } = link;
  const turn = ++latestLink;
  const before = whereTheReaderIs();
  const got = await lookUpOrFetch(
    () => api.messages.resolveMessageIdLink(link),
    { messageId, account, folder },
    "email",
  );
  if (got.value === null) return notFoundMessage("email", got.outcome);
  const { account_id, folder: foundIn, uid } = got.value;
  const show = () => showMessage(account_id, foundIn, uid);
  if (turn === latestLink && whereTheReaderIs() === before) {
    show();
  } else {
    useUIStore.getState().addToast({
      message: "The email from that link is here now",
      type: "info",
      duration: 10_000,
      action: { label: "Open", onClick: show },
    });
  }
  return null;
}
