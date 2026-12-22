import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { api, type AccountShareStatus } from "@/lib/tauri";
import AccountShareSection from "../AccountShareSection";

vi.mock("@/lib/tauri", () => ({
  api: {
    accountShare: { status: vi.fn(), turnOn: vi.fn(), turnOff: vi.fn(), send: vi.fn() },
    system: { logClientError: vi.fn() },
  },
}));
let changed = () => {};
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (_: string, handler: () => void) => {
    changed = handler;
    return () => {};
  }),
}));

const share = vi.mocked(api.accountShare);
const status = (over: Partial<AccountShareStatus>): AccountShareStatus => ({
  state: "on", check_code: "k7m2qd", heard_at: null, accounts: [], log: [], ...over,
});

async function show(over: Partial<AccountShareStatus>) {
  share.status.mockResolvedValue(status(over));
  render(<AccountShareSection />);
  await act(async () => {});
}

describe("AccountShareSection", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    share.turnOn.mockResolvedValue(undefined);
    share.turnOff.mockResolvedValue(undefined);
    share.send.mockResolvedValue(undefined);
  });

  it("is off with nothing to press until a key arrives", async () => {
    await show({ state: "unpaired", check_code: null });
    expect(screen.getByText(/no pairing key yet/)).toBeInTheDocument();
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("shows the code to compare before turning on", async () => {
    await show({ state: "ready", accounts: [{ email: "dana@kestrel.example", can_send: true }] });
    expect(screen.getByTestId("check-code")).toHaveTextContent("k7m2qd");
    expect(screen.queryByText("dana@kestrel.example")).toBeNull();
    share.status.mockResolvedValue(status({}));
    await userEvent.click(screen.getByRole("button", { name: "Turn on" }));
    // The code that was on screen goes along, so another key can't slip in.
    expect(share.turnOn.mock.calls).toEqual([["k7m2qd"]]);
    expect(await screen.findByRole("button", { name: "Turn off" })).toBeInTheDocument();
  });

  it("turns off", async () => {
    await show({});
    await userEvent.click(screen.getByRole("button", { name: "Turn off" }));
    expect(share.turnOff).toHaveBeenCalledOnce();
  });

  it("sends the account whose button was pressed, and says what happened", async () => {
    await show({
      accounts: [{ email: "Dana@kestrel.example", can_send: true }, { email: "lee@outlook.example", can_send: false }],
      log: [
        { email: "dana@kestrel.example", event: "other:added", at: 1_800_000_000 },
        // Hidden here, so not in the list, but it was repaired.
        { email: "c.r@getkestrel.example", event: "repaired", at: 1_800_000_000 },
      ],
    });
    const [dana, lee, hidden] = screen.getAllByRole("listitem");
    expect(dana).toHaveTextContent("Added to your other Mac");
    expect(lee).toHaveTextContent("can't be shared");
    expect(within(lee).queryByRole("button")).toBeNull();
    expect(hidden).toHaveTextContent("Signed in again from your other Mac");
    expect(within(hidden).queryByRole("button")).toBeNull();
    await userEvent.click(within(dana).getByRole("button"));
    expect(share.send.mock.calls).toEqual([["Dana@kestrel.example"]]);
  });

  it("shows a refusal, and keys that don't match", async () => {
    share.send.mockRejectedValue("There is no sign-in for dana@kestrel.example on this Mac.");
    await show({
      accounts: [{ email: "dana@kestrel.example", can_send: true }],
      log: [{ email: "", event: "unopened", at: 1_800_000_000 }],
    });
    expect(screen.getByText(/couldn't be opened with this Mac's key/)).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: /Send dana/ }));
    expect(screen.getByRole("alert")).toHaveTextContent("There is no sign-in");
  });

  it("updates itself when something arrives", async () => {
    await show({ accounts: [{ email: "dana@kestrel.example", can_send: true }] });
    share.status.mockResolvedValue(status({
      accounts: [{ email: "dana@kestrel.example", can_send: true }],
      log: [{ email: "dana@kestrel.example", event: "repaired", at: 1_800_000_000 }],
    }));
    await act(async () => changed());
    expect(screen.getByRole("listitem")).toHaveTextContent("Signed in again");
  });
});
