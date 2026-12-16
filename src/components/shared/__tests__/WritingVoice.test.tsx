import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { api } from "@/lib/tauri";
import { useAccountStore } from "@/stores/accountStore";
import type { Account } from "@/types/email";
import WritingVoice from "../WritingVoice";
import AIWritingMenu from "@/components/mail/AIWritingMenu";
import type { Editor } from "@tiptap/react";

vi.mock("@/lib/tauri", () => ({
  api: {
    ai: {
      getProviderSettings: vi.fn(async () => ({
        provider: "anthropic",
        model: "fixture",
      })),
      writingVoice: vi.fn(async () => ({
        sample_count: 0,
        excluded: false,
        exclusions: [],
        rules: [],
        model: null,
      })),
      getRecipientProfile: vi.fn(),
      refreshRecipientProfile: vi.fn(async () => ({ status: "fresh" })),
      extractVoiceProfile: vi.fn(),
    },
  },
}));

afterEach(() => {
  vi.clearAllMocks();
  useAccountStore.setState({ accounts: [] });
});

it("opens the writing menu without sampling mail and shows scope before extraction", async () => {
  render(
    <AIWritingMenu
      editor={{ isDestroyed: false } as Editor}
      accountId="a"
      firstRecipientEmail="sam@example.org"
      onOpenAssist={vi.fn()}
    />,
  );
  fireEvent.click(screen.getByTitle("AI Writing Assist"));
  expect(api.ai.getRecipientProfile).not.toHaveBeenCalled();
  expect(api.ai.writingVoice).not.toHaveBeenCalled();
  fireEvent.click(screen.getByText("Writing voice"));
  expect(
    await screen.findByText(/16 sent samples.*Anthropic.*fixture/),
  ).toBeTruthy();
  expect(api.ai.refreshRecipientProfile).not.toHaveBeenCalled();
  fireEvent.click(screen.getByText("Build profile"));
  await waitFor(() =>
    expect(api.ai.refreshRecipientProfile).toHaveBeenCalledWith(
      "a",
      "sam@example.org",
    ),
  );
  expect(api.ai.extractVoiceProfile).not.toHaveBeenCalled();
});

it("separates account and contact rules and confirms contact exclusion", async () => {
  useAccountStore.setState({
    accounts: [
      { id: "a", email: "a@example.org" },
      { id: "b", email: "b@example.org" },
    ] as Account[],
  });
  render(<WritingVoice initialAccount="b" />);
  await screen.findByText("Account defaults");
  expect(api.ai.writingVoice).toHaveBeenCalledWith("b", "");
  fireEvent.change(screen.getByLabelText("Contact email"), {
    target: { value: "Sam@example.org" },
  });
  fireEvent.click(screen.getByText("Manage contact"));
  await screen.findByText("Exclude contact");
  fireEvent.change(screen.getByLabelText("New writing rule"), {
    target: { value: "Keep greetings" },
  });
  fireEvent.click(screen.getByText("Pin rule"));
  await waitFor(() =>
    expect(api.ai.writingVoice).toHaveBeenCalledWith("b", "sam@example.org", {
      kind: "pin",
      text: "Keep greetings",
    }),
  );
  fireEvent.click(screen.getByText("Exclude contact"));
  expect(api.ai.writingVoice).not.toHaveBeenCalledWith("b", "sam@example.org", {
    kind: "exclude",
    enabled: true,
  });
  fireEvent.click(screen.getByText("Confirm"));
  await waitFor(() =>
    expect(api.ai.writingVoice).toHaveBeenCalledWith("b", "sam@example.org", {
      kind: "exclude",
      enabled: true,
    }),
  );
});
