import { act, render } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { useUIStore } from "@/stores/uiStore";
import { api } from "@/lib/tauri";
import UndoSendToast from "../UndoSendToast";

const listeners = vi.hoisted(() => new Map<string, (event: { payload: unknown }) => void>());
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (event, handler) => {
    listeners.set(event, handler);
    return () => listeners.delete(event);
  }),
}));
vi.mock("@/lib/tauri", () => ({
  api: {
    messages: { delete: vi.fn(async () => {}) },
    ai: { logReplyEdit: vi.fn(async () => {}) },
    followup: { create: vi.fn(async () => 1) },
  },
}));

function queue(id: string, uid: number) {
  useUIStore.getState().setActiveSend({
    sendId: id, subject: id, startedAt: Date.now(), delaySeconds: 5,
    voiceLearning: {accountId:"a", aiDraft:String(uid),sentBody:"after"},
  });
}

beforeEach(() => {
  vi.clearAllMocks();
  useUIStore.setState({ activeSend: null, pendingSends: new Map() });
});

it("settles each send once, independent of the currently visible toast", () => {
  queue("first", 11);
  queue("second", 12);
  render(<UndoSendToast />);
  act(() => {
    listeners.get("send-completed")!({ payload: "first" });
    listeners.get("send-completed")!({ payload: "first" });
  });
  expect(useUIStore.getState().activeSend?.sendId).toBe("second");
  expect(api.ai.logReplyEdit).toHaveBeenCalledWith("a", "11", "after", undefined);
  expect(api.ai.logReplyEdit).toHaveBeenCalledTimes(1);
  act(() => {
    useUIStore.getState().setActiveSend(null);
    listeners.get("send-completed")!({ payload: "second" });
  });
  expect(api.ai.logReplyEdit).toHaveBeenCalledWith("a", "12", "after", undefined);
  expect(api.ai.logReplyEdit).toHaveBeenCalledTimes(2);
  expect(useUIStore.getState().pendingSends.size).toBe(0);
});

it("never creates reminders or deletes drafts for cancelled or failed sends", () => {
  queue("cancel", 11);
  queue("fail", 12);
  render(<UndoSendToast />);
  act(() => {
    listeners.get("send-cancelled")!({ payload: "cancel" });
    listeners.get("send-failed")!({ payload: { sendId: "fail", error: "Offline" } });
  });
  expect(api.messages.delete).not.toHaveBeenCalled();
  expect(api.followup.create).not.toHaveBeenCalled();
  expect(useUIStore.getState().pendingSends.size).toBe(0);
});
