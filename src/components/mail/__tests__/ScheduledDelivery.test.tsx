import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { api } from "@/lib/tauri";
import ScheduledView from "../ScheduledView";

vi.mock("../SendProposals", () => ({ default: () => null }));
vi.mock("@/lib/tauri", () => ({
  api: {
    schedule: { list: vi.fn(), sendNow: vi.fn(), cancel: vi.fn() },
    compose: { send: vi.fn() },
  },
}));

it("Send now claims the reviewed schedule without cancel and resend", async () => {
  const row = {
    id: 8,
    account_id: "a",
    revision: "snapshot",
    email_json: JSON.stringify({
      to: [{ email: "sam@example.org" }],
      subject: "Fixture",
    }),
    send_at: "2027-01-01T12:00:00Z",
    status: "pending",
    error_message: null,
    created_at: "2026-12-01",
  };
  vi.mocked(api.schedule.list)
    .mockResolvedValueOnce([row])
    .mockResolvedValue([]);
  render(<ScheduledView />);
  fireEvent.click(await screen.findByTitle("Send now"));
  await waitFor(() => expect(screen.queryByText("Fixture")).toBeNull());
  expect(api.schedule.sendNow).toHaveBeenCalledWith(row);
  expect(api.schedule.cancel).not.toHaveBeenCalled();
  expect(api.compose.send).not.toHaveBeenCalled();
});

it("keeps ambiguous deliveries out of all direct send actions", async () => {
  vi.mocked(api.schedule.list).mockResolvedValue([
    {
      id: 9,
      account_id: "a",
      revision: "snapshot",
      email_json: JSON.stringify({
        to: [],
        subject: "Interrupted",
        delivery_message_id: "<unique@example.org>",
      }),
      send_at: "2026-12-01",
      status: "uncertain",
      error_message: null,
      created_at: "2026-12-01",
    },
  ]);
  render(<ScheduledView />);
  fireEvent.click(await screen.findByText("Review"));
  expect(screen.getByText("<unique@example.org>")).toBeTruthy();
  expect(screen.queryByTitle("Send now")).toBeNull();
  expect(screen.queryByTitle("Cancel")).toBeNull();
});
