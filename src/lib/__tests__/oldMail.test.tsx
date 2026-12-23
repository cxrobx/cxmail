import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, expect, it } from "vitest";
import FolderTree from "@/components/mail/FolderTree";
import { queueMessageAction } from "@/lib/messageActions";
import { useMailStore } from "@/stores/mailStore";
import { useUIStore } from "@/stores/uiStore";
import type { Folder } from "@/types/email";

const folder = (id: number, name: string, folder_type: string, display_name: string | null = null): Folder => ({
  id, account_id: "a", name, display_name, folder_type, delimiter: "/", total_count: 0, unread_count: 0,
  uidvalidity: null, uidnext: null,
}) as Folder;

const folders = [
  folder(1, "CXMail old mail 1", "old", "Old Inbox"),
  folder(2, "INBOX", "inbox"),
  folder(3, "Projects", "other"),
  folder(4, "[Gmail]/Trash", "trash"),
];

beforeEach(() => {
  useMailStore.setState({ foldersByAccount: { a: folders }, pendingMessageActionKeys: new Set() });
  useUIStore.setState({ toasts: [] });
});

it("lists old mail by its own name, after the account's folders", () => {
  render(<FolderTree folders={folders} accountId="a" />);
  const shown = screen.getAllByRole("button").map((b) => b.textContent).filter(Boolean);
  expect(shown).toEqual(["Inbox", "Trash", "Old Inbox", "Projects", "New folder"]);
});

it("offers no rename or delete for a folder that is on no server", () => {
  render(<FolderTree folders={folders} accountId="a" />);
  fireEvent.contextMenu(screen.getByText("Old Inbox"));
  expect(screen.queryByText("Rename")).toBeNull();
  fireEvent.contextMenu(screen.getByText("Projects"));
  expect(screen.getByText("Rename")).toBeTruthy();
});

it.each(["archive", "trash", "inbox"] as const)("says at once that old mail can't go to %s", (action) => {
  queueMessageAction({ accountId: "a", folder: "CXMail old mail 1" }, [{ uid: 7 } as never], action);
  expect(useMailStore.getState().pendingMessageActionKeys.size).toBe(0);
  expect(useUIStore.getState().toasts.map((t) => t.message).join()).toContain("only on this Mac");
});
