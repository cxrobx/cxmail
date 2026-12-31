import type { Account } from "@/types/email";

/** An empty group must stay empty. Only direct selection includes hidden mail. */
export function groupInboxIds(accounts: Account[], name: string) {
  return accounts
    .filter((a) => a.group_name === name && !a.hidden_from_aggregates)
    .map((a) => a.id);
}

/** The slice of mail-store state that decides what a search is scoped to. */
export interface SearchScopeView {
  isUnifiedInbox: boolean;
  specialView: string | null;
  selectedGroupId: number | null;
  selectedAccountId: string | null;
  selectedAccountGroup: string | null;
}

/**
 * A selected folder gives its members minus hidden ones; if all are hidden return `[]`, never
 * `undefined` (`[]` is "nothing", `undefined` is "every visible account").
 * A hidden account on screen (gotcha #53) returns `[thatAccount]`, the only way its mail is
 * searchable.
 * Otherwise `undefined`.
 */
export function searchScopeIds(
  accounts: Account[],
  view: SearchScopeView,
): string[] | undefined {
  if (view.selectedAccountGroup) {
    return groupInboxIds(accounts, view.selectedAccountGroup);
  }
  const isAccountScoped =
    !view.isUnifiedInbox &&
    view.specialView === null &&
    view.selectedGroupId === null;
  if (isAccountScoped && view.selectedAccountId) {
    const account = accounts.find((a) => a.id === view.selectedAccountId);
    if (account?.hidden_from_aggregates) return [account.id];
  }
  return undefined;
}
