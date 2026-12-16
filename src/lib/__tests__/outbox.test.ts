import { beforeEach, it, expect, vi } from "vitest";
import { api } from "@/lib/tauri";
import { useMailStore } from "@/stores/mailStore";
import { useUIStore } from "@/stores/uiStore";
import { undoDelivery } from "../outbox";
import type { OutgoingEmail } from "@/types/email";

vi.mock("@/lib/tauri", () => ({
  api: { compose: { cancelSend: vi.fn() }, schedule: { recover: vi.fn() } },
}));
const email = {
  bcc: [{ email: "archive@example.org" }],
  attachments: [{ filename: "proof.pdf", data_base64: "dGVzdA==" }],
} as OutgoingEmail;
beforeEach(() => {
  vi.clearAllMocks();
  useMailStore.setState({
    isComposing: false,
    composePrefill: null,
    inlineComposeTarget: null,
  });
  useUIStore.setState({ pendingSends: new Map() });
  vi.mocked(api.schedule.recover).mockResolvedValue(["a", email]);
});

it("recovers the durable copy including blind recipients and files after a restart", async () => {
  await undoDelivery("17");
  expect(api.compose.cancelSend).toHaveBeenCalledWith("17");
  expect(api.schedule.recover).toHaveBeenCalledWith(17);
  expect(useMailStore.getState().composePrefill?.recovery).toEqual({
    accountId: "a",
    email,
  });
});

it("does not replace another open editor", async () => {
  useMailStore.setState({ isComposing: true });
  await undoDelivery("17");
  expect(useMailStore.getState().composePrefill).toBeNull();
});

it("does not offer a second send if the delivery worker already won", async () => {
  vi.mocked(api.compose.cancelSend).mockRejectedValueOnce(
    new Error("Already sending"),
  );
  await expect(undoDelivery("17")).rejects.toThrow("Already sending");
  expect(api.schedule.recover).not.toHaveBeenCalled();
  expect(useMailStore.getState().isComposing).toBe(false);
});
