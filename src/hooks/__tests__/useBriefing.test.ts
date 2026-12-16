import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api } from "@/lib/tauri";
import { savePreferences } from "@/lib/queuePreferences";
import { useBriefing } from "../useBriefing";
import type { NeedsYouItem } from "@/types/email";

vi.mock("@/lib/tauri", () => ({ api: { needsYou: { list: vi.fn() } } }));
const notify = vi.fn();

beforeEach(() => {
  localStorage.removeItem("cxmail.queue.v1");
  vi.useFakeTimers();
  vi.setSystemTime(new Date(2026, 11, 14, 9, 0));
  vi.stubGlobal(
    "Notification",
    class {
      static permission = "granted";
      constructor(title: string, options: object) {
        notify(title, options);
      }
    },
  );
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.useRealTimers();
  vi.clearAllMocks();
  localStorage.removeItem("cxmail.queue.v1");
});

it("remains quiet by default and for empty briefings, and redacts content on the lock screen", async () => {
  vi.mocked(api.needsYou.list)
    .mockResolvedValueOnce([])
    .mockResolvedValue([
      {
        lane: "promise",
        subject: "Private subject",
        request: "I will send the deck",
      } as NeedsYouItem,
    ]);
  const { unmount } = renderHook(useBriefing);
  expect(api.needsYou.list).not.toHaveBeenCalled();
  savePreferences({ notifyAt: "09:00" });
  await act(async () => vi.advanceTimersByTimeAsync(60000));
  expect(notify).not.toHaveBeenCalled();
  await act(async () => vi.advanceTimersByTimeAsync(180000));
  expect(notify).toHaveBeenCalledTimes(1);
  expect(notify).toHaveBeenCalledWith("Your mail briefing", {
    body: "1 item to review",
  });
  unmount();
});
