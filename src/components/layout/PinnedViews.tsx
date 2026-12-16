import { Pin as PinIcon, Search, X } from "lucide-react";
import { useMailStore } from "@/stores/mailStore";
import { useAccountStore } from "@/stores/accountStore";
import { mailViews } from "@/lib/mailViews";
import {
  openPin,
  pinKey,
  useMailPreferences,
  type Pin,
} from "@/stores/mailPreferences";

export default function PinnedViews() {
  const state = useMailStore();
  const { pins, toggle } = useMailPreferences();
  const accounts = useAccountStore((s) => s.accounts);
  const account = accounts.find((a) => a.id === state.selectedAccountId);
  const group = state.inboxGroups.find((g) => g.id === state.selectedGroupId);
  const view = mailViews.find((v) => v.view === state.specialView);
  let current: Pin | null = null;
  if (state.searchQuery) {
    const ids = state.searchScopeIds ? [...state.searchScopeIds].sort() : null;
    current = {
      kind: "search",
      query: state.searchQuery,
      accounts: ids,
      group: ids && ids.length > 1 ? state.selectedAccountGroup : null,
      label: state.searchQuery,
    };
  } else if (view && view.view !== "needs_you")
    current = { kind: "view", view: view.view, label: view.label };
  else if (group)
    current = { kind: "group", group: group.id, label: group.name };
  else if (state.selectedAccountGroup)
    current = {
      kind: "accounts",
      name: state.selectedAccountGroup,
      label: state.selectedAccountGroup,
    };
  else if (!state.isUnifiedInbox && account && state.selectedFolder)
    current = {
      kind: "folder",
      folder: state.selectedFolder,
      account: account.id,
      label:
        (account.display_name || account.email) + " · " + state.selectedFolder,
    };
  const key = current && pinKey(current);
  if (!current && !pins.length) return null;
  return (
    <div className="max-h-44 shrink-0 overflow-auto px-2 pb-2">
      {!!pins.length && (
        <div className="px-2 pt-2 pb-1 text-[10px] font-semibold uppercase tracking-widest text-content-muted">
          Pinned
        </div>
      )}
      {pins.map((pin) => (
        <div
          key={pinKey(pin)}
          className={`flex items-center rounded-md hover:bg-surface ${key === pinKey(pin) ? "text-accent" : "text-content-secondary"}`}
        >
          <button
            className="flex min-w-0 flex-1 items-center gap-2 px-2 py-1 text-left text-xs"
            title={pin.label}
            onClick={() => openPin(pin)}
          >
            {pin.kind === "search" ? (
              <Search className="h-3 w-3 shrink-0" />
            ) : (
              <PinIcon className="h-3 w-3 shrink-0" />
            )}
            <span className="truncate">{pin.label}</span>
          </button>
          <button
            className="rounded p-1 text-content-muted hover:text-content"
            onClick={() => toggle(pin)}
            aria-label={"Unpin " + pin.label}
          >
            <X className="h-3 w-3" />
          </button>
        </div>
      ))}
      {current && !pins.some((p) => pinKey(p) === key) && (
        <button
          onClick={() => toggle(current!)}
          className="flex items-center gap-2 rounded px-2 py-1 text-xs text-content-muted hover:text-accent"
        >
          <PinIcon className="h-3 w-3" />
          {current.kind === "search" ? "Save search" : "Pin current view"}
        </button>
      )}
    </div>
  );
}
