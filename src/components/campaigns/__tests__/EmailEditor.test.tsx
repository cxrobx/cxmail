import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import EmailEditor, { SuggestedEdits, checkSentence, fillParts, partLabel } from "../EmailEditor";
import { api } from "@/lib/tauri";
import type { CampaignEmail } from "@/types/campaigns";

vi.mock("@/lib/tauri", () => ({
  api: { campaigns: { openEmail: vi.fn(), saveEmail: vi.fn(), discardEdit: vi.fn() } },
}));
const calls = vi.mocked(api.campaigns);

const WORDS = "ab".repeat(32);
const NEW_WORDS = "cd".repeat(32);
const SEEN_LATER = "34".repeat(32);
let nextId = 1;
const seen = () => String(nextId).padStart(64, "0");
const email = (over: Partial<CampaignEmail> = {}): CampaignEmail => ({
  campaign_id: "cmp_1",
  campaign_name: "Harbor",
  recipient_id: nextId,
  email: "ana@harbor.example",
  approved: true,
  blocked: null,
  parts: [
    { name: "first_name", value: "Ana", single_line: true },
    { name: "line", value: "Your pier.", single_line: false },
  ],
  steps: [
    { step_order: 1, subject: "Hello {{first_name}}", body: "Hi {{first_name}},\n\n{{line}}" },
    { step_order: 2, subject: null, body: "Still {{line}}" },
  ],
  content_sha256: WORDS,
  revision: seen(),
  check: { state: "passed", reasons: [] },
  suggestion: null,
  ...over,
});
const suggestion = (over = {}) => ({
  parts: { first_name: "Ana", line: "Your new pier." },
  suggested_by: "mcp",
  created_at: "2026-12-24T18:00:00Z",
  stale: false,
  check: { state: "held", reasons: ["it asks for two things"] },
  ...over,
});
const show = async (e: CampaignEmail) => {
  calls.openEmail.mockResolvedValue(e);
  const onClose = vi.fn();
  const onSaved = vi.fn();
  const view = render(
    <EmailEditor campaignId="cmp_1" recipientId={e.recipient_id} onClose={onClose} onSaved={onSaved} />,
  );
  await screen.findByText(/The whole email/);
  return { onClose, onSaved, ...view };
};
const type = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } });
const button = (name: string | RegExp) => screen.getByRole("button", { name }) as HTMLButtonElement;

beforeEach(() => {
  vi.clearAllMocks();
  nextId += 1;
});

