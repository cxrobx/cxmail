import { create } from "zustand";
import { persist } from "zustand/middleware";
import { useMailStore } from "./mailStore";
import { useAccountStore } from "./accountStore";
import { useUIStore } from "./uiStore";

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
