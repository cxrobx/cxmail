import { api } from "@/lib/tauri";
import type { MessageSummary } from "@/types/email";

/**
 * UIDs an action should affect: collapsed threads expand to members in the SAME folder
 * (`get_thread_uids_in_folder`). Sent copies are excluded on purpose, as Gmail does.
 * Falls back to `[message.uid]` if IPC fails.
 */
export async function uidsForThreadAction(
  message: Pick<MessageSummary, "uid" | "thread_root_id" | "thread_count"> &
    Partial<Pick<MessageSummary, "account_id" | "folder_name">>,
  fallbackAccountId: string,
  fallbackFolder: string,
): Promise<number[]> {
  if (!message.thread_root_id || message.thread_count <= 0) {
    return [message.uid];
  }
  const accountId = message.account_id ?? fallbackAccountId;
  const folder = message.folder_name ?? fallbackFolder;
  try {
    const uids = await api.messages.threadUidsInFolder(
      accountId,
      folder,
      message.thread_root_id,
    );
    return uids.length > 0 ? uids : [message.uid];
  } catch (e) {
    console.warn("threadUidsInFolder failed; falling back to single uid:", e);
    return [message.uid];
  }
}
