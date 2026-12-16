import { isDraftFolder } from "./draftFolder";
import { api } from "./tauri";
import { useMailStore } from "@/stores/mailStore";
import type { MessageSummary } from "@/types/email";

export type ThreadReview = { root: string; seen: string[] };
type Ref = {
  accountId: string;
  folder: string;
  uid: number;
  review?: ThreadReview;
};

const key = (folder: string, uid: number) => JSON.stringify([folder, uid]);

export function captureReview(
  ref: Ref,
  root: string,
  rows: MessageSummary[] | null,
): ThreadReview {
  return {
    root,
    seen: [
      key(ref.folder, ref.uid),
      ...(rows ?? []).map((row) => key(row.folder_name ?? ref.folder, row.uid)),
    ],
  };
}

/** A draft revision can arrive during this check. Only exchanged mail
 * changes what the person is responding to. Check the source account,
 * even if the user chose another From address in the meantime. */
export async function checkReview(ref: Ref) {
  if (!ref.review) return;
  const { root, seen } = ref.review;
  const rows = await api.messages.getThread(ref.accountId, root);
  const { foldersByAccount } = useMailStore.getState();
  const visible = rows.filter(
    (row) =>
      !isDraftFolder(
        foldersByAccount,
        ref.accountId,
        row.folder_name ?? ref.folder,
      ),
  );
  if (
    !visible.some(
      (row) =>
        row.uid === ref.uid && (row.folder_name ?? ref.folder) === ref.folder,
    ) ||
    visible.some(
      (row) => !seen.includes(key(row.folder_name ?? ref.folder, row.uid)),
    )
  ) {
    throw new Error(
      "The conversation changed. Review the latest messages before replying.",
    );
  }
}
