import { describe, it, expect, beforeEach, vi } from "vitest";
import { render, screen, waitFor, fireEvent, within } from "@testing-library/react";
import CampaignsView from "@/components/campaigns/CampaignsView";
import { api } from "@/lib/tauri";
import { requestCampaignFocus, takeCampaignFocus } from "@/lib/campaignLink";
import { useUIStore } from "@/stores/uiStore";
import { useEmailDrafts } from "@/components/campaigns/emailDrafts";
import type { CampaignApproval, CampaignChange, CampaignDetail, CampaignEmail, CampaignPreview, CampaignSummary } from "@/types/campaigns";

const STEPS_SHA = "a".repeat(64);
const LIST_SHA = "b".repeat(64);
const TERMS_SHA = "7".repeat(64);

const summaryFixture: CampaignSummary = {
  id: "camp-1",
  name: "Q4 Outreach",
  account_id: "acct-1",
  sender_email: "outreach@try.acme.example",
  sender_is_campaign_account: true,
  status: "draft",
  slots: ["first_name", "company"],
  daily_cap: 30,
  min_gap_seconds: 90,
  max_gap_seconds: 180,
  window_days: "1,2,3,4,5",
  window_start_hour: 8,
  window_end_hour: 18,
  approval_ttl_days: 14,
  needs_reapproval: false,
  reapproval_kind: null,
  pause_reason: null,
  created_by: "mcp",
  created_at: "2026-11-29T10:00:00Z",
  updated_at: "2026-11-29T10:00:00Z",
  step_count: 2,
  counts: {
    total_recipients: 4,
    eligible: 3,
    pending: 3,
    active: 0,
    replied: 0,
    bounced: 0,
    unsubscribed: 0,
    excluded: 1,
    done: 0,
    sends_sent: 0,
    sends_unknown: 0,
    sends_failed: 0,
    sends_today_campaign: 0,
    sends_today_account: 0,
    delta_new_recipients: 0,
    sends_total: 0,
  },
  next_send_at: null,
  latest_approval: null,
};

const detailFixture: CampaignDetail = {
  summary: summaryFixture,
  steps: [
    {
      id: 1,
      campaign_id: "camp-1",
      step_order: 1,
      subject_template: "Quick note for {{company}}",
      body_template: "Hi {{first_name}}, saw {{company}} launched recently.",
      delay_days: 0,
      delay_seconds_override: null,
    },
    {
      id: 2,
      campaign_id: "camp-1",
      step_order: 2,
      subject_template: null,
      body_template: "Following up, {{first_name}}.",
      delay_days: 3,
      delay_seconds_override: null,
    },
  ],
  recipients: [
    {
      id: 1,
      campaign_id: "camp-1",
      email: "alex@beta.example",
      slots: { first_name: "Alex", company: "Beta" },
      status: "pending",
      exclude_reason: null,
      current_step: 0,
      approved_at: null,
      reply_account_id: null,
      reply_folder_name: null,
      reply_message_uid: null,
      reply_thread_root_id: null,
      created_at: "2026-11-29T10:00:00Z",
      updated_at: "2026-11-29T10:00:00Z",
    },
    {
      id: 2,
      campaign_id: "camp-1",
      email: "missing@gamma.example",
      slots: { first_name: "Sam" },
      status: "excluded",
      exclude_reason: "missing_slot:company",
      current_step: 0,
      approved_at: null,
      reply_account_id: null,
      reply_folder_name: null,
      reply_message_uid: null,
      reply_thread_root_id: null,
      created_at: "2026-11-29T10:00:00Z",
      updated_at: "2026-11-29T10:00:00Z",
    },
  ],
  events: [
    {
      id: 1,
      campaign_id: "camp-1",
      event_type: "campaign_created",
      actor: "mcp",
      detail: { steps: 2 },
      created_at: "2026-11-29T10:00:00Z",
    },
  ],
  steps_sha256: STEPS_SHA,
  list_sha256: LIST_SHA,
  terms_sha256: TERMS_SHA,
};

const previewFixture: CampaignPreview = {
  campaign_id: "camp-1",
  campaign_name: "Q4 Outreach",
  status: "draft",
  sender_account_id: "acct-1",
  sender_email: "outreach@try.acme.example",
  sender_display_name: "Acme Team",
  sender_is_campaign_account: true,
  postal_address: "Acme Inc.\n100 Market St\nAustin, TX 78701",
  steps: detailFixture.steps,
  samples: [
    {
      label: "First",
      email: "alex@beta.example",
      slots: { first_name: "Alex", company: "Beta" },
      is_delta_new: false,
      steps: [
        {
          step_order: 1,
          delay_days: 0,
          subject: "Quick note for Beta",
          body_plain:
            "Hi Alex, saw Beta launched recently.\n\n--\nReply \"unsubscribe\" to opt out.\nAcme Inc.\n100 Market St\nAustin, TX 78701",
          body_html: null,
          list_unsubscribe: "<mailto:outreach@try.acme.example?subject=unsubscribe>",
          threaded_reply: false,
        },
      ],
    },
  ],
  eligible_count: 3,
  delta_new_count: 0,
  previously_approved_count: 0,
  excluded_total: 1,
  exclusions: [{ reason: "missing_slot:company", count: 1, emails: ["missing@gamma.example"] }],
  daily_cap: 30,
  sends_today_account: 0,
  min_gap_seconds: 90,
  max_gap_seconds: 180,
  window_days: "1,2,3,4,5",
  window_start_hour: 8,
  window_end_hour: 18,
  approval_ttl_days: 14,
  estimated_expiry: "2026-12-13T10:00:00Z",
  steps_sha256: STEPS_SHA,
  list_sha256: LIST_SHA,
  terms_sha256: TERMS_SHA,
  needs_reapproval: false,
  reapproval_kind: null,
  blockers: [],
};

