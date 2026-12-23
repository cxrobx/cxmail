import { act, fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import MessageListItem from "../MessageListItem";
import { noteFolderStartedOver } from "@/lib/folderRuns";
import { api } from "@/lib/tauri";

vi.mock("@/lib/tauri", () => ({
  api: { messages: { fetchCachedBody: vi.fn(() => Promise.resolve({ plain_text: "Hello", sanitized_html: null })) } },
}));
vi.mock("@/lib/utils", async (original) => ({ ...(await original<object>()), getGravatarUrl: () => Promise.resolve("") }));

// The preview outlives the row, and a UID outlives neither (gotcha #75).
it("previews an email again once its folder started over", async () => {
  vi.useFakeTimers();
  const message = { uid: 7, account_id: "a", folder_name: "INBOX", subject: "Plan", date: "2026-07-09T10:00:00Z", is_read: true };
  const hover = async () => {
    const row = render(<MessageListItem message={message as never} isSelected={false} onClick={vi.fn()} accountId="a" folder="INBOX" />);
    fireEvent.pointerEnter(screen.getByText("Plan").closest("button")!, { pointerType: "mouse" });
    await act(async () => { await vi.advanceTimersByTimeAsync(600); });
    row.unmount();
  };
  await hover();
  await hover();
  expect(api.messages.fetchCachedBody).toHaveBeenCalledTimes(1);
  noteFolderStartedOver({ accountId: "a", folder: "INBOX" });
  await hover();
  expect(api.messages.fetchCachedBody).toHaveBeenCalledTimes(2);
  vi.useRealTimers();
});
