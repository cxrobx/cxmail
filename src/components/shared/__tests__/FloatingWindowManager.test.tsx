import { act, render, screen } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import FloatingWindowManager from "@/components/shared/FloatingWindowManager";
import { useWindowStore } from "@/stores/windowStore";

vi.mock("@/components/mail/FloatingEmailView", () => ({ default: () => null }));
vi.mock("@/components/mail/ComposeModal", () => ({
  default: ({ draftGone }: { draftGone?: boolean }) => <div>{draftGone ? "saves a new draft" : "saves over the draft"}</div>,
}));

beforeEach(() => useWindowStore.setState({ windows: [] }));

// Its text was kept while it was minimized, and the draft it came from wasn't.
it("tells a compose window that its draft is gone, also when it comes back from the bar", () => {
  const store = useWindowStore.getState();
  const id = store.openWindow({
    type: "compose",
    title: "Plan",
    props: { accountId: "a", draftContext: { accountId: "a", folder: "Drafts", uid: 7 } },
  });
  render(<FloatingWindowManager />);
  expect(screen.getByText("saves over the draft")).toBeTruthy();
  act(() => {
    store.minimizeWindow(id);
    store.forgetDrafts("a", "Drafts");
  });
  act(() => store.restoreWindow(id));
  expect(screen.getByText("saves a new draft")).toBeTruthy();
});
