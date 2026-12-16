import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { ChevronDown, ChevronLeft, ChevronRight } from "lucide-react";
import { cn } from "@/lib/utils";
import { useAccountStore } from "@/stores/accountStore";
import { useMailPreferences } from "@/stores/mailPreferences";
import { useMailStore } from "@/stores/mailStore";
import type { Account } from "@/types/email";

// Trackpads scroll naturally. A mouse or keyboard must be able to reach the
// same tabs even in a 320px list, without a menu or a second line of labels.
export function TabStrip({
  label,
  active,
  children,
}: {
  label: string;
  active: string;
  children: ReactNode;
}) {
  const rail = useRef<HTMLDivElement>(null);
  const [edges, setEdges] = useState({ left: false, right: false });
  useLayoutEffect(() => {
    const node = rail.current!;
    const row = node.firstElementChild as HTMLElement;
    function update() {
      const left = node.scrollLeft > 1,
        right = node.scrollWidth - node.scrollLeft - node.clientWidth > 1;
      setEdges((old) =>
        old.left === left && old.right === right ? old : { left, right },
      );
    }
    function reveal() {
      const button = row.querySelector<HTMLElement>('[data-selected="true"]');
      if (button) {
        const box = node.getBoundingClientRect(),
          b = button.getBoundingClientRect();
        if (b.left < box.left) node.scrollLeft += b.left - box.left - 6;
        else if (b.right > box.right)
          node.scrollLeft += b.right - box.right + 6;
      }
      update();
    }
    reveal();
    node.addEventListener("scroll", update, { passive: true });
    const observer =
      typeof ResizeObserver === "undefined"
        ? null
        : new ResizeObserver((entries) => {
            // Revealing extra members should not scroll back to the selected
            // inbox at the far end of the strip.
            if (entries.some((entry) => entry.target === node.parentElement))
              reveal();
            else update();
          });
    observer?.observe(row);
    observer?.observe(node.parentElement!);
    return () => {
      node.removeEventListener("scroll", update);
      observer?.disconnect();
    };
  }, [active]);
  function move(direction: number) {
    const node = rail.current!;
    node.scrollLeft += direction * Math.max(100, node.clientWidth * 0.75);
  }
  const arrow =
    "shrink-0 rounded-md px-0.5 py-1.5 text-content-muted hover:bg-surface hover:text-content focus-visible:ring-1 focus-visible:ring-accent";
  return (
    <div
      className="flex min-w-0 flex-1 items-center"
      role="group"
      aria-label={label}
    >
      {edges.left && (
        <button
          className={arrow}
          aria-label={"Scroll " + label + " left"}
          onClick={() => move(-1)}
        >
          <ChevronLeft size={14} />
        </button>
      )}
      <div
        ref={rail}
        className="min-w-0 flex-1 overflow-x-auto overscroll-x-contain [scrollbar-width:none] [&::-webkit-scrollbar]:hidden"
        onKeyDown={(event) => {
          if (
            !["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key) ||
            event.altKey ||
            event.metaKey ||
            event.ctrlKey
          )
            return;
          const buttons = Array.from(
            event.currentTarget.querySelectorAll("button"),
          );
          const i = buttons.indexOf(event.target as HTMLButtonElement);
          if (i < 0) return;
          const next =
            event.key === "Home"
              ? 0
              : event.key === "End"
                ? buttons.length - 1
                : i + (event.key === "ArrowRight" ? 1 : -1);
          event.preventDefault();
          buttons[next]?.focus();
        }}
      >
        <div className="flex w-max items-center gap-0.5">{children}</div>
      </div>
      {edges.right && (
        <button
          className={arrow}
          aria-label={"Scroll " + label + " right"}
          onClick={() => move(1)}
        >
          <ChevronRight size={14} />
        </button>
      )}
    </div>
  );
}

function shortName(a: Account) {
  const name = a.display_name?.trim();
  return name && name !== a.email ? name : a.email.split("@")[1] || a.email;
}

type Entry =
  | { kind: "group"; name: string; members: Account[] }
  | { kind: "account"; account: Account };

// Match Duo order. A folder appears at the position of its first member.
// Keep individual access to accounts excluded from aggregate mail.
export function inboxEntries(accounts: Account[], grouped: boolean) {
  const entries: Entry[] = [];
  const groups = new Map<string, Account[]>();
  for (const account of accounts) {
    const name = account.group_name;
    if (!grouped || !name?.trim()) {
      entries.push({ kind: "account", account });
      continue;
    }
    let members = groups.get(name);
    if (!members) {
      members = [];
      groups.set(name, members);
      entries.push({ kind: "group", name, members });
    }
    members.push(account);
  }
  return entries;
}

export default function InboxTabs() {
  const accounts = useAccountStore((s) => s.accounts);
  const mode = useMailPreferences((s) => s.inboxTabs);
  const group = useMailStore((s) => s.selectedAccountGroup);
  const account = useMailStore((s) => s.selectedAccountId);
  const unified = useMailStore((s) => s.isUnifiedInbox);
  const [opened, setOpened] = useState<Set<string>>(() => new Set());
  if (!accounts.length) return null;
  const current = group
    ? "group:" + group
    : unified
      ? "all"
      : "account:" + account;
  const entries = inboxEntries(accounts, mode === "groups");
  // A group selected in the sidebar stays identifiable in individual mode.
  if (group && !entries.some((e) => e.kind === "group" && e.name === group)) {
    entries.unshift({ kind: "group", name: group, members: [] });
  }
  const names = new Map<string, number>();
  for (const name of [
    "All",
    ...accounts.map(shortName),
    ...entries.flatMap((e) => (e.kind === "group" ? [e.name] : [])),
  ]) {
    const key = name.toLowerCase();
    names.set(key, (names.get(key) ?? 0) + 1);
  }
  function tab(id: string, title: string, info: string, onSelect: () => void) {
    const selected = current === id;
    return (
      <button
        key={id}
        title={info}
        aria-pressed={selected}
        data-selected={selected}
        onClick={() => {
          if (!selected) onSelect();
        }}
        className={cn(
          "relative max-w-48 shrink-0 truncate rounded-md px-2.5 pb-2.5 pt-2 text-[13px] font-medium outline-none focus-visible:ring-1 focus-visible:ring-inset focus-visible:ring-accent",
          selected
            ? "font-semibold text-accent after:absolute after:inset-x-2.5 after:bottom-0.5 after:h-[2px] after:rounded-full after:bg-accent"
            : "text-content-secondary hover:bg-surface hover:text-content",
        )}
      >
        {title}
      </button>
    );
  }
  function single(a: Account) {
    const name = shortName(a);
    return tab(
      "account:" + a.id,
      (names.get(name.toLowerCase()) ?? 0) > 1 ? a.email : name,
      a.email +
        (a.hidden_from_aggregates
          ? " · Hidden from All Inboxes and groups"
          : ""),
      () => useMailStore.getState().setSelectedFolder("INBOX", a.id),
    );
  }
  return (
    <TabStrip label="Inbox accounts" active={current + ":" + mode}>
      {tab("all", "All", "All Inboxes", () =>
        useMailStore.getState().setUnifiedInbox(),
      )}
      {entries.map((entry) => {
        if (entry.kind === "account") return single(entry.account);
        const { name, members } = entry;
        const contains = !unified && members.some((a) => a.id === account);
        const expanded = contains || opened.has(name);
        const chooseGroup = () =>
          useMailStore.getState().setAccountGroupInbox(name);
        return (
          <div key={"group:" + name} className="flex items-center">
            {tab(
              "group:" + name,
              name,
              name + " · Combined inbox",
              chooseGroup,
            )}
            {!!members.length && (
              <button
                aria-label={(expanded ? "Hide " : "Show ") + name + " accounts"}
                aria-expanded={expanded}
                className="-ml-1.5 mr-1 rounded-md p-1 text-content-muted hover:bg-surface hover:text-content"
                onClick={() => {
                  if (expanded && contains) chooseGroup();
                  setOpened((prev) => {
                    const next = new Set(prev);
                    if (expanded) next.delete(name);
                    else next.add(name);
                    return next;
                  });
                }}
              >
                {expanded ? (
                  <ChevronDown size={13} />
                ) : (
                  <ChevronRight size={13} />
                )}
              </button>
            )}
            {expanded && members.map(single)}
          </div>
        );
      })}
    </TabStrip>
  );
}
