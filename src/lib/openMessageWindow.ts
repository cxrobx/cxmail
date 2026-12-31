import { emailWindowKey, useWindowStore } from "@/stores/windowStore";
import { useMailStore } from "@/stores/mailStore";
import { openDraftForEdit } from "@/lib/draftCompose";
import { isDraftFolder } from "@/lib/draftFolder";

/**
 * Opens a floating message window, or the composer for drafts (gotcha #61). Both branches are
 * idempotent (#55).
 */
export function openMessageWindow(
  accountId: string,
  folder: string,
  uid: number,
  subject: string | null | undefined,
): void {
  if (isDraftFolder(useMailStore.getState().foldersByAccount, accountId, folder)) {
    void openDraftForEdit(accountId, folder, uid);
    return;
  }
  useWindowStore.getState().openWindow({
    type: "email",
    title: subject || "(no subject)",
    props: { accountId, folder, uid },
    key: emailWindowKey(accountId, folder, uid),
  });
}
