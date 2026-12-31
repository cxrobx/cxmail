import { render, screen, fireEvent, waitFor, within } from "@testing-library/react";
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
        lessons: [],
        changed_emails: 0,
        rounds: null,
      })),
      learnFromEdits: vi.fn(async () => ({ extracted: 0, activated: 0 })),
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
      suggestion: false,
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

it("lists suggestions apart from rules and moves an entry between them", async () => {
  const rule = { id: 1, recipient: "", text: "No em-dashes", suggestion: false };
  const taste = { id: 2, recipient: "", text: "Short is often best", suggestion: true };
  vi.mocked(api.ai.writingVoice).mockResolvedValue({
    sample_count: 0,
    excluded: false,
    exclusions: [],
    rules: [rule, taste],
    model: null,
    lessons: [{ id: 7, text: "Often closes warmly", recipient: "", emails: 6, contacts: 3 }],
    changed_emails: 9,
    rounds: [1.2, 2.4],
  });
  useAccountStore.setState({
    accounts: [{ id: "a", email: "a@example.org" }] as Account[],
  });
  render(<WritingVoice />);
  const suggestions = (await screen.findByText("Style suggestions")).parentElement!;
  const rules = screen.getByText("Pinned writing rules").parentElement!;
  expect(within(suggestions).getByText(taste.text)).toBeTruthy();
  expect(within(suggestions).queryByText(rule.text)).toBeNull();
  expect(within(rules).getByText(rule.text)).toBeTruthy();
  expect(within(rules).queryByText(taste.text)).toBeNull();

  const saved = async (op: object) => {
    await waitFor(() => expect(api.ai.writingVoice).toHaveBeenCalledWith("a", "", op));
    await waitFor(() => expect(screen.queryByText("Updating…")).toBeNull());
  };
  fireEvent.click(within(suggestions).getByText("Make it a rule"));
  await saved({ kind: "move", id: 2, suggestion: false });
  fireEvent.click(within(rules).getByText("Make it a suggestion"));
  await saved({ kind: "move", id: 1, suggestion: true });
  const input = screen.getByLabelText("New style suggestion") as HTMLInputElement;
  fireEvent.change(input, { target: { value: "Plain words" } });
  fireEvent.click(within(suggestions).getByText("Add"));
  await saved({ kind: "pin", text: "Plain words", suggestion: true });
  expect(input.value).toBe("");

  // A noticed pattern sits apart from both lists until it's answered, and
  // looking for more is the only thing here that calls the provider.
  expect(within(suggestions).queryByText("Often closes warmly")).toBeNull();
  expect(screen.getByText("6 emails, 3 people")).toBeTruthy();
  expect(screen.getByText(/1\.2 lately, 2\.4 before/)).toBeTruthy();
  expect(api.ai.learnFromEdits).not.toHaveBeenCalled();
  fireEvent.click(screen.getByText("Keep as a suggestion"));
  await saved({ kind: "lesson", id: 7, keep: true });
  fireEvent.click(screen.getByText("Dismiss"));
  await saved({ kind: "lesson", id: 7, keep: false });
  fireEvent.click(screen.getByText("Look for patterns (9 emails)"));
  expect(await screen.findByText("Nothing repeats often enough yet.")).toBeTruthy();
  expect(api.ai.learnFromEdits).toHaveBeenCalledWith("a");
});
