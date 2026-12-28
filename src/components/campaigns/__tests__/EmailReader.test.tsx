import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import EmailReader, { partLabel } from "../EmailReader";
import { useEmailDrafts } from "../emailDrafts";
import { api } from "@/lib/tauri";
import type { CampaignDetail, CampaignEmail, CampaignPlan, CheckedEmail } from "@/types/campaigns";

vi.mock("@/lib/tauri", () => ({
  api: {
    campaigns: {
      openEmail: vi.fn(),
      saveEmail: vi.fn(),
      discardEdit: vi.fn(),
      sendAnyway: vi.fn(),
      leaveOut: vi.fn(),
      removeRecipients: vi.fn(),
    },
  },
}));
const calls = vi.mocked(api.campaigns);

const SEEN = "ab".repeat(32);
const SEEN_LATER = "cd".repeat(32);
const SENT_AS = "ef".repeat(32);
const email = (over: Partial<CampaignEmail> = {}): CampaignEmail => ({
  campaign_id: "cmp_1",
  campaign_name: "Harbor",
  recipient_id: 7,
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
  ending: "Reply “no thanks” to stop.",
  content_sha256: SENT_AS,
  revision: SEEN,
  check: { state: "passed", reasons: [] },
  suggestion: null,
  ...over,
});
const suggestion = (over = {}) => ({
  parts: { first_name: "Ana", line: "Your new pier." },
  suggested_by: "mcp",
  created_at: "2026-12-24T18:00:00Z",
  reason: "Names the new pier.",
  stale: false,
  check: { state: "passed", reasons: [] },
  ...over,
});
const held: CheckedEmail = {
  recipient_id: 7,
  email: "ana@harbor.example",
  subject: "Hello Ana",
  state: "held",
  reasons: ["it asks for two things"],
  content_sha256: SENT_AS,
  can_allow: true,
};
const recipient = { id: 7, email: "ana@harbor.example", slots: {}, status: "pending", steps_sent: 0, approved_at: null } as never;
const detail = (over = {}) =>
  ({
    summary: { id: "cmp_1", status: "approved", step_count: 2, start_date: null, window_days: "1,2,3,4,5", counts: { pending: 4 }, ...over },
    steps: [{ step_order: 1, delay_days: 0 }, { step_order: 2, delay_days: 3 }],
    recipients: [recipient],
    steps_sha256: "s",
    list_sha256: "l",
  }) as unknown as CampaignDetail;

const show = async (e: CampaignEmail, props: Partial<Parameters<typeof EmailReader>[0]> = {}) => {
  calls.openEmail.mockResolvedValue(e);
  const on = { onCurrent: vi.fn(), onNext: vi.fn(), onChanged: vi.fn(), onLeft: vi.fn(), onOpenReply: vi.fn() };
  const view = render(
    <EmailReader detail={detail()} recipient={recipient} name="Harbor Pier" plan={null} release={null} remote={false} position={null} {...on} {...props} />,
  );
  await screen.findByRole("article", { name: "First email" });
  return { ...on, ...view, on };
};
const button = (name: string | RegExp) => screen.getByRole("button", { name }) as HTMLButtonElement;
const none = (name: string | RegExp) => expect(screen.queryByRole("button", { name })).toBeNull();
const letter = (name: string | RegExp = "First email") => screen.getByRole("article", { name }).textContent;
const type = (label: string, value: string) => fireEvent.change(screen.getByLabelText(label), { target: { value } });
const dialog = async () => within(await screen.findByRole("dialog"));

beforeEach(() => {
  vi.resetAllMocks();
  useEmailDrafts.setState({ drafts: [] });
});

