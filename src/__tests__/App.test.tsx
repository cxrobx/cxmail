import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, render, screen } from "@testing-library/react";
import { api } from "@/lib/tauri";
import type { Account } from "@/types/email";
import { useAccountStore } from "@/stores/accountStore";
import App from "../App";

vi.mock("@/lib/tauri", () => ({
  api: {
    accounts: { list: vi.fn(async () => []) },
    messages: { fetch: vi.fn(async () => ({ messages: [] })), fetchUnifiedInbox: vi.fn(async () => ({ messages: [] })) },
    inboxGroups: { list: vi.fn(async () => []) },
  },
}));
vi.mock("@/hooks/useQuickAskSelection", () => ({ useQuickAskSelection: () => {} }));
vi.mock("@/components/accounts/AccountSetup", () => ({ default: () => <p>first run</p> }));
vi.mock("@/components/layout/AppLayout", () => ({ default: () => <p>mail</p> }));
const handlers = new Map<string, () => void>();
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (event: string, handler: () => void) => {
    handlers.set(event, handler);
    return () => handlers.delete(event);
  }),
}));

describe("App", () => {
  beforeEach(() => useAccountStore.getState().setAccounts([]));

  it("opens the mail when the first account comes from the other Mac", async () => {
    render(<App />);
    await act(async () => {});
    expect(screen.getByText("first run")).toBeInTheDocument();
    vi.mocked(api.accounts.list).mockResolvedValue([{ id: "a", email: "dana@kestrel.example" } as Account]);
    await act(async () => handlers.get("account-share-changed")?.());
    expect(screen.getByText("mail")).toBeInTheDocument();
    // AppLayout has its own from here on.
    expect(handlers.has("account-share-changed")).toBe(false);
  });
});