describe("one email", () => {
  it("fills placeholders once and names the parts in words", () => {
    expect(fillParts("{{a}} {{ b }} {{c}}", { a: "$& {{b}}", b: " x " })).toBe("$& {{b}} x {{c}}");
    const whole = email({
      parts: [],
      steps: [
        { step_order: 1, subject: "{{subject}}", body: "{{opener}}" },
        { step_order: 2, subject: null, body: "{{followup}}" },
      ],
    });
    expect(["subject", "opener", "followup", "gift_url"].map((n) => partLabel(whole, n))).toEqual([
      "Subject",
      "First email",
      "Follow-up",
      "Gift link",
    ]);
    expect(checkSentence({ state: "unchecked", reasons: [] })).toBe("Not checked yet. It won’t send until it is.");
    expect(checkSentence({ state: "allowed", reasons: ["too long"] })).toBe("You chose to send this anyway. Too long.");
    expect(checkSentence(null)).toBe("");
  });

  it("shows the whole email while typing and saves exactly those words", async () => {
    const { onSaved } = await show(email());
    expect(screen.getByText("Re: Hello Ana")).toBeTruthy();
    type("First name", "Bo");
    expect(screen.getByText("Re: Hello Bo")).toBeTruthy();
    type("First name", "Ana");
    expect(button("Save").disabled).toBe(true);
    type("Line", " Your pier. ");
    expect(button("Save").disabled).toBe(true);
    expect(screen.getByRole("status").textContent).toBe("Passed the email check.");
    type("Line", "Your dock.");
    expect(screen.queryByRole("status")).toBeNull();
    expect(screen.getByText(/Hi Ana,\s+Your dock\./)).toBeTruthy();
    calls.saveEmail.mockRejectedValueOnce("fingerprint_mismatch: this email changed since you opened it. Open it again.");
    fireEvent.click(button("Save"));
    expect((await screen.findByRole("alert")).textContent).toBe("This email changed since you opened it. Open it again.");
    expect((screen.getByLabelText("Line") as HTMLTextAreaElement).value).toBe("Your dock.");
    expect(onSaved).not.toHaveBeenCalled();

    calls.saveEmail.mockResolvedValueOnce(
      email({
        content_sha256: NEW_WORDS,
        revision: SEEN_LATER,
        parts: [{ name: "line", value: "Your dock.", single_line: false }],
        check: { state: "held", reasons: ["the subject is too long"] },
      }),
    );
    fireEvent.click(button("Save"));
    expect(button("Saving and checking…").disabled).toBe(true);
    await waitFor(() =>
      expect(screen.getByRole("status").textContent).toBe(
        "Saved. Held by the email check, so it won’t send. The subject is too long.",
      ),
    );
    expect(calls.saveEmail).toHaveBeenLastCalledWith({
      campaign_id: "cmp_1",
      recipient_id: nextId,
      revision: seen(),
      parts: { first_name: "Ana", line: "Your dock." },
    });
    expect(onSaved).toHaveBeenCalledTimes(1);
    expect(button("Save").disabled).toBe(true);
  });

  it("keeps typed text after leaving, unless the email changed", async () => {
    const first = await show(email());
    type("Line", "Half typed");
    fireEvent.click(button("Back to campaign"));
    expect(first.onClose).toHaveBeenCalled();
    first.unmount();
    const again = await show(email());
    expect((screen.getByLabelText("Line") as HTMLTextAreaElement).value).toBe("Half typed");
    again.unmount();
    await show(email({ revision: SEEN_LATER }));
    expect((screen.getByLabelText("Line") as HTMLTextAreaElement).value).toBe("Your pier.");
  });

  it("puts a suggested edit next to the current words and takes a decision", async () => {
    calls.saveEmail.mockResolvedValue(email());
    calls.discardEdit.mockResolvedValue(email());
    const e = email({ suggestion: suggestion() });
    const first = await show(e);
    const change = within(screen.getByRole("group", { name: "Line" }));
    expect(change.getByText("Your pier.")).toBeTruthy();
    expect(change.getByText("Your new pier.")).toBeTruthy();
    expect(screen.queryByRole("group", { name: "First name" })).toBeNull();
    expect(screen.getByText(/It asks for two things/)).toBeTruthy();
    expect(screen.getByText(/Hi Ana,\s+Your new pier\./)).toBeTruthy();
    fireEvent.click(button("Use this"));
    await screen.findByText(/^Saved\./);
    expect(calls.saveEmail).toHaveBeenLastCalledWith(
      expect.objectContaining({ revision: seen(), parts: e.suggestion!.parts }),
    );
    first.unmount();

    const second = await show(e);
    fireEvent.click(button("Discard"));
    await screen.findByText(/Suggestion discarded/);
    expect(calls.discardEdit).toHaveBeenCalledWith("cmp_1", nextId, seen());
    second.unmount();

    await show(e);
    fireEvent.click(button("Change it"));
    expect(screen.getByText("Saving your version replaces the suggested edit.")).toBeTruthy();
    type("Line", "Your pier.");
    expect(button("Save").disabled).toBe(true);
    fireEvent.click(button("Back to suggestion"));
    expect(button("Use this").disabled).toBe(false);
    fireEvent.click(button("Change it"));
    type("Line", "My pier.");
    fireEvent.click(button("Save"));
    await waitFor(() => expect(calls.saveEmail).toHaveBeenCalledTimes(2));
    expect(calls.saveEmail).toHaveBeenLastCalledWith(
      expect.objectContaining({ revision: seen(), parts: { first_name: "Ana", line: "My pier." } }),
    );
  });

  it("only lets an out-of-date suggestion be discarded or replaced", async () => {
    calls.discardEdit.mockResolvedValue(email());
    await show(email({ suggestion: suggestion({ stale: true, check: null }) }));
    expect(screen.getByText(/that suggestion can’t be used/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Use this" })).toBeNull();
    expect((screen.getByLabelText("Line") as HTMLTextAreaElement).value).toBe("Your pier.");
    fireEvent.click(button("Discard"));
    await waitFor(() => expect(calls.discardEdit).toHaveBeenCalledWith("cmp_1", nextId, seen()));
  });

  it("never puts a second Re: in front of a subject that has one", async () => {
    const base = email();
    await show({ ...base, steps: [{ ...base.steps[0], subject: "RE: {{first_name}}" }, base.steps[1]] });
    expect(screen.getAllByText("RE: Ana")).toHaveLength(2);
    expect(screen.queryByText(/^Re: /)).toBeNull();
  });

  it("shows an email that can't be edited without fields", async () => {
    await show(email({ blocked: "Their first email has already gone out, so it can’t be edited." }));
    expect(screen.getByText(/already gone out/)).toBeTruthy();
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(screen.queryByRole("button", { name: "Save" })).toBeNull();
  });

  it("lists suggested edits", () => {
    const onOpen = vi.fn();
    const row = { recipient_id: 7, email: "ana@harbor.example", subject: "Hello", created_at: "", stale: false, check: null };
    const { container, rerender } = render(<SuggestedEdits edits={[]} onOpen={onOpen} />);
    expect(container.innerHTML).toBe("");
    rerender(<SuggestedEdits edits={[row, { ...row, recipient_id: 8, email: "bo@harbor.example", subject: "", stale: true }]} onOpen={onOpen} />);
    expect(screen.getByText(/2 emails wait for you/)).toBeTruthy();
    expect(screen.getByText("Out of date")).toBeTruthy();
    fireEvent.click(button("Review the edit to bo@harbor.example"));
    expect(onOpen).toHaveBeenCalledWith(8);
  });
});
