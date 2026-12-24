import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import Sidebar from "@/components/layout/Sidebar";
import { useAccountStore } from "@/stores/accountStore";
import { useMailStore } from "@/stores/mailStore";
import { useUIStore } from "@/stores/uiStore";
import { useMailPreferences } from "@/stores/mailPreferences";
import { correct } from "@/lib/queuePreferences";
import { api } from "@/lib/tauri";
import type { Account, Folder, NeedsYouItem } from "@/types/email";

vi.mock("@/lib/tauri", () => ({
  api: {
    accounts: { list: vi.fn(() => Promise.resolve([])) },
    ai: {
      getVoiceProfileStatus: vi.fn(() => Promise.resolve(null)),
      getInsightStatus: vi.fn(() => Promise.resolve(null)),
      listArchetypes: vi.fn(() => Promise.resolve([])),
    },
    schedule: { list: vi.fn(() => Promise.resolve([])) },
    needsYou: { list: vi.fn(() => Promise.resolve([])) },
    inboxGroups: { list: vi.fn(() => Promise.resolve([{ id: 4, name: "Clients", icon: "folder", color: "#0a84ff", unread_count: 0 }])) },
    folders: { list: vi.fn(() => Promise.resolve([])), sync: vi.fn(() => Promise.resolve([])) },
  },
}));

const folder = (name: string, type: string | null, unread = 0) =>
  ({ account_id: "acc-1", name, display_name: null, folder_type: type, delimiter: "/", total_count: unread, unread_count: unread }) as Folder;

const FOLDERS = [
  folder("INBOX", "inbox", 5),
  folder("[Gmail]/All Mail", "archive", 40),
  folder("[Gmail]/Spam", "spam", 9),
  folder("[Gmail]/Drafts", "drafts", 2),
  folder("Receipts", null),
];

const waiting = (uid: number, lane: string) =>
  ({ lane, account_id: "acc-1", folder_name: "INBOX", uid, date: "2026-12-01T10:00:00Z" }) as unknown as NeedsYouItem;

const pins = () => useMailPreferences.getState().pins.map(({ label, ...target }) => [label, JSON.stringify(target)]);
const button = (name: RegExp) => screen.getByRole("button", { name });

async function renderSidebar() {
  await act(async () => { render(<Sidebar />); });
}

/** Right-click a row and take the pin entry of whichever menu it opens. */
async function pinFrom(row: HTMLElement, label = "Pin to top") {
  await act(async () => { fireEvent.contextMenu(row); });
  await act(async () => { fireEvent.click(screen.getByText(label)); });
}

describe("Sidebar pins and Needs You", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    localStorage.clear();
    useMailPreferences.setState({ pins: [] });
    useUIStore.setState({ expandedAccountFolders: ["Work"] });
    vi.mocked(api.folders.list).mockResolvedValue(FOLDERS);
    vi.mocked(api.needsYou.list).mockResolvedValue([]);
    useAccountStore.setState({
      accounts: [{ id: "acc-1", email: "dana@studio.example", display_name: "Studio", provider: "gmail", group_name: "Work", hidden_from_aggregates: false } as Account],
      isSetupComplete: true,
    });
    useMailStore.setState({
      isUnifiedInbox: false, selectedAccountId: "acc-1", selectedFolder: "INBOX", selectedAccountGroup: null,
      specialView: null, selectedGroupId: null, foldersByAccount: { "acc-1": FOLDERS }, inboxGroups: [], isSyncing: false,
    });
  });

  it("has no pin row until something is pinned", async () => {
    await renderSidebar();
    expect(screen.queryByText("Pin current view")).toBeNull();
    expect(screen.queryByText("Pinned")).toBeNull();
  });

  // The stored keys are what earlier versions saved. A change here would leave
  // someone's existing pins unmatched: unhighlighted, and pinned a second time.
  it("pins every kind of row from its right-click menu, under the keys already in use", async () => {
    await renderSidebar();
    await pinFrom(button(/^Studio/));
    await pinFrom(button(/^Work/));
    await pinFrom(button(/^Clients/));
    for (const view of [/^Snoozed/, /^Outbox/, /^Follow-ups/, /^Calendar/, /^Campaigns/]) await pinFrom(button(view));
    expect(pins()).toEqual([
      ["Studio", '{"kind":"folder","folder":"INBOX","account":"acc-1"}'],
      ["Work", '{"kind":"accounts","name":"Work"}'],
      ["Clients", '{"kind":"group","group":4}'],
      ["Snoozed", '{"kind":"view","view":"snoozed"}'],
      ["Outbox", '{"kind":"view","view":"scheduled"}'],
      ["Follow-ups", '{"kind":"view","view":"followups"}'],
      ["Calendar", '{"kind":"view","view":"calendar"}'],
      ["Campaigns", '{"kind":"view","view":"campaigns"}'],
    ]);

    const calendars = screen.getAllByRole("button", { name: /^Calendar/ });
    await pinFrom(calendars[calendars.length - 1], "Unpin");
    expect(pins().map(([label]) => label)).not.toContain("Calendar");
  });

  it("pins a server folder without offering to rename or delete it", async () => {
    await renderSidebar();
    fireEvent.click(within(button(/^Studio/)).getByText("Studio").closest("button")!.lastElementChild!);

    await act(async () => { fireEvent.contextMenu(button(/^Drafts/)); });
    expect(screen.queryByText("Rename")).toBeNull();
    expect(screen.queryByText("Delete")).toBeNull();
    fireEvent.click(screen.getByText("Pin to top"));
    expect(pins()).toEqual([["Studio · Drafts", '{"kind":"folder","folder":"[Gmail]/Drafts","account":"acc-1"}']]);

    await act(async () => { fireEvent.contextMenu(button(/^Receipts/)); });
    expect(screen.getByText("Rename")).toBeInTheDocument();
    expect(screen.getByText("Delete")).toBeInTheDocument();
  });

  it("counts an account folder's inboxes only, not the same mail again in All Mail", async () => {
    await renderSidebar();
    expect(within(button(/^Work/)).getByText("5")).toBeInTheDocument();
  });

  it("leaves out of the Needs You number what the list itself leaves out", async () => {
    const items = [waiting(1, "needs_response"), waiting(2, "needs_response"), waiting(3, "waiting")];
    vi.mocked(api.needsYou.list).mockResolvedValue(items);
    await renderSidebar();
    expect(within(button(/^Needs You/)).getByText("2")).toBeInTheDocument();
    expect(within(button(/^Needs You/)).getByText("Waiting for 1 reply")).toBeInTheDocument();

    await act(async () => { correct(items[0], { wrongReason: true }); });
    expect(within(button(/^Needs You/)).getByText("1")).toBeInTheDocument();
  });
});
