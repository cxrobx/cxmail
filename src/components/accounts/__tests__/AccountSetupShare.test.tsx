/**
 * "Also add to my other Mac": the answer goes along with the sign-in it was given
 * for. Rust does the sending (`email/account_share`).
 */
import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import AccountSetup from "@/components/accounts/AccountSetup";
import { useAccountStore } from "@/stores/accountStore";
import { api } from "@/lib/tauri";
import type { Account } from "@/types/email";

vi.mock("@/lib/tauri", () => ({
  api: {
    accountShare: { status: vi.fn() },
    auth: { startOAuth2: vi.fn(), addICloudAccount: vi.fn(), addImapAccount: vi.fn(), discoverMailConfig: vi.fn() },
  },
}));

const listeners = new Map<string, (event: { payload: unknown }) => void>();
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (name: string, handler: (event: { payload: unknown }) => void) => {
    listeners.set(name, handler);
    return () => {};
  }),
}));

const status = vi.mocked(api.accountShare.status);
const auth = vi.mocked(api.auth);
const account = (email: string) => ({ id: email, email, provider: "gmail" }) as Account;

/** The sign-in finishes, some time after the screen was opened. */
async function signedIn(email: string) {
  await act(async () => listeners.get("account-added")!({ payload: account(email) }));
}

async function open(state: string) {
  status.mockResolvedValue({ state } as never);
  render(<AccountSetup />);
  await act(async () => {});
}

const box = () => screen.queryByRole("checkbox", { name: /also add to my other mac/i });

const press = (name: string) => userEvent.click(screen.getByRole("button", { name }));

/** Sign in every way there is, and return the answer each one carried. */
async function answers() {
  await press("Connect Gmail");
  await signedIn("dana@kestrel.example");
  await press("Connect Outlook");
  await signedIn("dana@outlook.example");
  await press("Connect iCloud");
  await userEvent.type(screen.getByLabelText(/icloud email/i), "dana@icloud.example");
  await userEvent.type(screen.getByLabelText(/app-specific password/i), "abcd");
  await press("Connect iCloud");
  await signedIn("dana@icloud.example");
  await press("Other mail account");
  await userEvent.type(screen.getByLabelText("Email Address"), "dana@kestrel.example");
  await userEvent.type(screen.getByLabelText(/password/i), "abcd");
  await press("Connect account");
  return [auth.startOAuth2, auth.addICloudAccount, auth.addImapAccount]
    .flatMap((call) => call.mock.calls as unknown[][])
    .map((args) => args[args.length - 1]);
}

describe("sharing a new sign-in", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    auth.discoverMailConfig.mockResolvedValue({
      imap_host: "imap.kestrel.example", imap_port: 993, imap_security: "implicit",
      smtp_host: "smtp.kestrel.example", smtp_port: 465, smtp_security: "implicit",
    } as never);
    useAccountStore.setState({ accounts: [account("sam@kestrel.example")] });
  });

  it("is ticked, and every kind of sign-in says so", async () => {
    await open("on");
    expect(box()).toBeChecked();
    expect(await answers()).toEqual([true, true, true, true]);
  });

  it("stays unticked on every form, and every kind of sign-in says so", async () => {
    await open("on");
    await userEvent.click(box()!);
    await press("Connect iCloud");
    expect(box()).not.toBeChecked();
    await press("Back");
    await press("Other mail account");
    expect(box()).not.toBeChecked();
    await press("Back");
    expect(await answers()).toEqual([false, false, false, false]);
  });

  it("keeps the answer given when it started, whatever is ticked by the time Google answers", async () => {
    await open("on");
    await userEvent.click(box()!);
    await press("Connect Gmail");
    // Closed, and opened again with a fresh, ticked box.
    cleanup();
    await open("on");
    expect(box()).toBeChecked();
    await signedIn("c.r@getkestrel.example");
    expect(auth.startOAuth2.mock.calls).toEqual([["gmail", false]]);
    expect(Object.keys(api.accountShare)).toEqual(["status"]);
  });

  it.each(["unavailable", "unpaired", "ready"])("has no box and says no while %s", async (state) => {
    await open(state);
    expect(box()).toBeNull();
    await press("Connect Gmail");
    expect(auth.startOAuth2.mock.calls).toEqual([["gmail", false]]);
  });

  it("says no when it can't tell whether sharing is on", async () => {
    status.mockRejectedValue(new Error("no"));
    render(<AccountSetup />);
    await act(async () => {});
    expect(box()).toBeNull();
    await press("Connect Gmail");
    expect(auth.startOAuth2.mock.calls).toEqual([["gmail", false]]);
  });
});
