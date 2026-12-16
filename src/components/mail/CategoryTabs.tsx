import { groupInboxIds } from "@/lib/searchScope";
import { useEffect, useMemo, useState } from "react";
import { Filter } from "lucide-react";
import { cn } from "@/lib/utils";
import { api } from "@/lib/tauri";
import { useMailStore } from "@/stores/mailStore";
import { useAccountStore } from "@/stores/accountStore";
import type { EmailCategory } from "@/types/email";
import RulesManager from "./RulesManager";
import InboxTabs, { TabStrip } from "./InboxTabs";

const filters: { id: EmailCategory | "unread" | null; label: string }[] = [
  { id: null, label: "All" },
  { id: "primary", label: "Primary" },
  { id: "unread", label: "Unread" },
  { id: "updates", label: "Updates" },
  { id: "social", label: "Social" },
  { id: "promotions", label: "Promotions" },
  { id: "junk", label: "Junk" },
];

export default function CategoryTabs({
  categories = true,
}: {
  categories?: boolean;
}) {
  const selectedCategory = useMailStore((s) => s.selectedCategory);
  const categoryCounts = useMailStore((s) => s.categoryCounts);
  const setSelectedCategory = useMailStore((s) => s.setSelectedCategory);
  const setCategoryCounts = useMailStore((s) => s.setCategoryCounts);
  const filterUnread = useMailStore((s) => s.filterUnread);
  const toggleFilterUnread = useMailStore((s) => s.toggleFilterUnread);
  const selectedAccountId = useMailStore((s) => s.selectedAccountId);
  const selectedAccountGroup = useMailStore((s) => s.selectedAccountGroup);
  const accounts = useAccountStore((s) => s.accounts);
  const [showRules, setShowRules] = useState(false);
  const groupIds = useMemo(
    () =>
      selectedAccountGroup
        ? groupInboxIds(accounts, selectedAccountGroup)
        : undefined,
    [accounts, selectedAccountGroup],
  );

  useEffect(() => {
    if (!categories) return;
    let current = true;
    setCategoryCounts({});
    if (groupIds?.length === 0) return;
    api.categories
      .getCounts(selectedAccountId, groupIds)
      .then((rows) => {
        if (current) setCategoryCounts(rows);
      })
      .catch(console.error);
    return () => {
      current = false;
    };
  }, [selectedAccountId, groupIds, setCategoryCounts, categories]);

  return (
    <div
      className={cn(
        "min-w-0 shrink-0",
        categories
          ? "mx-3 mb-2 rounded-2xl border border-border-subtle bg-base/80 px-1.5 pb-1.5 shadow-sm"
          : "border-b border-border-subtle px-2 py-1",
      )}
    >
      {categories && <InboxTabs />}
      <div className="flex min-w-0 items-center gap-1 pt-1">
        <TabStrip
          label="Mail filters"
          active={filterUnread ? "unread" : (selectedCategory ?? "all")}
        >
          {filters
            .filter((f) => categories || f.id === "unread")
            .map(({ id, label }) => {
              const unread = id === "unread";
              const selected = unread
                ? filterUnread
                : selectedCategory === id && (id !== null || !filterUnread);
              const count = id && !unread ? categoryCounts[id] : 0;
              return (
                <button
                  key={label}
                  data-selected={selected}
                  aria-pressed={selected}
                  title={count ? label + " · " + count + " unread" : label}
                  className={cn(
                    "shrink-0 rounded-full px-2.5 py-1 text-xs font-medium outline-none focus-visible:ring-1 focus-visible:ring-inset focus-visible:ring-accent",
                    selected
                      ? "bg-accent/15 font-semibold text-accent"
                      : "text-content-secondary hover:bg-surface hover:text-content",
                  )}
                  onClick={() => {
                    if (unread) {
                      toggleFilterUnread();
                      return;
                    }
                    if (id === null && filterUnread) toggleFilterUnread();
                    if (selectedCategory !== id) setSelectedCategory(id);
                  }}
                >
                  {label}
                </button>
              );
            })}
        </TabStrip>
        <button
          aria-label="Mail rules"
          title="Mail rules"
          onClick={() => setShowRules(true)}
          className="shrink-0 rounded-md p-1.5 text-content-secondary hover:bg-surface hover:text-content"
        >
          <Filter size={14} />
        </button>
      </div>
      {showRules && <RulesManager onClose={() => setShowRules(false)} />}
    </div>
  );
}