describe("reading an email", () => {
  it("shows both emails as they arrive, with how they end", async () => {
    await show(email(), { position: { index: 0, total: 2 } });
    expect(letter()).toBe("Hello AnaHi Ana,\n\nYour pier.Reply “no thanks” to stop.");
    expect(letter("Follow-up, 3 days later")).toContain("Re: Hello Ana");
    expect(screen.getByText("Email 1 of 2")).toBeTruthy();
    expect(button("Next email")).toBeTruthy();
    none("Use this");
  });

  it("names the parts in words", () => {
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
    none("Edit");
    expect(screen.queryByRole("textbox")).toBeNull();
  });

  it("offers a retry when the email can't be read", async () => {
    calls.openEmail.mockRejectedValueOnce("No answer from studio.");
    const view = { onCurrent: vi.fn(), onNext: vi.fn(), onChanged: vi.fn(), onLeft: vi.fn(), onOpenReply: vi.fn() };
    render(<EmailReader detail={detail()} recipient={recipient} name="Harbor Pier" plan={null} release={null} remote={false} position={null} {...view} />);
    expect((await screen.findByRole("alert")).textContent).toBe("No answer from studio.");
    calls.openEmail.mockResolvedValue(email());
    fireEvent.click(button("Try again"));
    await screen.findByRole("article", { name: "First email" });
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("shows waiting wording in place of the stored email and lets nobody edit it", async () => {
    const plan = {
      staged: false,
      delay_days: 4,
      assignments: [{ id: 7, variant: "Plain", subject: "Planned", opener: "Planned first", followup: "Planned second", followup_subject: "Re: Planned" }],
    } as unknown as CampaignPlan;
    const view = await show(email({ suggestion: suggestion() }), { plan });
    expect(letter()).toContain("Planned first");
    // The suggestion is about the words it replaces, so it waits with those.
    none("Use this");
    expect(screen.queryByRole("note")).toBeNull();
    expect(screen.queryByText(/Your (new )?pier/)).toBeNull();
    // An approved campaign keeps sending the earlier words, so they can be read too.
    fireEvent.click(button("Show what sends now"));
    expect(letter()).toContain("Your new pier.");
    expect(button("Use this")).toBeTruthy();
    // Taking somebody out now would stop the plan from being approved.
    fireEvent.click(button("Don’t use it"));
    expect((await dialog()).queryByRole("button", { name: /Leave .* out|Write my own/ })).toBeNull();
    fireEvent.click((await dialog()).getByRole("button", { name: /Decide later/ }));
    fireEvent.click(button("Show the old email"));
    expect(letter()).toContain("Your pier.");
    fireEvent.click(button("Show the suggested email"));
    fireEvent.click(button("Show the new wording"));
    expect(letter()).toContain("Planned first");
    none("Edit");
    none("Leave out");
    none("Use this");

    // Applied wording is simply what the email says, so it's edited like any other.
    view.rerender(
      <EmailReader detail={detail()} recipient={recipient} name="Harbor Pier" plan={{ ...plan, staged: true }} release={null} remote={false} position={null} {...view.on} />,
    );
    expect(letter()).toContain("Your new pier.");
    expect(button("Use this")).toBeTruthy();
  });

  it("releases the words on screen, not the ones a plan is about to bring", async () => {
    calls.sendAnyway.mockResolvedValue(detail());
    const plan = {
      staged: false,
      delay_days: 4,
      assignments: [{ id: 7, variant: "Plain", subject: "Planned", opener: "Planned first", followup: "Planned second", followup_subject: "Re: Planned" }],
    } as unknown as CampaignPlan;
    const NEW_WORDS = "12".repeat(32);
    await show(email({ check: { state: "held", reasons: ["it asks for two things"] } }), {
      plan,
      release: { ...held, content_sha256: NEW_WORDS },
      releaseNow: held,
    });
    const send = async () => {
      fireEvent.click(button("Choose what to do"));
      fireEvent.click((await dialog()).getByRole("button", { name: /Send it anyway/ }));
      fireEvent.click((await dialog()).getByRole("button", { name: "Send anyway" }));
      await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    };
    await send();
    expect(calls.sendAnyway).toHaveBeenLastCalledWith("cmp_1", 7, NEW_WORDS);
    fireEvent.click(button("Show what sends now"));
    await waitFor(() => expect(button("Choose what to do").disabled).toBe(false));
    await send();
    expect(calls.sendAnyway).toHaveBeenLastCalledWith("cmp_1", 7, SENT_AS);
  });

  it("never says a running campaign's person gets nothing while only the new wording is held", async () => {
    const plan = { staged: false, assignments: [{ id: 7, variant: "Plain", subject: "P", opener: "Planned first", followup: "F", followup_subject: "Re: P" }] } as unknown as CampaignPlan;
    const view = await show(email(), { plan, release: held });
    expect(screen.getByText(/The earlier email can still go out/)).toBeTruthy();
    expect(screen.queryByText(/gets nothing/)).toBeNull();
    const paused = detail({ status: "paused" });
    view.rerender(<EmailReader detail={paused} recipient={recipient} name="Harbor Pier" plan={plan} release={held} remote={false} position={null} {...view.on} />);
    expect(screen.getByText("Harbor Pier gets nothing until you choose.")).toBeTruthy();
  });

  it("keeps showing what somebody types when new wording arrives", async () => {
    const plan = {
      staged: false,
      delay_days: 4,
      assignments: [{ id: 7, variant: "Plain", subject: "Planned", opener: "Planned first", followup: "Planned second", followup_subject: "Re: Planned" }],
    } as unknown as CampaignPlan;
    const view = await show(email());
    fireEvent.click(button("Edit"));
    type("Line", "Half typed");
    view.rerender(
      <EmailReader detail={detail()} recipient={recipient} name="Harbor Pier" plan={plan} release={null} remote={false} position={null} {...view.on} />,
    );
    expect(letter()).toContain("Half typed");
    fireEvent.click(button("Cancel"));
    await waitFor(() => expect(letter()).toContain("Planned first"));
  });

  it("stops one person's follow-ups only after a question", async () => {
    calls.removeRecipients.mockResolvedValue(1);
    const sent = { ...(recipient as object), status: "active", steps_sent: 1 } as never;
    const performance = { variants: {}, replies: {}, outcomes: {}, assignments: {}, health: null, forecast: {} };
    const props = { recipient: sent, detail: { ...detail(), performance } as unknown as CampaignDetail };
    const { onChanged } = await show(email({ blocked: "Already gone out." }), props);
    fireEvent.click(button("Stop their follow-ups"));
    expect(calls.removeRecipients).not.toHaveBeenCalled();
    fireEvent.click((await dialog()).getByRole("button", { name: "Stop follow-ups" }));
    await waitFor(() => expect(onChanged).toHaveBeenCalled());
    expect(calls.removeRecipients).toHaveBeenCalledWith("cmp_1", ["ana@harbor.example"]);
  });
});

describe("editing an email", () => {
  it("shows the whole email while typing and saves exactly those words", async () => {
    const { onChanged } = await show(email());
    fireEvent.click(button("Edit"));
    type("First name", "Bo");
    expect(screen.getByText("Re: Hello Bo")).toBeTruthy();
    type("First name", "Ana");
    type("Line", " Your pier. ");
    expect(button("Save").disabled, "only spaces changed").toBe(true);
    type("Line", "Your dock.");
    calls.saveEmail.mockRejectedValueOnce("fingerprint_mismatch: this email changed since you opened it. Open it again.");
    fireEvent.click(button("Save"));
    expect((await screen.findByRole("alert")).textContent).toBe("This email changed since you opened it. Open it again.");
    expect((screen.getByLabelText("Line") as HTMLTextAreaElement).value).toBe("Your dock.");
    expect(onChanged).not.toHaveBeenCalled();

    calls.saveEmail.mockResolvedValueOnce(
      email({ revision: SEEN_LATER, check: { state: "held", reasons: ["the subject is too long"] } }),
    );
    fireEvent.click(button("Save"));
    await waitFor(() =>
      expect(screen.getByRole("status").textContent).toBe(
        "Saved. Held by the email check, so it won’t send. The subject is too long.",
      ),
    );
    expect(calls.saveEmail).toHaveBeenLastCalledWith({
      campaign_id: "cmp_1",
      recipient_id: 7,
      revision: SEEN,
      parts: { first_name: "Ana", line: "Your dock." },
    });
    expect(onChanged).toHaveBeenCalledTimes(1);
    expect(useEmailDrafts.getState().drafts).toEqual([]);
  });

  it("keeps typed text after leaving, unless the email changed", async () => {
    const first = await show(email());
    fireEvent.click(button("Edit"));
    type("Line", "Half typed");
    first.unmount();
    const again = await show(email());
    expect((screen.getByLabelText("Line") as HTMLTextAreaElement).value).toBe("Half typed");
    again.unmount();
    await show(email({ revision: SEEN_LATER }));
    expect(screen.queryByLabelText("Line")).toBeNull();
    expect(screen.getByRole("status").textContent).toMatch(/what you had typed was cleared/);
    expect(letter()).toContain("Your pier.");
  });

  it("keeps a space while it is typed", async () => {
    await show(email());
    fireEvent.click(button("Edit"));
    type("Line", "Your pier. ");
    expect((screen.getByLabelText("Line") as HTMLTextAreaElement).value).toBe("Your pier. ");
    expect(button("Save").disabled).toBe(true);
  });

  it("keeps what was typed after a save that was still running", async () => {
    let finish!: (e: CampaignEmail) => void;
    calls.saveEmail.mockImplementation(() => new Promise((done) => (finish = done)));
    const first = await show(email());
    fireEvent.click(button("Edit"));
    type("Line", "One.");
    fireEvent.click(button("Save"));
    first.unmount();
    const again = await show(email());
    type("Line", "Two.");
    const saved = email({ revision: SEEN_LATER, parts: [email().parts[0], { name: "line", value: "One.", single_line: false }] });
    calls.openEmail.mockResolvedValue(saved);
    finish(saved);
    await waitFor(() => expect(useEmailDrafts.getState().drafts[0].seen).toBe(SEEN_LATER));
    expect((screen.getByLabelText("Line") as HTMLTextAreaElement).value).toBe("Two.");
    // The next save goes on top of the first, not on the words before it.
    type("Line", "Two!");
    await waitFor(() => expect(button("Save").disabled).toBe(false));
    fireEvent.click(button("Save"));
    expect(calls.saveEmail).toHaveBeenLastCalledWith(
      expect.objectContaining({ revision: SEEN_LATER, parts: { first_name: "Ana", line: "Two!" } }),
    );
    again.unmount();
  });

  it("keeps text typed while the email was being read again", async () => {
    const view = await show(email());
    fireEvent.click(button("Edit"));
    let finish!: (e: CampaignEmail) => void;
    calls.openEmail.mockImplementation(() => new Promise((done) => (finish = done)));
    view.rerender(
      <EmailReader detail={{ ...detail(), steps_sha256: "s2" } as CampaignDetail} recipient={recipient} name="Harbor Pier" plan={null} release={null} remote={false} position={null} {...view.on} />,
    );
    type("Line", "Typed meanwhile");
    finish(email({ revision: SEEN_LATER }));
    await new Promise((done) => setTimeout(done, 20));
    expect((screen.getByLabelText("Line") as HTMLTextAreaElement).value).toBe("Typed meanwhile");
    // It can't be saved over the newer words either: it still names the ones it was typed on.
    calls.saveEmail.mockRejectedValue("fingerprint_mismatch: this email changed since you opened it.");
    fireEvent.click(button("Save"));
    await screen.findByRole("alert");
    expect(calls.saveEmail).toHaveBeenCalledWith(expect.objectContaining({ revision: SEEN }));
    expect((screen.getByLabelText("Line") as HTMLTextAreaElement).value).toBe("Typed meanwhile");
  });

  it("leaves nothing behind when cancelled", async () => {
    await show(email());
    fireEvent.click(button("Edit"));
    type("Line", "Half typed");
    fireEvent.click(button("Cancel"));
    expect(screen.queryByLabelText("Line")).toBeNull();
    expect(letter()).toContain("Your pier.");
    expect(useEmailDrafts.getState().drafts).toEqual([]);
  });
});

describe("an email that changes while it is open", () => {
  it("isn't current until the new words are read, so nothing can be decided on old ones", async () => {
    const view = await show(email());
    await waitFor(() => expect(view.onCurrent).toHaveBeenLastCalledWith(true));
    let finish!: (e: CampaignEmail) => void;
    calls.openEmail.mockImplementation(() => new Promise((done) => (finish = done)));
    const changed = { ...detail(), steps_sha256: "s2" } as CampaignDetail;
    view.rerender(
      <EmailReader detail={changed} recipient={recipient} name="Harbor Pier" plan={null} release={null} remote={false} position={null} {...view.on} />,
    );
    expect(view.onCurrent).toHaveBeenLastCalledWith(false);
    expect(button("Edit").disabled).toBe(true);
    expect(button("Leave out").disabled).toBe(true);
    finish(email({ revision: SEEN_LATER }));
    await waitFor(() => expect(view.onCurrent).toHaveBeenLastCalledWith(true));
    expect(screen.getByRole("status").textContent).toMatch(/Read it again before you decide/);
  });

  it("is read again when the campaign is, because the mailing address may have changed", async () => {
    const view = await show(email());
    calls.openEmail.mockResolvedValue(email({ ending: "New address" }));
    view.rerender(
      <EmailReader detail={detail()} recipient={recipient} name="Harbor Pier" plan={null} release={null} remote={false} position={null} reads={1} {...view.on} />,
    );
    await waitFor(() => expect(letter()).toContain("New address"));
  });

  it("never releases words that arrived behind an open question", async () => {
    calls.sendAnyway.mockRejectedValue("fingerprint_mismatch: this email changed.");
    const check = { state: "held", reasons: ["it asks for two things"] };
    const view = await show(email({ check }), { release: held });
    fireEvent.click(button("Choose what to do"));
    fireEvent.click((await dialog()).getByRole("button", { name: /Send it anyway/ }));
    calls.openEmail.mockResolvedValue(email({ check, revision: SEEN_LATER, content_sha256: "99".repeat(32) }));
    view.rerender(
      <EmailReader
        detail={{ ...detail(), steps_sha256: "s2" } as CampaignDetail}
        recipient={recipient}
        name="Harbor Pier"
        plan={null}
        release={{ ...held, content_sha256: "99".repeat(32) }}
        remote={false}
        position={null}
        {...view.on}
      />,
    );
    await waitFor(() => expect(calls.openEmail).toHaveBeenCalledTimes(2));
    fireEvent.click((await dialog()).getByRole("button", { name: "Send anyway" }));
    await waitFor(() => expect(calls.sendAnyway).toHaveBeenCalledWith("cmp_1", 7, SENT_AS));
  });
});

describe("leaving out someone whose email is fine", () => {
  it("asks once, then takes them out", async () => {
    calls.leaveOut.mockResolvedValue(email());
    const { onLeft } = await show(email());
    fireEvent.click(button("Leave out"));
    expect((await dialog()).getByText("Leave Harbor Pier out?")).toBeTruthy();
    fireEvent.click((await dialog()).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(calls.leaveOut).not.toHaveBeenCalled();
    fireEvent.click(button("Leave out"));
    fireEvent.click((await dialog()).getByRole("button", { name: "Leave out" }));
    await waitFor(() => expect(onLeft).toHaveBeenCalledTimes(1));
    expect(calls.leaveOut).toHaveBeenCalledWith("cmp_1", 7, SEEN);
    expect(screen.queryByRole("dialog"), "never left busy, even if the campaign can't be read again").toBeNull();
  });

  it("says why when it can't", async () => {
    calls.leaveOut.mockRejectedValue("This person can’t be left out any more.");
    await show(email());
    fireEvent.click(button("Leave out"));
    fireEvent.click((await dialog()).getByRole("button", { name: "Leave out" }));
    expect((await screen.findByRole("alert")).textContent).toBe("This person can’t be left out any more.");
    expect(screen.queryByRole("dialog")).toBeNull();
  });
});

describe("deciding on suggested wording", () => {
  it("marks what is new, says why, and uses exactly what it shows", async () => {
    calls.saveEmail.mockResolvedValue(email({ revision: SEEN_LATER }));
    const { container } = await show(email({ suggestion: suggestion() }));
    expect(screen.getByRole("note").textContent).toBe("Why it changedNames the new pier.Passed the email check.");
    expect([...container.querySelectorAll("mark")].map((m) => m.textContent)).toEqual(["new", "new"]);

    // The old email can't be accepted by mistake: the buttons go with the new one.
    fireEvent.click(button("Show the old email"));
    expect(letter()).toContain("Your pier.");
    none("Use this");
    fireEvent.click(button("Show the suggested email"));
    expect(letter()).toContain("Your new pier.");

    calls.openEmail.mockResolvedValue(email({ revision: SEEN_LATER }));
    fireEvent.click(button("Use this"));
    await waitFor(() =>
      expect(calls.saveEmail).toHaveBeenCalledWith({
        campaign_id: "cmp_1",
        recipient_id: 7,
        revision: SEEN,
        parts: { first_name: "Ana", line: "Your new pier." },
      }),
    );
    expect(await screen.findByText(/This is the email that goes out/)).toBeTruthy();
  });

  it("names what changed when no reason was given", async () => {
    await show(email({ suggestion: suggestion({ reason: null, check: { state: "held", reasons: ["it is too long"] } }) }));
    expect(screen.getByRole("note").textContent).toBe(
      "What changedThe line.Held by the email check, so it won’t send. It is too long.",
    );
  });

  it("asks what happens instead, and keeps the old email", async () => {
    calls.discardEdit.mockResolvedValue(email());
    const { onChanged } = await show(email({ suggestion: suggestion() }));
    fireEvent.click(button("Don’t use it"));
    const first = await dialog();
    expect(first.getByText("What should happen with Harbor Pier?")).toBeTruthy();
    expect(first.queryByRole("button", { name: /Send it anyway/ })).toBeNull();
    fireEvent.click(first.getByRole("button", { name: /Decide later/ }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(calls.discardEdit).not.toHaveBeenCalled();

    fireEvent.click(button("Don’t use it"));
    calls.openEmail.mockResolvedValue(email());
    fireEvent.click((await dialog()).getByRole("button", { name: /Keep the old email/ }));
    await waitFor(() => expect(calls.discardEdit).toHaveBeenCalledWith("cmp_1", 7, SEEN));
    expect(await screen.findByText("Done. The old email stays.")).toBeTruthy();
    expect(onChanged).toHaveBeenCalled();
  });

  it("starts my own version from the new wording", async () => {
    calls.saveEmail.mockResolvedValue(email({ revision: SEEN_LATER }));
    await show(email({ suggestion: suggestion() }));
    fireEvent.click(button("Don’t use it"));
    fireEvent.click((await dialog()).getByRole("button", { name: /Write my own/ }));
    expect((screen.getByLabelText("Line") as HTMLTextAreaElement).value).toBe("Your new pier.");
    type("Line", "My pier.");
    fireEvent.click(button("Save"));
    await waitFor(() =>
      expect(calls.saveEmail).toHaveBeenCalledWith(
        expect.objectContaining({ revision: SEEN, parts: { first_name: "Ana", line: "My pier." } }),
      ),
    );
  });

  it("leaves someone out only after a second question, and says when it fails", async () => {
    calls.leaveOut.mockRejectedValueOnce("fingerprint_mismatch: this email changed since you opened it.").mockResolvedValueOnce(email());
    const { onLeft } = await show(email({ suggestion: suggestion() }));
    fireEvent.click(button("Don’t use it"));
    fireEvent.click((await dialog()).getByRole("button", { name: /Leave Harbor Pier out/ }));
    expect((await dialog()).getByText("Leave Harbor Pier out?")).toBeTruthy();
    expect(calls.leaveOut).not.toHaveBeenCalled();
    fireEvent.click((await dialog()).getByRole("button", { name: "Leave out" }));
    expect((await screen.findByRole("alert")).textContent).toBe("This email changed since you opened it.");
    expect(onLeft).not.toHaveBeenCalled();
    fireEvent.click((await dialog()).getByRole("button", { name: /Leave Harbor Pier out/ }));
    fireEvent.click((await dialog()).getByRole("button", { name: "Leave out" }));
    await waitFor(() => expect(onLeft).toHaveBeenCalledTimes(1));
    expect(calls.leaveOut).toHaveBeenLastCalledWith("cmp_1", 7, SEEN);
  });

  it("never offers an out-of-date suggestion for use", async () => {
    await show(email({ suggestion: suggestion({ stale: true, check: null }) }));
    expect(screen.getByText(/this email has changed since, so it can’t be used/)).toBeTruthy();
    expect(letter()).toContain("Your pier.");
    none("Use this");
    fireEvent.click(button("Choose what to do"));
    fireEvent.click((await dialog()).getByRole("button", { name: /Write my own/ }));
    expect((screen.getByLabelText("Line") as HTMLTextAreaElement).value).toBe("Your pier.");
  });

  it("keeps old wording from being chosen when the check holds it too", async () => {
    await show(email({ check: { state: "held", reasons: ["it is too long"] }, suggestion: suggestion() }), { release: held });
    fireEvent.click(button("Don’t use it"));
    const choices = await dialog();
    expect(choices.getByText("The old email can’t go out. It is too long.")).toBeTruthy();
    expect(choices.queryByRole("button", { name: /Keep the old email/ })).toBeNull();
  });
});

describe("an email the check held", () => {
  it("sends it anyway only after a second question, with the words on screen", async () => {
    calls.sendAnyway.mockResolvedValue(detail());
    const { onChanged } = await show(email({ check: { state: "held", reasons: ["it asks for two things"] } }), { release: held });
    expect(screen.getByText(/Held by the email check, so it won’t send. It asks for two things/)).toBeTruthy();
    none("Edit");
    fireEvent.click(button("Choose what to do"));
    fireEvent.click((await dialog()).getByRole("button", { name: /Send it anyway/ }));
    expect((await dialog()).getByText("Send this email anyway?")).toBeTruthy();
    expect(calls.sendAnyway).not.toHaveBeenCalled();
    fireEvent.click((await dialog()).getByRole("button", { name: "Keep holding" }));
    expect(calls.sendAnyway).not.toHaveBeenCalled();
    fireEvent.click((await dialog()).getByRole("button", { name: /Send it anyway/ }));
    fireEvent.click((await dialog()).getByRole("button", { name: "Send anyway" }));
    await waitFor(() => expect(calls.sendAnyway).toHaveBeenCalledWith("cmp_1", 7, SENT_AS));
    await waitFor(() => expect(onChanged).toHaveBeenCalled());
  });

  it("can send one the check hasn't read, without making that a decision", async () => {
    calls.sendAnyway.mockResolvedValue(detail());
    const release = { ...held, state: "unchecked", reasons: [] };
    await show(email({ check: { state: "unchecked", reasons: [] } }), { release });
    none("Choose what to do");
    expect(button("Edit")).toBeTruthy();
    fireEvent.click(button("Send it without the check"));
    fireEvent.click((await dialog()).getByRole("button", { name: "Send anyway" }));
    await waitFor(() => expect(calls.sendAnyway).toHaveBeenCalledWith("cmp_1", 7, SENT_AS));
  });

  it("asks for nothing once the campaign is finished", async () => {
    await show(email({ blocked: "This campaign is finished.", check: null }), { detail: detail({ status: "completed" }) });
    none("Choose what to do");
    none("Edit");
  });
});
