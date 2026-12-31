import { useUIStore } from "@/stores/uiStore";
import { plainBodyToComposeHtml } from "@/lib/mailto";
import type { MessageDetail, OutgoingAttachment } from "@/types/email";
import { api } from "@/lib/tauri";
import { messageKey } from "@/lib/folderRuns";
import { draftWindowKey, useWindowStore } from "@/stores/windowStore";

/**
 * Single builder for reopening a draft, because two copies each forgot fields (gotcha #39).
 * A draft's MIME is REBUILT from these props on every save and send; anything not passed is
 * deleted from the draft.
 */
export function buildDraftComposeProps(
  detail: MessageDetail,
  accountId: string,
  folder: string,
  uid: number,
  defaultAttachments: OutgoingAttachment[],
): Record<string, unknown> {
  return {
    mode: "new",
    accountId,
    // ALL To recipients, not just the first — taking to_list[0] silently
    // dropped every other recipient when reopening a multi-recipient draft.
    defaultTo: detail.to_list.map((a) => a.email),
    defaultCc: detail.cc_list.map((a) => a.email),
    // Bcc round-trips on draft reopen (gotcha #25 sibling fix) — without it,
    // re-saving the draft rebuilds the MIME and drops the Bcc.
    defaultBcc: detail.bcc_list.map((a) => a.email),
    defaultSubject: detail.subject || "",
    defaultBody: detail.sanitized_html || (detail.plain_text ? plainBodyToComposeHtml(detail.plain_text) : ""),
    // The draft's OWN threading headers, verbatim, NOT recomputed from a parent this code doesn't
    // have.
    inReplyTo: detail.in_reply_to || undefined,
    referencesHeader: detail.references || undefined,
    draftContext: { accountId, folder, uid },
    defaultAttachments,
    // The draft's own From, so an alias draft reopens from the alias and the next save doesn't
    // rewrite it. `resolveFrom` ignores addresses the account can't send as.
    fromAddress: detail.from_email || undefined,
    // Distinguish drafts CXMail itself saved (possibly with no signature) from
    // foreign drafts (e.g. Gmail-authored) so reopening never re-injects a
    // signature the user or MCP intentionally omitted.
    isCxMailDraft: Boolean(detail.message_id?.toLowerCase().includes("@cxmail.app")),
  };
}

/** Draft opens in flight, by window key — see `openDraftForEdit`. */
const opening = new Map<string, Promise<string | null>>();

/**
 * Opens a draft for editing; resolves to the window id, or null if it couldn't load. Idempotent
 * because the open is slow and users click again:
 * focus an open window, join a pending open, and the store refuses a second window for the draft
 * key.
 * One function so no caller skips the guard.
 */
export function openDraftForEdit(accountId: string, folder: string, uid: number): Promise<string | null> {
  const key = draftWindowKey(accountId, folder, uid);
  const already = useWindowStore.getState().focusWindowByKey(key);
  if (already) return Promise.resolve(already);
  const pending = opening.get(key);
  if (pending) return pending;

  const picked = messageKey(accountId, folder, uid);
  const task = (async (): Promise<string | null> => {
    try {
      const detail = await api.messages.fetchBody(accountId, folder, uid);
      // Reload real attachments, since the draft MIME has only metadata and without bytes a
      // re-save drops the files (gotcha #25). Skip IMAP if only inline images.
      const defaultAttachments = await draftFiles(detail, accountId, folder, uid);
      // The text may be one draft's and the files another's.
      if (messageKey(accountId, folder, uid) !== picked) throw new Error("The folder started over while the draft was loading.");
      return useWindowStore.getState().openWindow({
        type: "compose",
        title: detail.subject || "Draft",
        props: buildDraftComposeProps(detail, accountId, folder, uid, defaultAttachments),
        key,
      });
    } catch (e) {
      // "The draft wouldn't open" is a bug report with no detail unless this
      // reaches CXMail.log — the console is invisible in release builds.
      useUIStore.getState().addToast({type:"error",message:"Couldn’t open the full draft and its files. The saved draft is unchanged."});
      console.error("Failed to open draft for editing:", e);
      void api.system.logClientError("draft-open", `${folder}/${uid}: ${String(e)}`);
      return null;
    } finally {
      opening.delete(key);
    }
  })();
  opening.set(key, task);
  return task;
}

export async function draftFiles(detail: MessageDetail, accountId: string, folder: string, uid: number) {
  // Same rule as the attachment list. An image without a content_id is a file, even
  // on a row stored when every image was marked inline.
  const count = detail.attachments?.filter(a => !(a.is_inline && a.content_id)).length ?? 0;
  if (!count) return [];
  const files = await api.compose.fetchOutgoingAttachments(accountId,folder,uid);
  if (files.length < count) throw new Error("Some draft attachments are unavailable.");
  return files;
}
