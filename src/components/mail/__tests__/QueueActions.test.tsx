import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import NeedsYouSettings from "@/components/shared/NeedsYouSettings";
import NeedsYouList from "../NeedsYouList";
import { useMailStore } from "@/stores/mailStore";
import { useUIStore } from "@/stores/uiStore";
import { useWindowStore } from "@/stores/windowStore";
import { navigableRows } from "@/hooks/useVisibleRows";
import { correct, keyOf, preferences } from "@/lib/queuePreferences";
import { api } from "@/lib/tauri";
import type { MessageDetail, NeedsYouItem } from "@/types/email";

vi.mock("@/lib/tauri", () => ({
  api: {
    needsYou: {
      list: vi.fn(),
      unfiltered: vi.fn(),
      history: vi.fn(),
      mark: vi.fn(),
      restoreMark: vi.fn(),
      decideRule: vi.fn(),
      dismissGroup: vi.fn(),
      restoreGroup: vi.fn(),
      trackPromise: vi.fn(),
    },
    messages: { fetchBody: vi.fn(), getThread: vi.fn() },
  },
}));
const item: NeedsYouItem = {
  source_id: 24,
  uid: 1,
  account_id: "a",
  folder_name: "Sent",
  subject: "Artwork",
  from_name: "Maya",
  from_email: "maya@example.org",
  date: "2026-01-01T09:00:00Z",
  snippet: null,
  is_read: true,
  has_attachments: false,
  action_type: "follow_up",
  reason: "Waiting",
  evidence: null,
  duplicate_count: 1,
  members: [{ account_id: "a", folder_name: "Sent", uid: 1 }],
  score: 0,
  urgency: null,
  lane: "waiting",
  request: "Can you confirm?",
  thread_key: "<thread@example.org>",
  thread_count: 2,
};
const promise: NeedsYouItem = {
  ...item,
  lane: "promise",
  request: "I'll send the deck Friday.",
};
const detail = {
  to_list: [{ email: "maya@example.org" }],
  cc_list: [],
  from_email: "me@example.org",
  message_id: "<art@example.org>",
  subject: "Artwork",
} as unknown as MessageDetail;
describe("Needs You actions", () => {
  beforeEach(() => {
    vi.resetAllMocks();
    localStorage.removeItem("cxmail.queue.v1");
    sessionStorage.removeItem("cxmail.openBriefing");
    useMailStore.getState().setSpecialView("needs_you");
    useMailStore.getState().setSelectedMessage(null);
    useWindowStore.setState({ windows: [] });
    useUIStore.setState({ toasts: [] });
    vi.mocked(api.needsYou.list).mockResolvedValue([item, promise]);
    vi.mocked(api.messages.fetchBody).mockResolvedValue(detail);
    vi.mocked(api.messages.getThread).mockResolvedValue([
      { uid: 1, folder_name: "Sent" },
    ] as never);
  });

  const alert = {
    ...item,
    lane: "needs_response" as const,
    action_type: "alert" as const,
    reason: "System alert reporting a failure",
    members: [24, 25].map((source_id) => ({
      account_id: "a",
      folder_name: "INBOX",
      uid: source_id,
      source_id,
    })),
    folder_name: "INBOX",
    uid: 24,
    duplicate_count: 2,
  };
  it.each([
    ["Not important", "not_important"],
    ["False positive", "false_positive"],
  ])("records %s for a whole group and allows Undo", async (label, kind) => {
    vi.mocked(api.needsYou.list)
      .mockResolvedValueOnce([alert])
      .mockResolvedValueOnce([])
      .mockResolvedValue([alert]);
    vi.mocked(api.needsYou.mark).mockResolvedValue("decision");
    render(<NeedsYouList />);
    await userEvent.click(await screen.findByText("More"));
    await userEvent.click(screen.getByText(label));
    expect(api.needsYou.mark).toHaveBeenCalledWith(alert.members, kind);
    expect(screen.queryByText(alert.request!)).not.toBeInTheDocument();
    expect(api.needsYou.dismissGroup).not.toHaveBeenCalled();
    expect(api.messages.fetchBody).not.toHaveBeenCalled();
    await act(async () => {
      useUIStore.getState().toasts[0].action!.onClick();
    });
    expect(api.needsYou.restoreMark).toHaveBeenCalledWith("decision");
    expect(await screen.findByText(alert.request!)).toBeInTheDocument();
  });
  it("keeps a stale group visible and offers a retry", async () => {
    vi.mocked(api.needsYou.list).mockResolvedValue([alert]);
    vi.mocked(api.needsYou.mark).mockRejectedValue(new Error("Queue changed"));
    render(<NeedsYouList />);
    await userEvent.click(await screen.findByText("More"));
    await userEvent.click(screen.getByText("False positive"));
    expect(await screen.findByRole("alert")).toHaveTextContent("Queue changed");
    expect(screen.getByText(alert.request!)).toBeInTheDocument();
    expect(useUIStore.getState().toasts).toHaveLength(0);
  });
  it("reviews and restores history independently of approving and removing a scoped rule", async () => {
    const scope = {
      account_id: "a",
      account: "work@example.org",
      sender: "ops@example.org",
      subject: "Backup stopped",
      marks: 2,
    };
    const mark = {
      ...scope,
      id: "previous",
      kind: "false_positive" as const,
      marked_at: alert.date,
      sender_name: "Ops",
      member_count: 2,
    };
    const pattern = { ...scope, state: "suggested" as const };
    const active = { ...scope, state: "active" as const };
    vi.mocked(api.needsYou.history)
      .mockResolvedValueOnce({ marks: [mark], patterns: [pattern] })
      .mockResolvedValueOnce({ marks: [mark], patterns: [active] })
      .mockResolvedValueOnce({ marks: [mark], patterns: [pattern] })
      .mockResolvedValue({ marks: [], patterns: [] });
    vi.mocked(api.needsYou.unfiltered).mockResolvedValue([alert, promise]);
    render(<NeedsYouSettings />);
    expect(await screen.findByText("Ops ×2")).toBeInTheDocument();
    await userEvent.click(screen.getByText("Suggestions"));
    expect(screen.getByText(/System alert reporting/)).toBeInTheDocument();
    expect(screen.queryByText("Waiting")).not.toBeInTheDocument();
    expect(api.needsYou.decideRule).not.toHaveBeenCalled();
    await userEvent.click(screen.getByText("Apply rule"));
    expect(api.needsYou.decideRule).toHaveBeenCalledWith(pattern, "apply");
    await userEvent.click(await screen.findByText("Remove"));
    expect(api.needsYou.decideRule).toHaveBeenCalledWith(active, "remove");
    await userEvent.click(screen.getByText("Marked"));
    await userEvent.click(screen.getByText("Restore"));
    expect(api.needsYou.restoreMark).toHaveBeenCalledWith("previous");
    expect(
      await screen.findByText(/No messages marked yet/),
    ).toBeInTheDocument();
  });
  it("restores a previous Wrong reason mark without losing its deadline correction", async () => {
    correct(alert, { wrongReason: true, deadline: "2026-12-25" });
    vi.mocked(api.needsYou.unfiltered).mockResolvedValue([alert]);
    vi.mocked(api.needsYou.history).mockResolvedValue({ marks: [], patterns: [] });
    render(<NeedsYouSettings />);
    await userEvent.click(await screen.findByText("Restore"));
    expect(preferences().overrides[keyOf(alert)]).toEqual({
      wrongReason: false,
      deadline: "2026-12-25",
    });
    expect(api.needsYou.restoreMark).not.toHaveBeenCalled();
    expect(await screen.findByText(/No messages marked yet/)).toBeInTheDocument();
  });

  it("opens the briefing without reading mail and publishes each source once for keyboard navigation", async () => {
    render(<NeedsYouList />);
    await userEvent.click(await screen.findByRole("tab", { name: /Briefing/ }));
    expect(screen.getByText(promise.request!)).toBeInTheDocument();
    expect(useMailStore.getState().selectedMessageUid).toBeNull();
    expect(api.messages.fetchBody).not.toHaveBeenCalled();
    const rows = navigableRows(useMailStore.getState());
    expect(rows).toHaveLength(1);
    expect(rows[0]).toMatchObject({
      folder_name: "Sent",
      uid: 1,
      thread_root_id: item.thread_key,
    });
    await userEvent.click(screen.getByText(promise.request!));
    expect(useMailStore.getState().selectedMessageFolder).toBe("Sent");
  });
  it("undoes only the completed group and leaves an independent promise visible", async () => {
    vi.mocked(api.needsYou.dismissGroup).mockResolvedValue("stamp");
    render(<NeedsYouList />);
    await userEvent.click(await screen.findByRole("tab", { name: /Briefing/ }));
    await userEvent.click(
      screen.getAllByRole("button", { name: "Done in Needs You" })[0],
    );
    expect(screen.queryByText(item.request!)).not.toBeInTheDocument();
    expect(screen.getByText(promise.request!)).toBeInTheDocument();
    await act(async () => {
      useUIStore.getState().toasts[0].action!.onClick();
    });
    await waitFor(() =>
      expect(api.needsYou.restoreGroup).toHaveBeenCalledWith("stamp"),
    );
    expect(await screen.findByText(item.request!)).toBeInTheDocument();
  });
  it("rechecks the conversation before drafting only to the intended recipient", async () => {
    render(<NeedsYouList />);
    await userEvent.click(
      await screen.findByRole("tab", { name: /Waiting on them/ }),
    );
    await userEvent.click(screen.getByText("Draft follow-up"));
    await waitFor(() =>
      expect(useWindowStore.getState().windows).toHaveLength(1),
    );
    expect(useWindowStore.getState().windows[0].props).toMatchObject({
      accountId: "a",
      defaultTo: "maya@example.org",
      inReplyTo: "<art@example.org>",
      replyContext: { review: { root: item.thread_key } },
    });
  });
  it("refuses a follow-up when the other person already replied", async () => {
    render(<NeedsYouList />);
    await userEvent.click(
      await screen.findByRole("tab", { name: /Waiting on them/ }),
    );
    vi.mocked(api.needsYou.list).mockResolvedValue([promise]);
    await userEvent.click(screen.getByText("Draft follow-up"));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "conversation changed",
    );
    expect(useWindowStore.getState().windows).toHaveLength(0);
  });
});
