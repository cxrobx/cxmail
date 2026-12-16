import { groupInboxIds } from "@/lib/searchScope";
import { useAccountStore } from "@/stores/accountStore";
import { groupMessagesByDate } from "@/lib/dateGroups";
import { useLayoutEffect } from "react";
import { create } from "zustand";
import { messageSelectionKey, useMailStore } from "@/stores/mailStore";
import type { MessageSummary } from "@/types/email";

export type VisibleRow = Pick<
  MessageSummary,
  "account_id" | "folder_name" | "uid"
> &
  Partial<
    Pick<
      MessageSummary,
      | "is_read"
      | "is_pinned"
      | "is_flagged"
      | "thread_root_id"
      | "thread_count"
      | "thread_has_unread"
      | "thread_draft_count"
    >
  >;

// A virtual mailbox owns its ordering. Publishing only while mounted keeps it
// out of the folder cache and avoids replacing a real inbox on navigation.
const useVirtualList = create<{ rows: readonly VisibleRow[] }>(() => ({
  rows: [],
}));

export function useVisibleRows(rows: readonly VisibleRow[]) {
  useLayoutEffect(() => {
    useVirtualList.setState({ rows });
    return () => {
      if (useVirtualList.getState().rows === rows)
        useVirtualList.setState({ rows: [] });
    };
  }, [rows]);
}

export function useVirtualRow(
  account: string | null,
  folder: string | null,
  uid: number | null,
) {
  return useVirtualList((s) =>
    s.rows.find(
      (row) =>
        row.uid === uid &&
        row.account_id === account &&
        row.folder_name === folder,
    ),
  );
}

type Mail = ReturnType<typeof useMailStore.getState>;
export function inVisibleList<T extends VisibleRow>(
  rows: T[],
  state: Pick<
    Mail,
    "pendingMessageActionKeys" | "selectedFolder" | "selectedAccountId"
  >,
  unread = false,
): T[] {
  if (!unread && !state.pendingMessageActionKeys.size) return rows;
  return rows.filter(
    (row) =>
      (!unread || !row.is_read || row.thread_has_unread) &&
      !state.pendingMessageActionKeys.has(
        messageSelectionKey(
          row.account_id ?? state.selectedAccountId,
          row.uid,
          row.folder_name ?? state.selectedFolder,
        ),
      ),
  );
}

export function navigableRows(state: Mail): readonly VisibleRow[] {
  if (state.searchQuery) return inVisibleList(state.searchResults, state);
  if (state.specialView)
    return inVisibleList([...useVirtualList.getState().rows], state);
  const ids = state.selectedAccountGroup
    ? groupInboxIds(
        useAccountStore.getState().accounts,
        state.selectedAccountGroup,
      )
    : null;
  const rows = ids
    ? state.messages.filter(
        (row) => row.account_id && ids.includes(row.account_id),
      )
    : state.messages;
  return groupMessagesByDate(
    inVisibleList(rows, state, state.filterUnread),
  ).flatMap((item) => (item.type === "message" ? [item.message] : []));
}
