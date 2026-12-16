import { act, render, screen, fireEvent, within } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { useMailStore } from "@/stores/mailStore";
import { useAccountStore } from "@/stores/accountStore";
import { useMailPreferences } from "@/stores/mailPreferences";
import { api } from "@/lib/tauri";
import type { Account } from "@/types/email";
import CategoryTabs from "../CategoryTabs";

vi.mock("@/lib/tauri", () => ({
  api: { categories: { getCounts: vi.fn(async () => ({ primary: 3 })) } },
}));
vi.mock("../RulesManager", () => ({ default: () => null }));
const accounts = () =>
  within(screen.getByRole("group", { name: "Inbox accounts" }));
const tab = (name: string) => accounts().getByRole("button", { name });
const account = (
  id: string,
  display_name: string,
  group_name: string | null = null,
  hidden = false,
) =>
  ({
    id,
    display_name,
    group_name,
    email: id + "@example.org",
    hidden_from_aggregates: hidden,
  }) as Account;
const fixture = [
  account("work", "CX Ventures"),
  account("events", "Events", "Outreach"),
  account("me", "Personal"),
  account("press", "Press", "Outreach"),
  account("vault", "Private", "Outreach", true),
];
beforeEach(() => {
  vi.clearAllMocks();
  useMailStore.setState({ ...useMailStore.getInitialState() });
  useAccountStore.setState({ accounts: fixture });
  useMailPreferences.setState({ inboxTabs: "groups" });
});
it("goes straight to a combined inbox, then an individual member without dropping filters", async () => {
  render(<CategoryTabs />);
  expect(accounts().queryByText("Press")).toBeNull();
  fireEvent.click(screen.getByText("Unread"));
  fireEvent.click(tab("Outreach"));
  expect(useMailStore.getState()).toMatchObject({
    isUnifiedInbox: true,
    selectedAccountGroup: "Outreach",
    selectedCategory: "primary",
    filterUnread: true,
  });
  expect(api.categories.getCounts).toHaveBeenLastCalledWith(null, [
    "events",
    "press",
  ]);
  fireEvent.click(tab("Show Outreach accounts"));
  expect(tab("Outreach")).toHaveAttribute("aria-pressed", "true");
  fireEvent.click(tab("Press"));
  expect(useMailStore.getState()).toMatchObject({
    isUnifiedInbox: false,
    selectedAccountId: "press",
    selectedFolder: "INBOX",
    selectedAccountGroup: null,
    filterUnread: true,
  });
  expect(tab("Press")).toHaveAttribute("aria-pressed", "true");
  fireEvent.click(tab("Hide Outreach accounts"));
  expect(tab("Outreach")).toHaveAttribute("aria-pressed", "true");
  fireEvent.click(tab("All"));
  expect(useMailStore.getState().selectedAccountGroup).toBeNull();
  expect(useMailStore.getState().filterUnread).toBe(true);
  fireEvent.click(
    within(screen.getByRole("group", { name: "Mail filters" })).getByText(
      "All",
    ),
  );
  expect(useMailStore.getState()).toMatchObject({
    filterUnread: false,
    selectedCategory: null,
  });
  await act(async () => {});
});
it("respects the saved individual layout, disambiguates matching names, and reflects sidebar selection", async () => {
  useMailPreferences.setState({ inboxTabs: "accounts" });
  useAccountStore.setState({
    accounts: [...fixture, account("other", "Press")],
  });
  render(<CategoryTabs />);
  expect(accounts().queryByText("Outreach")).toBeNull();
  const first = tab("press@example.org");
  first.focus();
  fireEvent.keyDown(first, { key: "End" });
  expect(tab("other@example.org")).toHaveFocus();
  act(() => useMailStore.getState().setSelectedFolder("INBOX", "events"));
  act(() => useMailPreferences.setState({ inboxTabs: "groups" }));
  expect(tab("Events")).toHaveAttribute("aria-pressed", "true");
  expect(tab("Hide Outreach accounts")).toHaveAttribute(
    "aria-expanded",
    "true",
  );
  await act(async () => {});
});
it("does not query all categories for a group whose accounts are all hidden", async () => {
  useAccountStore.setState({ accounts: [fixture[4]] });
  render(<CategoryTabs />);
  vi.mocked(api.categories.getCounts).mockClear();
  fireEvent.click(tab("Outreach"));
  expect(api.categories.getCounts).not.toHaveBeenCalled();
  fireEvent.click(tab("Show Outreach accounts"));
  fireEvent.click(tab("Private"));
  expect(api.categories.getCounts).toHaveBeenCalledWith("vault", undefined);
  await act(async () => {});
});
