import type { Folder } from "@/types/email";

/**
 * Is this the drafts folder, i.e. an UNSENT draft? One function so callers can't drift (gotcha
 * #36).
 * `folder_type` is authoritative; the name check covers the time before the folder list loads.
 * Unknown is false, matching `folders::is_draft_sql`: better to show a possible draft than hide a
 * real message.
 */
export function isDraftFolder(
  foldersByAccount: Record<string, Folder[]>,
  accountId: string | null | undefined,
  folderName: string | null | undefined,
): boolean {
  if (!accountId || !folderName) return false;
  const folders = foldersByAccount[accountId];
  if (folders?.some((f) => f.name === folderName && f.folder_type === "drafts")) return true;
  return folderName === "Drafts" || folderName === "[Gmail]/Drafts";
}
