import { act, fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import Sidebar from "@/components/layout/Sidebar";
import { api } from "@/lib/tauri";
import { useAccountStore } from "@/stores/accountStore";
import { useMailStore } from "@/stores/mailStore";
import type { Account, Folder } from "@/types/email";

vi.mock("@/components/mail/FolderTree", () => ({ default: () => <div>FolderTree</div> }));
vi.mock("@/components/mail/InboxGroupEditor", () => ({ default: () => <div>InboxGroupEditor</div> }));
vi.mock("@/lib/tauri", () => ({
  api: {
    accounts: {
      reorder: vi.fn(() => Promise.resolve()),
      setGroup: vi.fn(() => Promise.resolve()),
      rename: vi.fn(() => Promise.resolve()),
      setHiddenFromAggregates: vi.fn(() => Promise.resolve()),
      remove: vi.fn(() => Promise.resolve()),
      list: vi.fn(() => Promise.resolve([])),
    },
    system: { logClientError: vi.fn(() => Promise.resolve()) },
    schedule: { list: vi.fn(() => Promise.resolve([])) },
    needsYou: { list: vi.fn(() => Promise.resolve([])) },
    inboxGroups: { list: vi.fn(() => Promise.resolve([])) },
    folders: {
      list: vi.fn(() => Promise.resolve([])),
      sync: vi.fn(() => Promise.resolve([])),
    },
    // Opening the context menu fetches these for the account.
    ai: {
      getVoiceProfileStatus: vi.fn(() => Promise.resolve({ exists: false, sample_count: 0, generated_at: null })),
      getInsightStatus: vi.fn(() => Promise.resolve({ exists: false })),
      listArchetypes: vi.fn(() => Promise.resolve([])),
    },
  },
}));

function makeAccount(n: number, opts: { hidden?: boolean; group?: string | null } = {}): Account {
  return {
    id: `acc-${n}`,
    email: `person${n}@example.com`,
    display_name: `Account ${n}`,
    provider: "gmail",
    imap_host: "imap.gmail.com",
    imap_port: 993,
    smtp_host: "smtp.gmail.com",
    smtp_port: 587,
    imap_security: "implicit",
    smtp_security: "starttls",
    imap_username: null,
    smtp_username: null,
    color: null,
    is_active: true,
    sort_order: n - 1,
    group_name: opts.group ?? null,
    notify_enabled: true,
    track_opens_enabled: false,
    hidden_from_aggregates: opts.hidden ?? false,
    triage_enabled: false,
  campaign_sender: false,
  };
}

function inbox(accountId: string, unread: number): Folder {
  return {
    id: 1,
    account_id: accountId,
    name: "INBOX",
    display_name: null,
    folder_type: "inbox",
    delimiter: "/",
    total_count: unread,
    unread_count: unread,
    uidvalidity: null,
    uidnext: null,
  };
}

const row = (name: string) => screen.getByRole("button", { name: new RegExp(name) });

async function renderSidebar() {
  await act(async () => {
    render(<Sidebar />);
  });
}

// Sidebar reloads each account's folders on mount from `api.folders.list`, so
// the counts under test have to come from the mock, not from the store alone.
const FOLDERS: Record<string, Folder[]> = {
  "acc-1": [inbox("acc-1", 5)],
  "acc-2": [inbox("acc-2", 7)],
  "acc-3": [inbox("acc-3", 11)],
};

describe("Sidebar — removing an account", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(api.folders.list).mockImplementation((id: string) => Promise.resolve(FOLDERS[id] ?? []));
    useAccountStore.setState({
      accounts: [makeAccount(1), makeAccount(2), makeAccount(3)],
      isSetupComplete: true,
      showingAddAccount: false,
    });
    useMailStore.setState({
      selectedAccountId: null,
      isUnifiedInbox: true,
      selectedAccountGroup: null,
      specialView: null,
      selectedGroupId: null,
      selectedFolder: null,
      foldersByAccount: { ...FOLDERS },
      inboxGroups: [],
      isSyncing: false,
    });
  });

  it("asks for a second click before removing, then refreshes the account list", async () => {
    vi.mocked(api.accounts.list).mockResolvedValue([makeAccount(1), makeAccount(3)]);
    await renderSidebar();

    fireEvent.contextMenu(row("Account 2"));
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Remove account…" }));
    });
    // One click only arms it.
    expect(api.accounts.remove).not.toHaveBeenCalled();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Click again to remove" }));
    });
    expect(api.accounts.remove).toHaveBeenCalledWith("acc-2");
    expect(api.accounts.list).toHaveBeenCalled();
    expect(useAccountStore.getState().accounts.map((a) => a.id)).toEqual(["acc-1", "acc-3"]);
  });

  it("disarms when the menu is reopened on another account", async () => {
    await renderSidebar();
    fireEvent.contextMenu(row("Account 2"));
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Remove account…" }));
    });
    await act(async () => {
      fireEvent.click(document.body);
    });
    fireEvent.contextMenu(row("Account 3"));
    expect(screen.getByRole("button", { name: "Remove account…" })).toBeInTheDocument();
    expect(api.accounts.remove).not.toHaveBeenCalled();
  });
});