const REVIEW_SHA = "c".repeat(64);
const changeFixture: CampaignChange = {
  campaign_id: "camp-1",
  plan: {
    campaign_id: "camp-1",
    review_sha256: REVIEW_SHA,
    staged: false,
    sender_name: "Acme Team",
    delay_days: 4,
    continuing: 0,
    assignments: [
      {
        id: 1,
        email: "alex@beta.example",
        variant: "Plain",
        timezone: "America/Denver",
        subject: "New subject",
        opener: "New first email",
        followup: "New second email",
        followup_subject: "Re: New subject",
      },
    ],
  },
  preview: {
    ...previewFixture,
    status: "paused",
    reapproval_kind: "full",
    eligible_count: 1,
    steps_sha256: "d".repeat(64),
    review_sha256: REVIEW_SHA,
    samples: [
      {
        ...previewFixture.samples[0],
        steps: [{ ...previewFixture.samples[0].steps[0], subject: "New subject", body_plain: "New first email\n\nfooter" }],
      },
    ],
  },
};
/** The approval on record once that wording is approved. */
const approvedNew = {
  expires_at: "2099-01-01T00:00:00Z",
  steps_sha256: changeFixture.preview.steps_sha256,
  list_sha256: changeFixture.preview.list_sha256,
} as CampaignApproval;

const emailFixture: CampaignEmail = {
  campaign_id: "camp-1",
  campaign_name: "Q4 Outreach",
  recipient_id: 1,
  email: "alex@beta.example",
  approved: false,
  blocked: null,
  parts: [{ name: "company", value: "Beta", single_line: true }],
  steps: [{ step_order: 1, subject: "Quick note for {{company}}", body: "Saw {{company}} launched." }],
  content_sha256: "e".repeat(64),
  revision: "f".repeat(64),
  check: null,
  suggestion: null,
};
const person = (id: number, company: string, over = {}) => ({
  ...detailFixture.recipients[0],
  id,
  email: `p${id}@${company.toLowerCase()}.example`,
  slots: { first_name: "Sam", company },
  ...over,
});

const rows = (list: CampaignSummary[], detail: Partial<CampaignDetail> = {}) => {
  vi.spyOn(api.campaigns, "list").mockResolvedValue(list);
  return vi.spyOn(api.campaigns, "detail").mockImplementation(async (id) => ({
    ...detailFixture,
    ...detail,
    summary: list.find((c) => c.id === id)!,
  }));
};
const button = (name: string | RegExp) => screen.getByRole("button", { name }) as HTMLButtonElement;
const nav = () => within(screen.getByRole("navigation", { name: "Campaigns" }));
const title = (name: string) => screen.findByRole("heading", { level: 2, name });
const headline = () => screen.getByTestId("campaign-headline").textContent ?? "";
const dialog = () => within(screen.getByRole("dialog"));
/** Clicks the button at the top once it may be used, which opens the question. */
const ask = async (name: string | RegExp) => {
  await waitFor(() => expect(button(name).disabled).toBe(false));
  fireEvent.click(button(name));
  return within(await screen.findByRole("dialog"));
};
const menu = async (item: RegExp) => {
  fireEvent.keyDown(await screen.findByRole("button", { name: "Campaign actions" }), { key: "Enter" });
  fireEvent.click(await screen.findByRole("menuitem", { name: item }));
};
const APPROVE = "Approve emails to 3 people";

beforeEach(() => {
  vi.restoreAllMocks();
  takeCampaignFocus();
  useUIStore.setState({ toasts: [] });
  useEmailDrafts.setState({ drafts: [] });
  vi.spyOn(api.campaigns, "host").mockResolvedValue({ remote: false, name: "" });
  vi.spyOn(api.campaigns, "change").mockResolvedValue(null);
  vi.spyOn(api.campaigns, "preview").mockResolvedValue(previewFixture);
  vi.spyOn(api.campaigns, "openEmail").mockImplementation(async (campaign_id, recipient_id) => ({
    ...emailFixture,
    campaign_id,
    recipient_id,
  }));
  rows([summaryFixture]);
});

