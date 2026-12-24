import { Pin as PinIcon, Search, X } from "lucide-react";
import { useMailStore } from "@/stores/mailStore";
import { useAccountStore } from "@/stores/accountStore";
import { mailViews } from "@/lib/mailViews";
import {
  accountsPin,
  folderPin,
  groupPin,
  openPin,
  pinKey,
  searchPin,
  useMailPreferences,
  viewPin,
  type Pin,
} from "@/stores/mailPreferences";

/** The pin for whatever the list is showing, so its row can be highlighted. */
function useCurrentPin(): Pin | null {
  const state = useMailStore();
  const accounts = useAccountStore((s) => s.accounts);
  if (state.searchQuery) return searchPin(state.searchQuery, state);
  const view = mailViews.find((v) => v.view === state.specialView);
  if (view) return viewPin(view);
  const group = state.inboxGroups.find((g) => g.id === state.selectedGroupId);
  if (group) return groupPin(group);
  if (state.selectedAccountGroup) return accountsPin(state.selectedAccountGroup);
  const account = accounts.find((a) => a.id === state.selectedAccountId);
  if (!state.isUnifiedInbox && account && state.selectedFolder)
    return folderPin(account, { name: state.selectedFolder, display_name: null });
  return null;
}

/** Views the user pinned. Nothing shows until there is one: pinning starts from
 *  a row's right-click menu (`PinMenu`) or the search box, never from here. */
export default function PinnedViews() {
  const { pins, toggle } = useMailPreferences();
  const current = useCurrentPin();
  const key = current && pinKey(current);
  if (!pins.length) return null;
  return (
    <div className="max-h-56 shrink-0 overflow-auto px-2 pb-2">
      <div className="px-2 pt-2 pb-1 text-[10px] font-semibold uppercase tracking-wider text-content-muted">
        Pinned
      </div>
      {pins.map((pin) => {
        const selected = key === pinKey(pin);
        const Icon = pin.kind === "search" ? Search : PinIcon;
        return (
          <div
            key={pinKey(pin)}
            className={`group flex items-center rounded-md transition-colors ${selected ? "bg-accent/15 text-accent" : "text-content-secondary hover:bg-surface"}`}
          >
            <button
              className="sidebar-item flex min-w-0 flex-1 items-center gap-2 px-2 py-1.5 text-left text-sm"
              title={pin.label}
              onClick={() => openPin(pin)}
            >
              <Icon className="h-4 w-4 shrink-0" />
              <span className="truncate">{pin.label}</span>
            </button>
            <button
              className="mr-1 rounded p-1 text-content-muted opacity-0 hover:text-content focus-visible:opacity-100 group-hover:opacity-100"
              onClick={() => toggle(pin)}
              aria-label={"Unpin " + pin.label}
              title="Unpin"
            >
              <X className="h-3 w-3" />
            </button>
          </div>
        );
      })}
    </div>
  );
}
