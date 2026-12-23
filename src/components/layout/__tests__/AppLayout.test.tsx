import { act, render, waitFor } from "@testing-library/react";
import { listen } from "@tauri-apps/api/event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import AppLayout from "@/components/layout/AppLayout";
import { messageKey } from "@/lib/folderRuns";
import { api } from "@/lib/tauri";
import { useAccountStore } from "@/stores/accountStore";
import { useMailStore } from "@/stores/mailStore";
import { useUIStore } from "@/stores/uiStore";
import { useWindowStore } from "@/stores/windowStore";

vi.mock("@/components/layout/Sidebar", () => ({ default: () => <div>Sidebar</div> }));
vi.mock("@/components/layout/StatusBar", () => ({ default: () => <div>StatusBar</div> }));
vi.mock("@/components/mail/MessageList", () => ({ default: () => <div>MessageList</div> }));
vi.mock("@/components/mail/ReadingPane", () => ({ default: () => <div>ReadingPane</div> }));
vi.mock("@/components/mail/ComposeModal", () => ({ default: () => <div>ComposeModal</div> }));
vi.mock("@/components/mail/SearchBar", () => ({ default: () => <div>SearchBar</div> }));
vi.mock("@/components/shared/CommandPalette", () => ({ default: () => <div>CommandPalette</div> }));
vi.mock("@/components/shared/KeyboardShortcutSheet", () => ({ default: () => <div>KeyboardShortcutSheet</div> }));
vi.mock("@/components/shared/McpApprovalModal", () => ({ default: () => <div>McpApprovalModal</div> }));
vi.mock("@/components/shared/UndoSendToast", () => ({ default: () => <div>UndoSendToast</div> }));
vi.mock("@/components/shared/Toast", () => ({ default: () => <div>Toast</div> }));
vi.mock("@/components/shared/FloatingWindowManager", () => ({ default: () => <div>FloatingWindowManager</div> }));
vi.mock("@/components/accounts/AccountSetup", () => ({ default: () => <div>AccountSetup</div> }));
vi.mock("@/hooks/useKeyboardShortcuts", () => ({ useKeyboardShortcuts: () => {} }));
vi.mock("@/lib/tauri", () => ({
  api: {
    folders: { list: vi.fn(() => Promise.resolve([])) },
    messages: {
      sync: vi.fn(),
      syncAllInboxes: vi.fn(),
      listUnsubscribedSenders: vi.fn(() => Promise.resolve([])),
    },
  },
}));

const sampleAccount = {
  id: "acc-1",
  email: "person@example.com",
  display_name: "Personal",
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
  sort_order: 0,
  group_name: null,
  notify_enabled: true,
  track_opens_enabled: false,
  hidden_from_aggregates: false,
  triage_enabled: false,
  campaign_sender: false,
};

