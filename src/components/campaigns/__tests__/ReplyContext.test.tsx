import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { CampaignResponses } from "../ReplyContext";
import { api } from "@/lib/tauri";
import type { CampaignDetail, CampaignReplyContext } from "@/types/campaigns";
import type { MessageDetail } from "@/types/email";

const openWindow = vi.hoisted(() => vi.fn());
const openCalendarMessage = vi.hoisted(() => vi.fn());
const setSpecialView = vi.hoisted(() => vi.fn());
vi.mock("@/stores/mailStore", () => ({
  useMailStore: { getState: () => ({ setSpecialView, openCalendarMessage }) },
}));
vi.mock("@/stores/windowStore", () => ({
  useWindowStore: { getState: () => ({ openWindow }) },
}));
vi.mock("@/lib/tauri", () => ({
  api: {
    campaigns: { replyContext: vi.fn() },
    messages: { fetchBody: vi.fn() },
    intelligence: { suggestion: vi.fn() },
  },
}));
const link = {
  reply_account_id: "a",
  reply_folder_name: "Inbox",
  reply_message_uid: 42,
};
const detail = {
  summary: { id: "test", step_count: 3, sender_email: "me@example.org" },
  recipients: [
    {
      ...link,
      id: 1,
      email: "one@example.org",
      status: "unsubscribed",
      reply_message_uid: 1,
    },
    { ...link, id: 2, email: "two@example.org", status: "replied" },
  ],
  performance: { replies: { 2: "interested" } },
} as unknown as CampaignDetail;
const reply: CampaignReplyContext = {
  account: "a",
  folder: "Inbox",
  uid: 42,
  message_id: "<answer>",
  from_email: "two@example.org",
  date: "2026-10-10T18:00:00Z",
  subject: "Re: Quotation",
  text: "Send me the details",
  status: "replied",
  can_reply: true,
  direct: true,
  step: {
    position: 1,
    subject: "Quotation",
    text: "Want a quote?",
    sent_at: "2026-10-09T18:00:00Z",
  },
};
const unsubscribed: CampaignReplyContext = {
  ...reply,
  uid: 1,
  from_email: "one@example.org",
  status: "unsubscribed",
  text: "Remove me",
  can_reply: false,
  direct: false,
};

describe("campaign reply review", () => {
  beforeEach(() => {
    vi.resetAllMocks();
    vi.mocked(api.campaigns.replyContext).mockImplementation(async (_, id) =>
      id === 2 ? reply : unsubscribed,
    );
    vi.mocked(api.messages.fetchBody).mockResolvedValue({
      ...reply,
      plain_text: reply.text,
      references: "<first>",
    } as unknown as MessageDetail);
    vi.mocked(api.intelligence.suggestion).mockRejectedValue(Error("offline"));
  });
  it("prioritizes interested replies and opens a threaded draft after rechecking the recipient", async () => {
    render(<CampaignResponses detail={detail} />);
    await screen.findByText("Send me the details");
    expect(screen.getByText("Replied to · Step 1 of 3")).toBeTruthy();
    expect(screen.getByText("Want a quote?")).toBeTruthy();
    expect(api.messages.fetchBody).not.toHaveBeenCalled();
    fireEvent.click(screen.getByText("Draft personal reply"));
    await waitFor(() =>
      expect(openWindow).toHaveBeenCalledWith(
        expect.objectContaining({
          type: "compose",
          props: expect.objectContaining({
            defaultTo: "two@example.org",
            inReplyTo: "<answer>",
            referencesHeader: "<first> <answer>",
            accountId: "a",
          }),
        }),
      ),
    );
    expect(api.campaigns.replyContext).toHaveBeenCalledTimes(2);
  });
  it("allows review but hides drafting for unsubscribes and distinguishes approximate attribution", async () => {
    render(<CampaignResponses detail={detail} />);
    await screen.findByText("Send me the details");
    fireEvent.change(screen.getByLabelText("Review campaign reply"), {
      target: { value: 1 },
    });
    await screen.findByText("Remove me");
    expect(
      screen.getByText("Last sent before reply · Step 1 of 3"),
    ).toBeTruthy();
    expect(screen.queryByText("Draft personal reply")).toBeNull();
    fireEvent.click(screen.getByText("View conversation"));
    expect(setSpecialView).toHaveBeenCalledWith(null);
    expect(openCalendarMessage).toHaveBeenCalledWith(1, "a", "Inbox");
  });
  it("rejects a recipient who becomes suppressed during a fetch", async () => {
    render(<CampaignResponses detail={detail} />);
    await screen.findByText("Send me the details");
    vi.mocked(api.campaigns.replyContext).mockResolvedValueOnce({
      ...reply,
      can_reply: false,
    });
    fireEvent.click(screen.getByText("Draft personal reply"));
    await screen.findByRole("alert");
    expect(openWindow).not.toHaveBeenCalled();
  });
});
