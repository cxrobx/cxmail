import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, it, vi, expect } from "vitest";
import MeetingTimes, { daySlots } from "../MeetingTimes";

const calendar = vi.hoisted(() => ({
  listGoogleCalendars: vi.fn(),
  busyIntervals: vi.fn(),
  create: vi.fn(),
  sendInvites: vi.fn(),
}));
vi.mock("@/lib/tauri", () => ({ api: { calendar } }));

beforeEach(() => {
  vi.clearAllMocks();
  calendar.listGoogleCalendars.mockResolvedValue({
    connected: true,
    calendars: [
      {
        id: 1,
        selected: true,
        is_primary: true,
        access_role: "owner",
        summary: "Work",
        gcal_calendar_id: "work",
      },
    ],
  });
  calendar.busyIntervals.mockResolvedValue([]);
  calendar.create.mockResolvedValue({ id: 42 });
});

async function open() {
  const insert = vi.fn();
  render(
    <MeetingTimes
      accountId="a"
      subject="Project review"
      recipient="sam@example.org"
      onInsert={insert}
      onClose={vi.fn()}
    />,
  );
  fireEvent.click(await screen.findByText("Check availability"));
  await screen.findByText("Insert times");
  return insert;
}

it("excludes past and overlapping slots, keeping adjacent meetings valid", () => {
  const day = "2027-03-15";
  const start = Date.parse(day + "T09:00:00");
  const half = 1800000;
  const slots = daySlots(
    day,
    [{ start: start + 2 * half, end: start + 3 * half }],
    start,
  );
  expect(slots.slice(0, 2)).toEqual([start + half, start + 3 * half]);
  expect(slots[slots.length - 1]).toBe(start + 15 * half);
});

it("rechecks selected calendars before insertion and stops if an option was taken", async () => {
  const insert = await open();
  calendar.busyIntervals.mockResolvedValueOnce([{ start: 0, end: 9e15 }]);
  fireEvent.click(screen.getByText("Insert times"));
  expect((await screen.findByRole("alert")).textContent).toMatch(
    /Availability changed/,
  );
  expect(calendar.busyIntervals.mock.calls[1].slice(0, 2)).toEqual([
    "a",
    ["work"],
  ]);
  expect(insert).not.toHaveBeenCalled();
  expect(calendar.create).not.toHaveBeenCalled();
});

it("does not create or invite while reviewing, and sends one invitation on explicit confirmation", async () => {
  await open();
  fireEvent.click(document.querySelector('[aria-pressed="true"]')!);
  fireEvent.click(screen.getByText("Review invitation"));
  expect(calendar.create).not.toHaveBeenCalled();
  expect(calendar.sendInvites).not.toHaveBeenCalled();
  const button = screen.getByText("Send invitation");
  fireEvent.click(button);
  fireEvent.click(button);
  await screen.findByText("Invitation sent.");
  expect(calendar.create).toHaveBeenCalledTimes(1);
  expect(calendar.create.mock.calls[0][0].attendees).toEqual([
    "sam@example.org",
  ]);
  expect(calendar.sendInvites).toHaveBeenCalledExactlyOnceWith(42);
});