describe("AppLayout sync events", () => {
  const listeners = new Map<string, (event: { payload: unknown }) => unknown>();
  const listenMock = vi.mocked(listen);
  const syncMock = vi.mocked(api.messages.sync);
  const syncAllInboxesMock = vi.mocked(api.messages.syncAllInboxes);
  const listUnsubscribedSendersMock = vi.mocked(api.messages.listUnsubscribedSenders);

  beforeEach(() => {
    listeners.clear();
    vi.clearAllMocks();

    listenMock.mockImplementation(async (event, callback) => {
      listeners.set(String(event), callback as (event: { payload: unknown }) => unknown);
      return () => {
        listeners.delete(String(event));
      };
    });
    syncMock.mockResolvedValue({ new_count: 0, updated_count: 0, account_statuses: [] });
    syncAllInboxesMock.mockResolvedValue({ new_count: 0, updated_count: 0, account_statuses: [] });
    listUnsubscribedSendersMock.mockResolvedValue([]);

    useAccountStore.setState({
      accounts: [sampleAccount],
      isSetupComplete: true,
      showingAddAccount: false,
    });
    useMailStore.setState({
      isComposing: false,
      isSyncing: false,
      syncError: null,
      lastSyncedAt: null,
      selectedAccountId: null,
      selectedFolder: null,
      messages: [],
    });
    useWindowStore.setState({
      windows: [],
      nextZIndex: 100,
    });
  });

  async function renderLayout() {
    render(<AppLayout />);
    await waitFor(() => expect(listeners.get("idle-new-mail")).toBeDefined());
  }

  it("syncs the folder when idle-new-mail fires", async () => {
    await renderLayout();

    const handler = listeners.get("idle-new-mail");
    expect(handler).toBeDefined();

    await act(async () => {
      await handler?.({ payload: { account_id: "acc-1", folder: "INBOX" } });
    });

    expect(syncMock).toHaveBeenCalledWith("acc-1", "INBOX");
  });

  it("ignores duplicate idle-new-mail events while a sync is already in flight", async () => {
    let resolveSync: ((value: { new_count: number; updated_count: number; account_statuses: never[] }) => void) | null = null;
    syncMock.mockImplementation(
      () =>
        new Promise((resolve) => {
          resolveSync = resolve;
        }),
    );

    await renderLayout();
    const handler = listeners.get("idle-new-mail");
    expect(handler).toBeDefined();

    await act(async () => {
      void handler?.({ payload: { account_id: "acc-1", folder: "INBOX" } });
      void handler?.({ payload: { account_id: "acc-1", folder: "INBOX" } });
      await Promise.resolve();
    });

    expect(syncMock).toHaveBeenCalledTimes(1);

    await act(async () => {
      resolveSync?.({ new_count: 1, updated_count: 0, account_statuses: [] });
      await Promise.resolve();
    });
  });

  it("runs a real inbox sync when check-mail fires", async () => {
    await renderLayout();

    const handler = listeners.get("check-mail");
    expect(handler).toBeDefined();

    await act(async () => {
      await handler?.({ payload: {} });
    });

    expect(syncAllInboxesMock).toHaveBeenCalledTimes(1);
  });

  describe("when a folder starts again on the server", () => {
    const old = { id: 9, account_id: "acc-1", name: "CXMail old mail 1", display_name: "Old Inbox", folder_type: "old" };
    const startOver = async (kept: string | null) => {
      useUIStore.setState({ toasts: [] });
      await renderLayout();
      await waitFor(() => expect(listeners.get("folder-started-over")).toBeDefined());
      await act(async () => {
        await listeners.get("folder-started-over")?.({
          payload: { account_id: "acc-1", email: "person@example.com", folder: "INBOX", kept },
        });
      });
    };

    it("says where the earlier mail went and shows its folder", async () => {
      vi.mocked(api.folders.list).mockResolvedValue([old as never]);
      const refreshed = vi.fn();
      window.addEventListener("cxmail:refresh-messages", refreshed);
      await startOver("Old Inbox");
      expect(useMailStore.getState().foldersByAccount["acc-1"]).toEqual([old]);
      expect(refreshed).toHaveBeenCalled();
      expect(useUIStore.getState().toasts.map((t) => t.message).join()).toContain(
        "replaced the mail in Inbox for person@example.com. What was there before is kept on this Mac, in “Old Inbox”",
      );
      window.removeEventListener("cxmail:refresh-messages", refreshed);
    });

    it("lets go of the emails it held under that folder's numbers, and of no others", async () => {
      const row = (account_id: string, folder_name: string) => ({ uid: 7, account_id, folder_name }) as never;
      const here = [row("acc-1", "INBOX"), row("acc-1", "Projects"), row("acc-2", "INBOX")];
      useMailStore.setState({
        messages: here, searchResults: here, messageCache: { x: here }, isUnifiedInbox: true,
        selectedMessageUid: 7, selectedMessageAccountId: "acc-1", selectedMessageFolder: "INBOX",
        selectedMessageUids: new Set(["acc-1:INBOX:7", "acc-1:Projects:7"]),
      });
      const open = (type: "email" | "compose", accountId: string) =>
        useWindowStore.getState().openWindow({ type, title: `${type} ${accountId}`, props: { accountId, folder: "INBOX", uid: 7 } });
      open("email", "acc-1"); open("email", "acc-2"); open("compose", "acc-1");
      const draft = useWindowStore.getState().openWindow({
        type: "compose", title: "draft", props: { draftContext: { accountId: "acc-1", folder: "INBOX", uid: 7 } },
      });
      const before = messageKey("acc-1", "INBOX", 7);
      const elsewhere = messageKey("acc-1", "Projects", 7);

      await startOver(null);

      const state = useMailStore.getState();
      for (const list of [state.messages, state.searchResults, state.messageCache.x]) expect(list).toEqual(here.slice(1));
      expect(state.selectedMessageUid).toBeNull();
      expect([...state.selectedMessageUids]).toEqual(["acc-1:Projects:7"]);
      expect(useWindowStore.getState().windows.map((w) => w.title)).toEqual(["email acc-2", "compose acc-1", "draft"]);
      expect(useWindowStore.getState().windows.find((w) => w.id === draft)?.props.draftGone).toBe(true);
      expect(messageKey("acc-1", "INBOX", 7)).not.toBe(before);
      expect(messageKey("acc-1", "Projects", 7)).toBe(elsewhere);
      expect(useUIStore.getState().toasts).toEqual([]);
    });
  });
});
