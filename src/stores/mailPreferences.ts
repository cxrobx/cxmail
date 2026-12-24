import { create } from "zustand";
import { persist } from "zustand/middleware";
import { useMailStore } from "./mailStore";
import { useAccountStore } from "./accountStore";
import { useUIStore } from "./uiStore";
import { getFolderDisplayName } from "@/lib/folderNames";
import type { Account, Folder } from "@/types/email";

type Mail = ReturnType<typeof useMailStore.getState>;
type Target =
  | { kind: "folder"; account: string; folder: string }
  | { kind: "group"; group: number }
  | { kind: "accounts"; name: string }
  | { kind: "view"; view: NonNullable<Mail["specialView"]> }
  | {
      kind: "search";
      query: string;
      accounts: string[] | null;
      group: string | null;
    };
export type Pin = Target & { label: string };
export const pinKey = ({ label: _, ...target }: Pin) => JSON.stringify(target);

// Build pins only here: `pinKey` reads the fields in the order they are written,
// so a pin with its fields swapped would not match the one already saved.
export const folderPin = (
  account: Pick<Account, "id" | "display_name" | "email">,
  folder: Pick<Folder, "name" | "display_name">,
): Pin => {
  const name = account.display_name || account.email;
  return {
    kind: "folder",
    folder: folder.name,
    account: account.id,
    label:
      folder.name === "INBOX"
        ? name
        : `${name} · ${getFolderDisplayName(folder)}`,
  };
};
export const groupPin = (group: { id: number; name: string }): Pin => ({
  kind: "group",
  group: group.id,
  label: group.name,
});
export const accountsPin = (name: string): Pin => ({
  kind: "accounts",
  name,
  label: name,
});
export const viewPin = (view: {
  view: NonNullable<Mail["specialView"]>;
  label: string;
}): Pin => ({ kind: "view", view: view.view, label: view.label });
export const searchPin = (
  query: string,
  state: Pick<Mail, "searchScopeIds" | "selectedAccountGroup">,
): Pin => {
  const ids = state.searchScopeIds ? [...state.searchScopeIds].sort() : null;
  return {
    kind: "search",
    query,
    accounts: ids,
    group: ids && ids.length > 1 ? state.selectedAccountGroup : null,
    label: query,
  };
};

interface Preferences {
  inboxTabs: "groups" | "accounts";
  start: "inbox" | "needs_you";
  reader: "contextual" | "expanded";
  pins: Pin[];
  toggle: (pin: Pin) => void;
  pending: Extract<Pin, { kind: "search" }> | null;
}

export const useMailPreferences = create<Preferences>()(
  persist(
    (set) => ({
      inboxTabs: "groups",
      start: "inbox",
      reader: "contextual",
      pins: [],
      pending: null,
      toggle: (pin) =>
        set((s) => ({
          pins: s.pins.some((p) => pinKey(p) === pinKey(pin))
            ? s.pins.filter((p) => pinKey(p) !== pinKey(pin))
            : [...s.pins, pin],
        })),
    }),
    {
      name: "cxmail-mail-preferences",
      partialize: ({ start, reader, pins, inboxTabs }) => ({ start, reader, pins, inboxTabs }),
    },
  ),
);

export function openPin(pin: Pin) {
  const store = useMailStore.getState();
  const accounts = useAccountStore.getState().accounts;
  const missing = () =>
    useUIStore
      .getState()
      .addToast({
        type: "error",
        message:
          "This pinned view’s account, group or folder changed. Pin it again to update the scope.",
      });
  switch (pin.kind) {
    case "folder":
      if (
        !accounts.some((a) => a.id === pin.account) ||
        !store.foldersByAccount[pin.account]?.some((f) => f.name === pin.folder)
      )
        return missing();
      store.clearSearch();
      store.setSelectedFolder(pin.folder, pin.account);
      break;
    case "view":
      store.setSpecialView(pin.view);
      break;
    case "group":
      if (!store.inboxGroups.some((g) => g.id === pin.group)) return missing();
      store.setSelectedGroup(pin.group);
      break;
    case "accounts":
      if (!accounts.some((a) => a.group_name === pin.name)) return missing();
      store.setAccountGroupInbox(pin.name);
      break;
    case "search": {
      const ids = pin.accounts;
      if (
        ids &&
        (!ids.length || !ids.every((id) => accounts.some((a) => a.id === id)))
      )
        return missing();
      if (pin.group) {
        const current = accounts
          .filter(
            (a) => !a.hidden_from_aggregates && a.group_name === pin.group,
          )
          .map((a) => a.id)
          .sort();
        if (JSON.stringify(current) !== JSON.stringify(ids)) return missing();
        store.setAccountGroupInbox(pin.group);
      } else {
        if (ids && ids.length !== 1) return missing();
        store.setUnifiedInbox();
      }
      useMailPreferences.setState({ pending: pin });
      break;
    }
  }
}