describe("CampaignsView", () => {
  it("approves exactly the version on screen, and only from the question", async () => {
    const approve = vi.spyOn(api.campaigns, "approve").mockResolvedValue({} as never);
    render(<CampaignsView />);
    await title("Q4 Outreach");
    const question = await ask(APPROVE);
    expect(question.getByText("Approve emails to 3 people?")).toBeTruthy();
    expect(question.getByText("outreach@try.acme.example")).toBeTruthy();
    expect(approve).not.toHaveBeenCalled();
    fireEvent.click(question.getByRole("button", { name: "Not yet" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(approve).not.toHaveBeenCalled();

    fireEvent.click((await ask(APPROVE)).getByRole("button", { name: "Approve" }));
    await waitFor(() => expect(approve).toHaveBeenCalledWith("camp-1", STEPS_SHA, LIST_SHA, TERMS_SHA));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(approve).toHaveBeenCalledTimes(1);
  });

  it("can't approve a version other than the one on screen", async () => {
    vi.mocked(api.campaigns.preview).mockResolvedValue({ ...previewFixture, steps_sha256: "9".repeat(64) });
    const detail = rows([summaryFixture]);
    render(<CampaignsView />);
    await waitFor(() => expect(detail.mock.calls.length, "it reads the campaign again").toBeGreaterThan(1));
    expect(button(APPROVE).disabled).toBe(true);
  });

  it("won't approve a schedule other than the one it asked about", async () => {
    // The Mac that runs campaigns compares it. Somebody cleared the start date on the phone.
    const changed = "The schedule, the sender or the campaign’s status changed since you opened this, so nothing was approved.";
    const approve = vi.spyOn(api.campaigns, "approve").mockRejectedValue(`fingerprint_mismatch: ${changed.replace("The", "the")}`);
    render(<CampaignsView />);
    fireEvent.click((await ask(APPROVE)).getByRole("button", { name: "Approve" }));
    expect(await screen.findByText(changed)).toBeTruthy();
    expect(approve).toHaveBeenCalledTimes(1);
    expect(dialog().queryByRole("button", { name: "Approve" })).toBeNull();
  });

  it("reads the campaign again when its schedule isn't the one being offered", async () => {
    vi.mocked(api.campaigns.preview).mockResolvedValue({ ...previewFixture, terms_sha256: "9".repeat(64) });
    const detail = rows([summaryFixture]);
    render(<CampaignsView />);
    await waitFor(() => expect(detail.mock.calls.length).toBeGreaterThan(1));
    expect(button(APPROVE).disabled).toBe(true);
  });

  const approved: CampaignSummary = {
    ...summaryFixture,
    status: "approved",
    latest_approval: { expires_at: "2099-01-01T00:00:00Z", steps_sha256: STEPS_SHA, list_sha256: LIST_SHA } as CampaignApproval,
  };
  const LOST = "No answer from studio. The change may have gone through, so refresh before trying again.";
  it.each([
    ["a lost answer that was a yes", LOST, approved, true],
    ["a lost answer, now on another schedule", LOST, { ...approved, start_date: "2030-03-04" }, false],
    ["a lost answer, now approved for longer", LOST, { ...approved, approval_ttl_days: 30 }, false],
    ["a refusal, approved elsewhere", "fingerprint_mismatch: changed", approved, false],
  ])("calls it done only when its own yes went through: %s", async (_, error, now, done) => {
    vi.spyOn(api.campaigns, "approve").mockRejectedValue(error);
    render(<CampaignsView />);
    const question = await ask(APPROVE);
    vi.mocked(api.campaigns.list).mockResolvedValue([now]);
    fireEvent.click(question.getByRole("button", { name: "Approve" }));
    if (done) await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    else expect(await screen.findByRole("button", { name: "Look at the campaign again" })).toBeTruthy();
  });

  it("offers no second approval while the first is still being read back", async () => {
    const approve = vi.spyOn(api.campaigns, "approve").mockResolvedValue({} as never);
    render(<CampaignsView />);
    const question = await ask(APPROVE);
    vi.mocked(api.campaigns.detail).mockImplementation(() => new Promise(() => {}));
    fireEvent.click(question.getByRole("button", { name: "Approve" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(approve).toHaveBeenCalledTimes(1);
    expect(button(APPROVE).disabled).toBe(true);
  });

  it("takes someone left out off the list even when it can't be read again", async () => {
    rows([summaryFixture], { recipients: [person(1, "Beta"), person(2, "Gamma")] });
    vi.spyOn(api.campaigns, "leaveOut").mockResolvedValue(emailFixture);
    render(<CampaignsView />);
    fireEvent.click(await screen.findByRole("button", { name: "Leave out" }));
    vi.mocked(api.campaigns.detail).mockRejectedValue("No answer from studio.");
    fireEvent.click(dialog().getByRole("button", { name: "Leave out" }));
    await screen.findByRole("region", { name: "Email to Gamma" });
    expect(screen.queryByRole("button", { name: /^Beta/ })).toBeNull();
    expect(button(/1 person.*nothing from this/)).toBeTruthy();
  });

  it("says what stands in the way of approving", async () => {
    vi.mocked(api.campaigns.preview).mockResolvedValue({
      ...previewFixture,
      postal_address: null,
      blockers: ["Set a physical postal address in Settings -> Campaigns before approving."],
    });
    render(<CampaignsView />);
    expect(await screen.findByText("Can’t approve yet.")).toBeTruthy();
    expect(screen.getByText(/Set a physical postal address/)).toBeTruthy();
    expect(button(APPROVE).disabled).toBe(true);
    fireEvent.click(screen.getAllByRole("button", { name: "Campaign settings" })[1]);
    expect(useUIStore.getState().settingsOpen).toBe(true);
    useUIStore.setState({ settingsOpen: false });
  });

  it("waits for text somebody typed but hasn't saved", async () => {
    rows([summaryFixture], { recipients: [person(1, "Beta"), person(2, "Gamma")] });
    render(<CampaignsView />);
    fireEvent.click(await screen.findByRole("button", { name: "Edit" }));
    await waitFor(() => expect(button(APPROVE).disabled).toBe(false));
    fireEvent.change(screen.getByLabelText("Company"), { target: { value: "Beta Works" } });
    expect(button(APPROVE).disabled).toBe(true);
    fireEvent.click(button(/^Gamma/));
    expect(await screen.findByText(/Save or cancel your edit to Beta before you approve/)).toBeTruthy();
    fireEvent.click(button("Show it"));
    expect(((await screen.findByLabelText("Company")) as HTMLInputElement).value).toBe("Beta Works");
    fireEvent.click(button("Cancel"));
    await waitFor(() => expect(button(APPROVE).disabled).toBe(false));
  });

  it("resumes a paused campaign with the version it shows", async () => {
    const paused: CampaignSummary = {
      ...summaryFixture,
      status: "paused",
      pause_reason: "desktop_pause",
      latest_approval: { expires_at: "2099-01-01T00:00:00Z" } as never,
    };
    rows([paused]);
    const resume = vi.spyOn(api.campaigns, "resume").mockResolvedValue(detailFixture);
    render(<CampaignsView />);
    fireEvent.click((await ask("Resume sending")).getByRole("button", { name: "Resume" }));
    await waitFor(() => expect(resume).toHaveBeenCalledWith("camp-1", STEPS_SHA, LIST_SHA, TERMS_SHA));
  });

  it("pauses at once and stops only after a question", async () => {
    const approved: CampaignSummary = { ...summaryFixture, status: "approved" };
    rows([approved]);
    const pause = vi.spyOn(api.campaigns, "pause").mockResolvedValue({ ...detailFixture, summary: approved });
    const stop = vi.spyOn(api.campaigns, "stop").mockResolvedValue({ ...detailFixture, summary: { ...approved, status: "stopped" } });
    render(<CampaignsView />);
    await menu(/Pause sending/);
    await waitFor(() => expect(pause).toHaveBeenCalledWith("camp-1", "desktop_pause"));
    await menu(/Stop campaign/);
    expect(stop).not.toHaveBeenCalled();
    fireEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Stop campaign" }));
    await waitFor(() => expect(stop).toHaveBeenCalledWith("camp-1"));
  });

  it("puts the email that needs a person first and shows it", async () => {
    const waiting: CampaignSummary = { ...summaryFixture, status: "approved", edits_waiting: 1 };
    const detail = rows([waiting], {
      recipients: [person(1, "Beta"), person(2, "Gamma"), person(3, "Delta", { status: "excluded", exclude_reason: "removed" })],
      edits: [{ recipient_id: 2, email: "p2@gamma.example", subject: "A new hello", created_at: "", stale: false, check: null }],
    });
    const open = vi.mocked(api.campaigns.openEmail);
    const save = vi.spyOn(api.campaigns, "saveEmail").mockResolvedValue({ ...emailFixture, recipient_id: 1 });
    render(<CampaignsView />);
    expect(await screen.findByText("1 email has new wording")).toBeTruthy();
    await waitFor(() => expect(screen.getAllByRole("region", { name: "Needs you" })).toHaveLength(2));
    expect(within(screen.getAllByRole("region", { name: "Needs you" })[1]).getByText("Gamma")).toBeTruthy();
    await waitFor(() => expect(open).toHaveBeenCalledWith("camp-1", 2));

    // Down moves to the next person, and never past the last.
    fireEvent.keyDown(button(/^Gamma/), { key: "ArrowDown" });
    await waitFor(() => expect(open).toHaveBeenLastCalledWith("camp-1", 1));
    fireEvent.keyDown(button(/^Beta/), { key: "ArrowDown" });
    expect(button(/^Beta/).getAttribute("aria-current")).toBe("true");

    // Somebody left out is only a count until it's opened.
    expect(screen.queryByText("Delta")).toBeNull();
    fireEvent.click(button(/1 person.*nothing from this/));
    expect(screen.getByText("Delta")).toBeTruthy();

    fireEvent.click(await screen.findByRole("button", { name: "Edit" }));
    fireEvent.change(screen.getByLabelText("Company"), { target: { value: "Beta Works" } });
    const reads = detail.mock.calls.length;
    fireEvent.click(button("Save"));
    await waitFor(() => expect(save).toHaveBeenCalled());
    await waitFor(() => expect(detail.mock.calls.length).toBeGreaterThan(reads));
  });

  it("finds a person in a long list", async () => {
    rows([summaryFixture], { recipients: Array.from({ length: 14 }, (_, i) => person(i + 1, `Shop${i + 1}`)) });
    render(<CampaignsView />);
    fireEvent.change(await screen.findByRole("searchbox", { name: "Find a person" }), { target: { value: "p12@" } });
    expect(button(/^Shop12/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: /^Shop1Quick/ })).toBeNull();
    expect(screen.queryByRole("button", { name: /^Shop11/ })).toBeNull();
  });

  it("deletes a never-sent draft only after the question", async () => {
    const list = vi.spyOn(api.campaigns, "list").mockResolvedValue([summaryFixture]);
    const remove = vi.spyOn(api.campaigns, "delete").mockImplementation(async () => {
      list.mockResolvedValue([]);
      return summaryFixture;
    });
    render(<CampaignsView />);
    await menu(/Delete campaign/);
    expect(await screen.findByText("It never sent anything, so nothing is lost but the draft.")).toBeTruthy();
    expect(remove).not.toHaveBeenCalled();
    fireEvent.click(dialog().getByRole("button", { name: "Delete campaign" }));
    await waitFor(() => expect(remove).toHaveBeenCalledWith("camp-1"));
    expect(await screen.findByText("No campaigns yet")).toBeTruthy();
  });

  it("offers nothing to do once a campaign that sent is finished", async () => {
    rows([{ ...summaryFixture, status: "stopped", counts: { ...summaryFixture.counts, sends_sent: 1, sends_total: 1 } }]);
    render(<CampaignsView />);
    await waitFor(() => expect(headline()).toMatch(/^Stopped/));
    expect(screen.queryByRole("button", { name: "Campaign actions" })).toBeNull();
    expect(screen.queryByRole("button", { name: /^(Approve|Resume)/ })).toBeNull();
  });

  it("groups campaigns by what they need and tells stopped from finished", async () => {
    const done = { ...summaryFixture.counts, sends_sent: 3, sends_total: 3 };
    rows([
      { ...summaryFixture, id: "a", name: "Old draft", status: "stopped" },
      { ...summaryFixture, id: "b", name: "Spring run", status: "completed", counts: done },
      { ...summaryFixture, id: "c", name: "To approve" },
    ]);
    render(<CampaignsView />);
    // The one that needs a person opens, though it isn't the newest.
    await title("To approve");
    expect(nav().queryByText("Old draft")).toBeNull();
    fireEvent.click(nav().getByRole("button", { name: /Paused, drafts and finished/ }));
    expect(nav().getByRole("button", { name: /Old draft.*Stopped, never sent/ })).toBeTruthy();
    expect(nav().getByRole("button", { name: /Spring run.*Finished, 3 sent/ })).toBeTruthy();
  });

  it("warns about emails that may or may not have gone out", async () => {
    rows([{ ...summaryFixture, status: "sending", counts: { ...summaryFixture.counts, sends_unknown: 2 } }]);
    render(<CampaignsView />);
    expect(await screen.findByText(/2 emails may or may not have gone out.*won’t try them again/)).toBeTruthy();
  });
});

describe("campaign details", () => {
  const details = async () => fireEvent.click(await screen.findByRole("button", { name: "Details" }));

  it("moves and clears the start date of an approved campaign", async () => {
    const scheduled: CampaignSummary = { ...summaryFixture, status: "approved", start_date: "2030-01-14", scheduled: true };
    rows([scheduled]);
    const set = vi
      .spyOn(api.campaigns, "setStartDate")
      .mockResolvedValueOnce({ ...detailFixture, summary: { ...scheduled, start_date: "2030-02-04" } })
      .mockResolvedValue({ ...detailFixture, summary: { ...scheduled, start_date: null, scheduled: false } });
    render(<CampaignsView />);
    await waitFor(() => expect(headline()).toMatch(/Emails to 3 people go out Monday, January 14/));
    await details();
    fireEvent.click(button("Change"));
    const input = screen.getByLabelText("Start date") as HTMLInputElement;
    expect(input.value).toBe("2030-01-14");
    expect(button("Move").disabled).toBe(true);
    fireEvent.change(input, { target: { value: "2030-02-04" } });
    fireEvent.click(button("Move"));
    await waitFor(() => expect(set).toHaveBeenCalledWith("camp-1", "2030-02-04"));
    await waitFor(() => expect(screen.getByTestId("campaign-start-date").textContent).toMatch(/Monday, February 4/));
    fireEvent.click(await screen.findByRole("button", { name: "Change" }));
    fireEvent.click(button("Clear"));
    await waitFor(() => expect(set).toHaveBeenLastCalledWith("camp-1", null));
    await waitFor(() => expect(screen.getByTestId("campaign-start-date").textContent).toMatch(/As soon as it’s approved/));
  });

  it("offers no start date after the first send", async () => {
    rows([
      {
        ...summaryFixture,
        status: "sending",
        start_date: "2026-11-30",
        counts: { ...summaryFixture.counts, sends_sent: 2, sends_total: 2 },
      },
    ]);
    render(<CampaignsView />);
    await details();
    expect(screen.getByText("Started")).toBeTruthy();
    expect(screen.queryByTestId("campaign-start-date")).toBeNull();
  });

  it("names the start in the question", async () => {
    rows([{ ...summaryFixture, start_date: "2030-01-14" }]);
    vi.mocked(api.campaigns.preview).mockResolvedValue({ ...previewFixture, start_date: "2030-01-14" });
    render(<CampaignsView />);
    const question = await ask(APPROVE);
    expect(question.getByText("Monday, January 14, 8 AM")).toBeTruthy();
  });

  it("hides and shows the mailing address, and says what the law asks", async () => {
    const approved: CampaignSummary = { ...summaryFixture, status: "approved" };
    rows([approved]);
    const set = vi
      .spyOn(api.campaigns, "setShowPostalAddress")
      .mockResolvedValueOnce({ ...detailFixture, summary: { ...approved, show_postal_address: false } })
      .mockRejectedValueOnce(new Error("No answer from the mini."));
    render(<CampaignsView />);
    await details();
    const toggle = screen.getByRole("switch", { name: "Show mailing address" });
    expect(toggle.getAttribute("aria-checked"), "on when an older Mac doesn't send the field").toBe("true");
    expect(screen.getByText(/US law requires a mailing address/)).toBeTruthy();
    fireEvent.click(toggle);
    await waitFor(() => expect(set).toHaveBeenCalledWith("camp-1", false));
    await waitFor(() => expect(toggle.getAttribute("aria-checked")).toBe("false"));
    expect(screen.getByText(/Your saved address isn’t deleted/)).toBeTruthy();
    fireEvent.click(toggle);
    await waitFor(() => expect(set).toHaveBeenLastCalledWith("camp-1", true));
    expect(await screen.findByText(/No answer from the mini/)).toBeTruthy();
    expect(toggle.getAttribute("aria-checked"), "a failed change leaves it where it was").toBe("false");
  });

  it("offers no mailing address switch once a campaign is finished", async () => {
    rows([{ ...summaryFixture, status: "completed" }]);
    render(<CampaignsView />);
    await details();
    fireEvent.click(button(/^Skipped/));
    expect(screen.getByText("Missing company")).toBeTruthy();
    expect(screen.queryByRole("switch")).toBeNull();
  });
});

describe("prepared wording", () => {
  const NEW = "Approve new wording";
  const show = () => ({
    preview: vi.mocked(api.campaigns.preview),
    approve: vi.spyOn(api.campaigns, "approve").mockRejectedValue(Error("old wording")),
    approveChange: vi.spyOn(api.campaigns, "approveChange").mockResolvedValue(undefined),
  });

  it("shows and approves the waiting wording, never the text it replaces", async () => {
    const calls = show();
    vi.mocked(api.campaigns.change).mockResolvedValue(changeFixture);
    render(<CampaignsView />);
    await screen.findByText("New second email");
    expect(screen.getByRole("article", { name: "Follow-up, 4 days later, if there’s no reply" })).toBeTruthy();
    expect(screen.getAllByText("footer").length).toBeGreaterThan(0);
    // The stored email is the old text. Showing or editing it here would mislead.
    expect(screen.queryByText(/Quick note for/)).toBeNull();
    expect(screen.queryByRole("button", { name: "Edit" })).toBeNull();

    const question = await ask(NEW);
    expect(question.getByText("Approve the new wording for 1 person?")).toBeTruthy();
    expect(calls.approveChange).not.toHaveBeenCalled();
    fireEvent.click(question.getByRole("button", { name: "Approve" }));
    await waitFor(() => expect(calls.approveChange).toHaveBeenCalledWith("camp-1", REVIEW_SHA, "d".repeat(64), LIST_SHA, TERMS_SHA));
    expect(calls.approve).not.toHaveBeenCalled();
    expect(calls.preview).not.toHaveBeenCalled();
  });

  it("approves an already applied plan the ordinary way, bound to the review shown", async () => {
    const calls = show();
    calls.approve.mockResolvedValue({} as never);
    vi.mocked(api.campaigns.change).mockResolvedValue({ ...changeFixture, plan: { ...changeFixture.plan, staged: true } });
    rows([summaryFixture], { steps_sha256: "d".repeat(64) });
    render(<CampaignsView />);
    fireEvent.click((await ask(NEW)).getByRole("button", { name: "Approve" }));
    await waitFor(() => expect(calls.approve).toHaveBeenCalledWith("camp-1", "d".repeat(64), LIST_SHA, TERMS_SHA, REVIEW_SHA));
    expect(calls.approveChange).not.toHaveBeenCalled();
  });

  it("won't approve wording for people the list doesn't show", async () => {
    show();
    const more = { ...changeFixture.plan.assignments[0], id: 9, email: "new@delta.example" };
    vi.mocked(api.campaigns.change).mockResolvedValue({
      ...changeFixture,
      plan: { ...changeFixture.plan, assignments: [...changeFixture.plan.assignments, more] },
    });
    const detail = rows([summaryFixture]);
    render(<CampaignsView />);
    await screen.findByText("New second email");
    await waitFor(() => expect(detail.mock.calls.length, "it reads the campaign again").toBeGreaterThan(1));
    expect(button(NEW).disabled).toBe(true);
  });

  it("won't approve an applied plan the emails on screen don't match", async () => {
    show();
    vi.mocked(api.campaigns.change).mockResolvedValue({ ...changeFixture, plan: { ...changeFixture.plan, staged: true } });
    render(<CampaignsView />);
    await screen.findByRole("button", { name: NEW });
    await screen.findByRole("article", { name: "First email" });
    expect(button(NEW).disabled).toBe(true);
  });

  it("won't approve while the wording can't be read", async () => {
    show();
    vi.mocked(api.campaigns.change).mockRejectedValueOnce(Error("Couldn’t read this proposal.")).mockResolvedValue(changeFixture);
    render(<CampaignsView />);
    await screen.findByText(/Couldn’t read this proposal\./);
    expect(button(APPROVE).disabled).toBe(true);
    fireEvent.click(button("Try again"));
    await waitFor(() => expect(button(NEW).disabled).toBe(false));
    expect(screen.queryByText(/Couldn’t read this proposal/)).toBeNull();
  });

  it("keeps a refusal on screen and never offers the old version again", async () => {
    const calls = show();
    calls.approveChange.mockRejectedValue(Error("Reload and review the proposal again."));
    const change = vi.mocked(api.campaigns.change).mockResolvedValue(changeFixture);
    render(<CampaignsView />);
    fireEvent.click((await ask(NEW)).getByRole("button", { name: "Approve" }));
    await screen.findByText("Reload and review the proposal again.");
    expect(dialog().queryByRole("button", { name: "Approve" })).toBeNull();
    const reads = change.mock.calls.length;
    fireEvent.click(dialog().getByRole("button", { name: "Look at the campaign again" }));
    await waitFor(() => expect(change.mock.calls.length).toBeGreaterThan(reads));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(calls.approveChange).toHaveBeenCalledTimes(1);
  });

  it("doesn't call new wording approved when somebody resumed the old", async () => {
    const calls = show();
    vi.mocked(api.campaigns.change).mockResolvedValue(changeFixture);
    calls.approveChange.mockImplementation(async () => {
      // The wording is older than that resume now, so it is no longer offered either.
      vi.mocked(api.campaigns.change).mockResolvedValue(null);
      rows([{ ...summaryFixture, status: "approved", latest_approval: { ...approvedNew, steps_sha256: "old" } }]);
      throw Error("Reload and review the proposal again.");
    });
    render(<CampaignsView />);
    fireEvent.click((await ask(NEW)).getByRole("button", { name: "Approve" }));
    expect(await screen.findByText("Reload and review the proposal again.")).toBeTruthy();
  });

  it.each(["paused", "sending"] as const)("closes when a lost answer turns out to have been approved (%s)", async (status) => {
    const calls = show();
    rows([{ ...summaryFixture, status }]);
    vi.mocked(api.campaigns.change).mockResolvedValue(changeFixture);
    calls.approveChange.mockImplementation(async () => {
      vi.mocked(api.campaigns.change).mockResolvedValue(null);
      rows([{ ...summaryFixture, status: "approved", latest_approval: approvedNew }]);
      throw Error("No answer from studio. The change may have gone through.");
    });
    render(<CampaignsView />);
    fireEvent.click((await ask(NEW)).getByRole("button", { name: "Approve" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await waitFor(() => expect(screen.queryByRole("button", { name: /^Approve/ })).toBeNull());
    expect(calls.approveChange).toHaveBeenCalledTimes(1);
  });

  it("offers a running campaign's new wording and says who keeps the old", async () => {
    show();
    rows([{ ...summaryFixture, status: "sending" }]);
    vi.mocked(api.campaigns.change).mockResolvedValue({ ...changeFixture, plan: { ...changeFixture.plan, continuing: 2 } });
    render(<CampaignsView />);
    expect((await ask(NEW)).getByText(/2 people already emailed stay on the earlier wording/)).toBeTruthy();
  });

  it("never swaps another campaign into an open question", async () => {
    show();
    render(<CampaignsView />);
    await ask(APPROVE);
    const next: CampaignSummary = { ...summaryFixture, id: "camp-2", name: "Next one" };
    vi.mocked(api.campaigns.list).mockResolvedValue([next]);
    vi.mocked(api.campaigns.detail).mockResolvedValue({ ...detailFixture, summary: next });
    fireEvent.click(screen.getByRole("button", { name: "Refresh campaigns", hidden: true }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await title("Next one");
  });
});

describe("campaign links", () => {
  const other: CampaignSummary = { ...summaryFixture, id: "camp-2", name: "Linked" };
  const load = (list: CampaignSummary[]) => {
    rows(list);
    return vi.mocked(api.campaigns.preview).mockImplementation(async (id) => ({ ...previewFixture, campaign_id: id }));
  };

  it("opens the linked campaign when the link came before the view", async () => {
    load([summaryFixture, other]);
    requestCampaignFocus("camp-2");
    render(<CampaignsView />);
    await title("Linked");
    await waitFor(() => expect(button(APPROVE).disabled).toBe(false));
  });

  it("switches to a link that arrives while another campaign is open", async () => {
    load([summaryFixture, { ...other, status: "completed" }]);
    render(<CampaignsView />);
    await title("Q4 Outreach");
    requestCampaignFocus("camp-2");
    await title("Linked");
    expect(screen.queryByRole("button", { name: /^Approve/ })).toBeNull();
  });

  it("closes an open question when a link names another campaign", async () => {
    load([summaryFixture, other]);
    render(<CampaignsView />);
    await ask(APPROVE);
    requestCampaignFocus("camp-2");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await title("Linked");
  });

  it("follows only the newest of two links", async () => {
    load([summaryFixture, other]);
    render(<CampaignsView />);
    await title("Q4 Outreach");
    let slow: (list: CampaignSummary[]) => void = () => {};
    vi.mocked(api.campaigns.list).mockImplementationOnce(() => new Promise((done) => (slow = done)));
    requestCampaignFocus("camp-1");
    requestCampaignFocus("camp-2");
    await title("Linked");
    slow([summaryFixture, other]);
    await new Promise((done) => setTimeout(done, 20));
    expect(await title("Linked")).toBeTruthy();
  });

  it("reads the campaign again when its own link is opened", async () => {
    load([summaryFixture]);
    render(<CampaignsView />);
    await screen.findByRole("button", { name: APPROVE });
    vi.mocked(api.campaigns.change).mockResolvedValue(changeFixture);
    requestCampaignFocus("camp-1");
    expect(await screen.findByRole("button", { name: "Approve new wording" })).toBeTruthy();
  });

  it("says a deleted campaign is gone", async () => {
    load([summaryFixture]);
    requestCampaignFocus("camp-gone");
    render(<CampaignsView />);
    await waitFor(() =>
      expect(useUIStore.getState().toasts.map((t) => t.message)).toEqual([
        "That campaign isn't here any more. It may have been deleted.",
      ]),
    );
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("a slow answer about the last campaign never stops this one from loading", async () => {
    const preview = load([summaryFixture, other]);
    let finish!: (p: CampaignPreview) => void;
    preview.mockImplementation((id) =>
      id === "camp-1" ? new Promise((done) => (finish = done)) : Promise.resolve({ ...previewFixture, campaign_id: id }),
    );
    render(<CampaignsView />);
    await waitFor(() => expect(preview).toHaveBeenCalledWith("camp-1", 1));
    let open!: (d: CampaignDetail) => void;
    vi.mocked(api.campaigns.detail).mockImplementation(() => new Promise((done) => (open = done)));
    fireEvent.click(nav().getByRole("button", { name: /Linked/ }));
    await waitFor(() => expect(api.campaigns.detail).toHaveBeenLastCalledWith("camp-2"));
    finish({ ...previewFixture, steps_sha256: "9".repeat(64) });
    await new Promise((done) => setTimeout(done, 20));
    expect(api.campaigns.detail).toHaveBeenLastCalledWith("camp-2");
    open({ ...detailFixture, summary: other });
    await screen.findByRole("region", { name: "Email to Beta" });
  });

  it("ignores a slow answer about a campaign that is no longer on screen", async () => {
    const preview = load([summaryFixture, other]);
    let finish!: (p: CampaignPreview) => void;
    preview.mockImplementation((id) =>
      id === "camp-1"
        ? new Promise((done) => (finish = done))
        : Promise.resolve({ ...previewFixture, campaign_id: id, eligible_count: 7 }),
    );
    const approve = vi.spyOn(api.campaigns, "approve").mockResolvedValue({} as never);
    render(<CampaignsView />);
    await waitFor(() => expect(preview).toHaveBeenCalledWith("camp-1", 1));
    requestCampaignFocus("camp-2");
    await title("Linked");
    await waitFor(() => expect(button("Approve emails to 7 people").disabled).toBe(false));
    finish(previewFixture);
    await new Promise((done) => setTimeout(done, 20));
    fireEvent.click((await ask("Approve emails to 7 people")).getByRole("button", { name: "Approve" }));
    await waitFor(() => expect(approve).toHaveBeenCalledWith("camp-2", STEPS_SHA, LIST_SHA, TERMS_SHA));
  });
});

describe("campaigns that run on another Mac", () => {
  it("names that Mac and hides what only it can do", async () => {
    vi.mocked(api.campaigns.host).mockResolvedValue({ remote: true, name: "studio" });
    const running: CampaignSummary = { ...summaryFixture, status: "sending" };
    const reply = { reply_account_id: "a", reply_folder_name: "INBOX", reply_message_uid: 4 };
    rows([running], { recipients: [person(1, "Beta", { ...reply, status: "active", steps_sent: 1 })], performance: { variants: {}, replies: { 1: "interested" }, outcomes: {}, assignments: {}, health: null, forecast: {} } as never });
    render(<CampaignsView />);
    await screen.findByText("on studio");
    await screen.findByRole("region", { name: "Email to Beta" });
    expect(screen.queryByRole("button", { name: "Open their reply" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Stop their follow-ups" })).toBeNull();
    const list = vi.mocked(api.campaigns.list);
    const before = list.mock.calls.length;
    window.dispatchEvent(new Event("focus"));
    await waitFor(() => expect(list.mock.calls.length).toBeGreaterThan(before));
  });
});
