import { it, expect } from "vitest";
import { openPin, useMailPreferences, type Pin } from "../mailPreferences";
import { useAccountStore } from "../accountStore";
import { useUIStore } from "../uiStore";
import type { Account } from "@/types/email";

it("never silently expands a saved search to a new account in its group", () => {
  const pin: Pin = {
    kind: "search",
    query: "project",
    label: "Project",
    accounts: ["a"],
    group: "Studio",
  };
  const a = { id: "a", group_name: "Studio" } as Account;
  useAccountStore.setState({ accounts: [a] });
  openPin(pin);
  expect(useMailPreferences.getState().pending).toEqual(pin);
  useMailPreferences.setState({ pending: null });
  useAccountStore.setState({ accounts: [a, { ...a, id: "b" }] });
  openPin(pin);
  expect(useMailPreferences.getState().pending).toBeNull();
  expect(
    useUIStore.getState().toasts.some((t) => t.message.includes("scope")),
  ).toBe(true);
});
