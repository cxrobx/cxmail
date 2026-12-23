import { describe, it, expect, vi } from "vitest";
import { render, screen, fireEvent, act } from "@testing-library/react";
import AISummary from "../AISummary";
import SmartReplies from "../SmartReplies";
import { api } from "@/lib/tauri";
import { noteFolderStartedOver } from "@/lib/folderRuns";

vi.mock("@/lib/tauri", () => ({
  api: { ai: { summarize: vi.fn(), smartReplies: vi.fn() } },
}));
vi.mock("../AIProviderSettings", () => ({ default: () => null }));

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => { resolve = done; });
  return { promise, resolve };
}

describe("cached reader selection", () => {
  it("does not put a late summary or reply on another folder's message", async () => {
    const summary = deferred<string>();
    const replies = deferred<{ replies: string[] }>();
    vi.mocked(api.ai.summarize).mockReturnValueOnce(summary.promise);
    vi.mocked(api.ai.smartReplies).mockReturnValueOnce(replies.promise);
    const select = vi.fn();
    const mail = (folder: string) => <>
      <AISummary accountId="a" folder={folder} uid={12} />
      <SmartReplies accountId="a" folder={folder} uid={12} onSelectReply={select} />
    </>;
    const view = render(mail("INBOX"));
    fireEvent.click(screen.getByText("Summarize"));
    fireEvent.click(screen.getByText("Suggest Replies"));
    view.rerender(mail("Sent"));
    await act(async () => {
      summary.resolve("Private summary");
      replies.resolve({ replies: ["Wrong recipient"] });
    });
    expect(screen.queryByText("Private summary")).toBeNull();
    expect(screen.queryByText("Wrong recipient")).toBeNull();
    expect(screen.getByText("Suggest Replies")).toBeTruthy();
    expect(select).not.toHaveBeenCalled();
  });

  // Same account, folder and UID, and another email (gotcha #75).
  it("suggests nothing it wrote for the email that had this number before", async () => {
    vi.mocked(api.ai.smartReplies).mockResolvedValueOnce({ replies: ["Yes, Friday works"] });
    const mail = <SmartReplies accountId="a" folder="INBOX" uid={77} onSelectReply={vi.fn()} />;
    const before = render(mail);
    fireEvent.click(screen.getByText("Suggest Replies"));
    await screen.findByText("Yes, Friday works");
    before.unmount();
    const again = render(mail);
    expect(screen.getByText("Yes, Friday works")).toBeTruthy();
    again.unmount();
    noteFolderStartedOver({ accountId: "a", folder: "INBOX" });
    render(mail);
    expect(screen.queryByText("Yes, Friday works")).toBeNull();
  });

  it("ignores an older request after returning to the same message", async () => {
    const older = deferred<{ replies: string[] }>();
    vi.mocked(api.ai.smartReplies).mockReturnValueOnce(older.promise)
      .mockResolvedValueOnce({ replies: ["Latest candidate"] });
    const mail = (accountId: string) =>
      <SmartReplies accountId={accountId} folder="INBOX" uid={55} onSelectReply={vi.fn()} />;
    const view = render(mail("a"));
    fireEvent.click(screen.getByText("Suggest Replies"));
    view.rerender(mail("b"));
    view.rerender(mail("a"));
    fireEvent.click(screen.getByText("Suggest Replies"));
    await screen.findByText("Latest candidate");
    await act(async () => older.resolve({ replies: ["Obsolete"] }));
    view.rerender(mail("b"));
    view.rerender(mail("a"));
    expect(screen.getByText("Latest candidate")).toBeTruthy();
    expect(screen.queryByText("Obsolete")).toBeNull();
  });
});
