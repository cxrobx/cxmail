import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import CompanionSchedules from "../CompanionSchedules";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

it("distinguishes an unavailable companion from an active empty queue", async () => {
  vi.mocked(invoke).mockResolvedValueOnce(null);
  render(<CompanionSchedules history={false} />);
  expect(await screen.findByText(/No companion queue/)).toBeTruthy();
  expect(screen.queryByText(/Sender active/)).toBeNull();
});

it("routes only a reviewed pending phone schedule to the companion", async () => {
  const row = {
    id: 3,
    subject: "Phone draft",
    status: "pending",
    send_at: "2027-01-02T13:00:00Z",
    revision: "a".repeat(64),
  };
  vi.mocked(invoke)
    .mockResolvedValueOnce({
      active: false,
      rows: [row, { ...row, id: 4, status: "uncertain" }],
    })
    .mockResolvedValueOnce(undefined)
    .mockResolvedValue({ active: true, rows: [] });
  render(<CompanionSchedules history={false} />);
  fireEvent.click(await screen.findByText("Manage"));
  expect(screen.queryByText(/Send now/)).toBeNull();
  expect(screen.getByText(/hasn’t checked/)).toBeTruthy();
  fireEvent.click(screen.getByText("Cancel schedule"));
  await waitFor(() => expect(screen.queryByText("Manage")).toBeNull());
  expect(invoke).toHaveBeenCalledWith("cancel_companion_schedule", { row });
});
