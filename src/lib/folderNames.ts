import type { Folder } from "@/types/email";

/** `folder_type` of mail kept from a mailbox the server has replaced. It's on
 * this Mac only, so it can be read but not moved, renamed or synced (gotcha #75). */
export const OLD_MAIL = "old";

/** What to call a folder on screen. */
export function getFolderDisplayName(folder: Pick<Folder, "name" | "display_name">): string {
  if (folder.display_name) return folder.display_name;
  if (folder.name === "INBOX") return "Inbox";
  return folder.name.replace("[Gmail]/", "");
}
