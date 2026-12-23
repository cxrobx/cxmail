import { OLD_MAIL } from "@/lib/folderNames";
import { navigableRows } from "@/hooks/useVisibleRows";
import { api } from "@/lib/tauri";
import { messageSelectionKey, useMailStore } from "@/stores/mailStore";
import { useUIStore } from "@/stores/uiStore";
import { uidsForThreadAction } from "@/lib/threadActions";
import type { MessageSummary } from "@/types/email";

interface MessageLocation {
  accountId: string;
  folder: string;
}

export interface MessageActionContext extends MessageLocation {
  uid: number;
}

type MessageAction = "archive" | "trash" | "inbox";
const undoWindowMs = 5000;
const descriptions = {
  archive: { pending: "Archiving…", done: "Archived", failure: "archive" },
  trash: { pending: "Moving to Trash…", done: "Moved to Trash", failure: "move to Trash" },
  inbox: { pending: "Moving to Inbox…", done: "Moved to Inbox", failure: "move to Inbox" },
} as const;

/** Keep the original message in place until the Undo window expires. IMAP can
 * assign new UIDs on a move, so Undo cancels before the provider is contacted. */
export function queueMessageAction(
  { accountId, folder }: MessageLocation,
  targets: Pick<MessageSummary, "uid" | "thread_root_id" | "thread_count">[],
  action: MessageAction,
): void {
  const store = useMailStore.getState();
  const { addToast, removeToast } = useUIStore.getState();
  const folderType = store.foldersByAccount[accountId]?.find((entry) => entry.name === folder)?.folder_type;
  if (folderType === OLD_MAIL) {
    addToast({ message: "This is old mail that's only on this Mac, so it can't be moved", type: "info" });
    return;
  }
  if (folderType === action) {
    addToast({
      message: action === "archive" ? "Already archived" : `Already in ${action === "trash" ? "Trash" : "Inbox"}`,
      type: "info",
    });
    return;
  }
  const keyFor = (uid: number) => messageSelectionKey(accountId, uid, folder);
  const keys = new Set(targets.map(({ uid }) => keyFor(uid)));
  if (!keys.size || [...keys].some((key) => store.pendingMessageActionKeys.has(key))) return;
  store.setPendingMessageActions(keys, true);
  // Asked now, for the emails on screen. By the time the Undo is over the same
  // UIDs may be others.
  const choosing = api.messages.choose(accountId, folder, targets.map(({ uid }) => uid));
  choosing.catch(() => {}); // `apply` reports it, unless Undo comes first

  const currentAccount = store.selectedMessageAccountId ?? store.selectedAccountId;
  const currentFolder = store.selectedMessageFolder ?? store.selectedFolder ?? "INBOX";
  const list = navigableRows(store);
  if (store.selectedMessageUid !== null && currentAccount === accountId
      && currentFolder === folder && keys.has(keyFor(store.selectedMessageUid))) {
    const selectedIndex = list.findIndex((row) =>
      row.uid === store.selectedMessageUid &&
      (row.account_id ?? currentAccount) === accountId &&
      (row.folder_name ?? currentFolder) === folder);
    const canSelect = (row: typeof list[number]) =>
      !useMailStore.getState().pendingMessageActionKeys.has(
        messageSelectionKey(row.account_id ?? currentAccount, row.uid, row.folder_name ?? currentFolder),
      );
    const next = list.slice(selectedIndex + 1).find(canSelect)
      ?? list.slice(0, Math.max(selectedIndex, 0)).reverse().find(canSelect);
    store.setSelectedMessage(
      next?.uid ?? null,
      next?.account_id,
      next?.folder_name,
    );
  }

  const labels = descriptions[action];
  const toastId = addToast({
    message: labels.pending,
    type: "info",
    duration: null,
    action: {
      label: "Undo",
      onClick: () => {
        if (timer === null) return;
        clearTimeout(timer);
        timer = null;
        store.setPendingMessageActions(keys, false);
      },
    },
  });
  let timer: ReturnType<typeof setTimeout> | null = setTimeout(() => {
    timer = null;
    removeToast(toastId);
    void apply();
  }, undoWindowMs);

  async function apply() {
    try {
      const chosen = await choosing;
      const batches = await Promise.all(targets.map((target) =>
        // Gmail's All Mail can also contain Sent copies. Restore only the
        // selected messages to Inbox, while Archive and Trash retain thread behavior.
        action === "inbox" ? [target.uid] : uidsForThreadAction(target, accountId, folder),
      ));
      const uids = Array.from(new Set(batches.flat()));
      if (action === "archive") await api.messages.archive(accountId, folder, uids, chosen);
      else if (action === "trash") await api.messages.delete(accountId, folder, uids, chosen);
      else await api.messages.move(accountId, folder, uids, "INBOX", chosen);
      store.removeMessages(new Set(uids.map(keyFor)));
      addToast({ message: labels.done, type: "success" });
    } catch (error) {
      console.error(`Failed to ${labels.failure}:`, error);
      void api.system.logClientError("message-action", String(error));
      addToast({
        message: `Couldn’t ${labels.failure}. Refresh the folder to check before trying again.`,
        type: "error",
        action: {
          label: "Refresh",
          onClick: () => window.dispatchEvent(new Event("cxmail:refresh-messages")),
        },
      });
    } finally {
      store.setPendingMessageActions(keys, false);
    }
  }
}

function selectedTarget({ accountId, folder, uid }: MessageActionContext) {
  const store = useMailStore.getState();
  return store.messages.find((message) =>
    message.uid === uid &&
    (message.account_id ?? store.selectedAccountId) === accountId &&
    (message.folder_name ?? store.selectedFolder ?? "INBOX") === folder,
  ) ?? { uid, thread_root_id: null, thread_count: 0 };
}

export function archiveMessage(ctx: MessageActionContext): void {
  queueMessageAction(ctx, [selectedTarget(ctx)], "archive");
}

export function deleteMessage(ctx: MessageActionContext): void {
  queueMessageAction(ctx, [selectedTarget(ctx)], "trash");
}
