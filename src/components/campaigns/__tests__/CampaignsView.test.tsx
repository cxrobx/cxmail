import { describe, it, expect, beforeEach, vi } from "vitest";
import { render, screen, waitFor, fireEvent } from "@testing-library/react";
import CampaignsView from "@/components/campaigns/CampaignsView";
import { api } from "@/lib/tauri";
import { requestCampaignFocus, takeCampaignFocus } from "@/lib/campaignLink";
import { useUIStore } from "@/stores/uiStore";
import type { CampaignChange, CampaignDetail, CampaignPreview, CampaignSummary } from "@/types/campaigns";

const STEPS_SHA = "a".repeat(64);
const LIST_SHA = "b".repeat(64);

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
  window_days: "mon,tue,wed,thu,fri",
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
  window_days: "mon,tue,wed,thu,fri",
  window_start_hour: 8,
  window_end_hour: 18,
  approval_ttl_days: 14,
  estimated_expiry: "2026-12-13T10:00:00Z",
  steps_sha256: STEPS_SHA,
  list_sha256: LIST_SHA,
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

beforeEach(() => {
  vi.restoreAllMocks();
  takeCampaignFocus();
  useUIStore.setState({ toasts: [] });
});

describe("CampaignsView", () => {
  it("renders list, detail, and commits digest-bound approval after deliberate two-click confirm", async () => {
    vi.spyOn(api.campaigns, "list").mockResolvedValue([summaryFixture]);
    vi.spyOn(api.campaigns, "detail").mockResolvedValue(detailFixture);
    vi.spyOn(api.campaigns, "preview").mockResolvedValue(previewFixture);
    const approveSpy = vi.spyOn(api.campaigns, "approve").mockResolvedValue({
      id: 1,
      campaign_id: "camp-1",
      steps_sha256: STEPS_SHA,
      list_sha256: LIST_SHA,
      account_id: "acct-1",
      daily_cap: 30,
      min_gap_seconds: 90,
      max_gap_seconds: 180,
      window_days: "mon,tue,wed,thu,fri",
      window_start_hour: 8,
      window_end_hour: 18,
      expires_at: "2026-12-13T10:00:00Z",
      approver_surface: "desktop",
      approval_kind: "initial",
      recipient_count: 3,
      created_at: "2026-11-29T10:05:00Z",
    });

    render(<CampaignsView />);

    await waitFor(() => expect(screen.getAllByText("Q4 Outreach").length).toBeGreaterThan(0));
    // The list renders before the detail; wait for the detail's action, not just the name.
    fireEvent.click(await screen.findByRole("button", { name: /Review & approve/i }));

    await waitFor(() => expect(screen.getByText("Quick note for Beta")).toBeTruthy());
    expect(screen.getByText(/missing_slot:company/)).toBeTruthy();

    // First click arms, does not commit yet
    fireEvent.click(screen.getByRole("button", { name: /Approve and start/i }));
    expect(approveSpy).not.toHaveBeenCalled();

    // Second click commits with exact displayed fingerprints
    fireEvent.click(screen.getByRole("button", { name: /Confirm: approve for 3 recipients/i }));
    await waitFor(() =>
      expect(approveSpy).toHaveBeenCalledWith("camp-1", STEPS_SHA, LIST_SHA),
    );
  });

  it("blocks approval when preview reports blockers such as missing postal address", async () => {
    vi.spyOn(api.campaigns, "list").mockResolvedValue([summaryFixture]);
    vi.spyOn(api.campaigns, "detail").mockResolvedValue(detailFixture);
    vi.spyOn(api.campaigns, "preview").mockResolvedValue({
      ...previewFixture,
      postal_address: null,
      blockers: ["Set a physical postal address in Settings -> Campaigns before approving."],
    });

    render(<CampaignsView />);
    await waitFor(() => expect(screen.getByRole("button", { name: /Review & approve/i })).toBeTruthy());
    fireEvent.click(screen.getByRole("button", { name: /Review & approve/i }));

    await waitFor(() => expect(screen.getByText("Cannot approve yet")).toBeTruthy());
    const approveBtn = screen.getByRole("button", { name: /Approve and start/i }) as HTMLButtonElement;
    expect(approveBtn.disabled).toBe(true);
  });

  it("opens one person's email over the campaign and lists edits that wait", async () => {
    const waiting = { ...summaryFixture, status: "approved" as const, edits_waiting: 1 };
    vi.spyOn(api.campaigns, "list").mockResolvedValue([waiting]);
    const detail = vi.spyOn(api.campaigns, "detail").mockResolvedValue({
      ...detailFixture,
      summary: waiting,
      edits: [
        { recipient_id: 1, email: "alex@beta.example", subject: "A new hello", created_at: "", stale: false, check: null },
      ],
    });
    const email = {
      campaign_id: "camp-1",
      campaign_name: "Q4 Outreach",
      recipient_id: 1,
      email: "alex@beta.example",
      approved: true,
      blocked: null,
      parts: [{ name: "company", value: "Beta", single_line: true }],
      steps: [{ step_order: 1, subject: "Quick note for {{company}}", body: "Saw {{company}} launched." }],
      content_sha256: "e".repeat(64),
      revision: "f".repeat(64),
      check: null,
      suggestion: null,
    };
    const open = vi.spyOn(api.campaigns, "openEmail").mockResolvedValue(email);
    const save = vi.spyOn(api.campaigns, "saveEmail").mockResolvedValue(email);

    render(<CampaignsView />);
    expect(await screen.findByText("1 edit to review")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Needs approval" }));
    expect(screen.getAllByText("Q4 Outreach").length).toBeGreaterThan(0);
    fireEvent.click(await screen.findByRole("button", { name: "Review the edit to alex@beta.example" }));
    fireEvent.change(await screen.findByLabelText("Company"), { target: { value: "Beta Works" } });
    const reads = detail.mock.calls.length;
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(save).toHaveBeenCalled());
    await waitFor(() => expect(detail.mock.calls.length).toBeGreaterThan(reads));
    fireEvent.click(screen.getByRole("button", { name: "Back to campaign" }));

    // Someone excluded gets nothing, so only the pending person has an Edit button.
    fireEvent.click(await screen.findByRole("button", { name: /Recipients \(2\)/ }));
    expect(screen.queryByRole("button", { name: "Edit the email to missing@gamma.example" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Edit the email to alex@beta.example" }));
    await waitFor(() => expect(open).toHaveBeenLastCalledWith("camp-1", 1));
  });

  it("deletes a never-sent draft only after the destructive confirm", async () => {
    const listSpy = vi
      .spyOn(api.campaigns, "list")
      .mockResolvedValueOnce([summaryFixture])
      .mockResolvedValue([]);
    vi.spyOn(api.campaigns, "detail").mockResolvedValue(detailFixture);
    const deleteSpy = vi.spyOn(api.campaigns, "delete").mockResolvedValue(summaryFixture);

    render(<CampaignsView />);
    await waitFor(() => expect(screen.getByRole("button", { name: /^Delete$/ })).toBeTruthy());

    fireEvent.click(screen.getByRole("button", { name: /^Delete$/ }));
    expect(deleteSpy).not.toHaveBeenCalled();
    expect(
      screen.getByText(
        "Delete this campaign? It never sent anything, so nothing is lost but the draft.",
      ),
    ).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Delete campaign" }));
    await waitFor(() => expect(deleteSpy).toHaveBeenCalledWith("camp-1"));
    await waitFor(() => expect(screen.getByText("No campaigns yet")).toBeTruthy());
    expect(listSpy.mock.calls.length).toBeGreaterThanOrEqual(2);
  });

  it("offers no Delete once a campaign has any send row", async () => {
    const sent: CampaignSummary = {
      ...summaryFixture,
      status: "stopped",
      counts: { ...summaryFixture.counts, sends_sent: 1, sends_total: 1 },
    };
    vi.spyOn(api.campaigns, "list").mockResolvedValue([sent]);
    vi.spyOn(api.campaigns, "detail").mockResolvedValue({ ...detailFixture, summary: sent });

    render(<CampaignsView />);
    await waitFor(() => expect(screen.getAllByText("Stopped").length).toBeGreaterThan(0));
    expect(screen.queryByRole("button", { name: /^Delete$/ })).toBeNull();
  });

  it("separates Stopped from Completed and labels a never-sent stop", async () => {
    const stopped: CampaignSummary = { ...summaryFixture, id: "camp-stop", name: "Old draft", status: "stopped" };
    const completed: CampaignSummary = {
      ...summaryFixture,
      id: "camp-done",
      name: "Spring run",
      status: "completed",
      counts: { ...summaryFixture.counts, sends_sent: 3, sends_total: 3 },
    };
    vi.spyOn(api.campaigns, "list").mockResolvedValue([stopped, completed]);
    vi.spyOn(api.campaigns, "detail").mockResolvedValue({ ...detailFixture, summary: stopped });

    render(<CampaignsView />);
    await waitFor(() => expect(screen.getAllByText("Stopped · never sent").length).toBeGreaterThan(0));
    expect(screen.queryByRole("button", { name: "Done" })).toBeNull();

    // List rows are buttons named by their text; the detail pane is not a button.
    fireEvent.click(screen.getByRole("button", { name: "Completed" }));
    expect(screen.queryByRole("button", { name: /Old draft/ })).toBeNull();
    expect(screen.getByRole("button", { name: /Spring run/ })).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Stopped" }));
    expect(screen.queryByRole("button", { name: /Spring run/ })).toBeNull();
    expect(screen.getByRole("button", { name: /Old draft.*Stopped · never sent/ })).toBeTruthy();
  });

  it("labels an approved campaign waiting for its start date as Scheduled and lets a person move or clear it", async () => {
    const scheduled: CampaignSummary = {
      ...summaryFixture,
      status: "approved",
      start_date: "2030-01-14",
      scheduled: true,
    };
    vi.spyOn(api.campaigns, "list").mockResolvedValue([scheduled]);
    vi.spyOn(api.campaigns, "detail").mockResolvedValue({ ...detailFixture, summary: scheduled });
    const setSpy = vi
      .spyOn(api.campaigns, "setStartDate")
      .mockResolvedValueOnce({ ...detailFixture, summary: { ...scheduled, start_date: "2030-02-03" } })
      .mockResolvedValue({ ...detailFixture, summary: { ...scheduled, start_date: null, scheduled: false } });

    render(<CampaignsView />);
    const label = new Date(2030, 0, 14).toLocaleDateString(undefined, { month: "short", day: "numeric" });
    await waitFor(() => expect(screen.getAllByText(`Scheduled · ${label}`).length).toBeGreaterThan(0));
    const row = await screen.findByTestId("campaign-start-date");
    expect(row.textContent).toMatch(/Starts .*8:00 window opens/);

    const input = screen.getByLabelText("Start date") as HTMLInputElement;
    expect(input.value).toBe("2030-01-14");
    const move = screen.getByRole("button", { name: "Move" }) as HTMLButtonElement;
    expect(move.disabled).toBe(true);
    fireEvent.change(input, { target: { value: "2030-02-03" } });
    expect(move.disabled).toBe(false);
    fireEvent.click(move);
    await waitFor(() => expect(setSpy).toHaveBeenCalledWith("camp-1", "2030-02-03"));

    fireEvent.click(await screen.findByRole("button", { name: "Clear" }));
    await waitFor(() => expect(setSpy).toHaveBeenCalledWith("camp-1", null));
    await waitFor(() =>
      expect(screen.getByTestId("campaign-start-date").textContent).toMatch(/as soon as it's approved/),
    );
  });

  it("shows the start date on the approval screen and offers no date field once sending began", async () => {
    const planned: CampaignSummary = { ...summaryFixture, start_date: "2030-01-14" };
    vi.spyOn(api.campaigns, "list").mockResolvedValue([planned]);
    vi.spyOn(api.campaigns, "detail").mockResolvedValue({ ...detailFixture, summary: planned });
    vi.spyOn(api.campaigns, "preview").mockResolvedValue({ ...previewFixture, start_date: "2030-01-14" });

    render(<CampaignsView />);
    fireEvent.click(await screen.findByRole("button", { name: /Review & approve/i }));
    await waitFor(() => expect(screen.getByText(/from the start date/)).toBeTruthy());
    const full = new Date(2030, 0, 14).toLocaleDateString(undefined, { weekday: "short", month: "short", day: "numeric" });
    expect(screen.getByText(`${full}, 8:00`)).toBeTruthy();
  });

  it("lets a person hide and show the mailing address, and says what the law asks", async () => {
    const approved: CampaignSummary = { ...summaryFixture, status: "approved" };
    vi.spyOn(api.campaigns, "list").mockResolvedValue([approved]);
    vi.spyOn(api.campaigns, "detail").mockResolvedValue({ ...detailFixture, summary: approved });
    const setSpy = vi
      .spyOn(api.campaigns, "setShowPostalAddress")
      .mockResolvedValueOnce({ ...detailFixture, summary: { ...approved, show_postal_address: false } })
      .mockRejectedValueOnce(new Error("No answer from the mini."));

    render(<CampaignsView />);
    const toggle = await screen.findByRole("switch", { name: "Show mailing address" });
    expect(toggle.getAttribute("aria-checked"), "on when an older Mac doesn't send the field").toBe("true");
    expect(screen.getByText(/US law requires a mailing address/)).toBeTruthy();

    fireEvent.click(toggle);
    await waitFor(() => expect(setSpy).toHaveBeenCalledWith("camp-1", false));
    await waitFor(() => expect(toggle.getAttribute("aria-checked")).toBe("false"));
    expect(screen.getByText(/Your saved address isn’t deleted/)).toBeTruthy();

    fireEvent.click(toggle);
    await waitFor(() => expect(setSpy).toHaveBeenLastCalledWith("camp-1", true));
    expect(await screen.findByText(/No answer from the mini/)).toBeTruthy();
    expect(toggle.getAttribute("aria-checked"), "a failed change leaves it where it was").toBe("false");
  });

  it("offers no mailing address switch once a campaign is finished", async () => {
    const done: CampaignSummary = { ...summaryFixture, status: "completed" };
    vi.spyOn(api.campaigns, "list").mockResolvedValue([done]);
    vi.spyOn(api.campaigns, "detail").mockResolvedValue({ ...detailFixture, summary: done });
    render(<CampaignsView />);
    await screen.findByText(/^Steps \(/);
    expect(screen.queryByRole("switch", { name: "Show mailing address" })).toBeNull();
  });

  it("hides the date field after the first send", async () => {
    const started: CampaignSummary = {
      ...summaryFixture,
      status: "sending",
      start_date: "2026-11-30",
      counts: { ...summaryFixture.counts, sends_sent: 2, sends_total: 2 },
    };
    vi.spyOn(api.campaigns, "list").mockResolvedValue([started]);
    vi.spyOn(api.campaigns, "detail").mockResolvedValue({ ...detailFixture, summary: started });
    render(<CampaignsView />);
    const row = await screen.findByTestId("campaign-start-date");
    expect(row.textContent).toMatch(/^Started /);
    expect(screen.queryByLabelText("Start date")).toBeNull();
  });
});

describe("prepared wording", () => {
  const show = () => {
    vi.spyOn(api.campaigns, "list").mockResolvedValue([summaryFixture]);
    vi.spyOn(api.campaigns, "detail").mockResolvedValue(detailFixture);
    return {
      preview: vi.spyOn(api.campaigns, "preview").mockResolvedValue(previewFixture),
      approve: vi.spyOn(api.campaigns, "approve").mockRejectedValue(Error("old wording")),
      approveChange: vi.spyOn(api.campaigns, "approveChange").mockResolvedValue(undefined),
    };
  };

  it("reviews and approves the waiting wording, never the text it replaces", async () => {
    const calls = show();
    vi.spyOn(api.campaigns, "change").mockResolvedValue(changeFixture);
    render(<CampaignsView />);
    fireEvent.click(await screen.findByRole("button", { name: /Review & approve/i }));

    await screen.findByText("Review new wording: Q4 Outreach");
    expect(screen.getAllByText("New subject").length).toBeGreaterThan(0);
    expect(screen.getByText("New second email")).toBeTruthy();
    expect(screen.getByText("Email 2, 4 days later if no reply")).toBeTruthy();
    // The stored templates are the old text. Showing them here would mislead.
    expect(screen.queryByText(/Raw step templates/)).toBeNull();
    expect(screen.queryByText("Quick note for {{company}}")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Approve new wording" }));
    expect(calls.approveChange).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: /Confirm: approve for 1 recipient$/ }));
    await waitFor(() =>
      expect(calls.approveChange).toHaveBeenCalledWith("camp-1", REVIEW_SHA, "d".repeat(64), LIST_SHA),
    );
    expect(calls.approve).not.toHaveBeenCalled();
    expect(calls.preview).not.toHaveBeenCalled();
  });

  it("approves an already applied plan the ordinary way, bound to the review shown", async () => {
    const calls = show();
    vi.spyOn(api.campaigns, "change").mockResolvedValue({
      ...changeFixture,
      plan: { ...changeFixture.plan, staged: true },
    });
    render(<CampaignsView />);
    fireEvent.click(await screen.findByRole("button", { name: /Review & approve/i }));
    fireEvent.click(await screen.findByRole("button", { name: "Approve new wording" }));
    fireEvent.click(screen.getByRole("button", { name: /Confirm: approve/ }));
    await waitFor(() =>
      expect(calls.approve).toHaveBeenCalledWith("camp-1", "d".repeat(64), LIST_SHA, REVIEW_SHA),
    );
    expect(calls.approveChange).not.toHaveBeenCalled();
  });

  it("says why wording couldn't be read and keeps the backend's block on the old text", async () => {
    const calls = show();
    calls.preview.mockResolvedValue({ ...previewFixture, blockers: ["Newer wording is waiting for this draft."] });
    vi.spyOn(api.campaigns, "change").mockRejectedValue(Error("Couldn’t read this proposal."));
    render(<CampaignsView />);
    fireEvent.click(await screen.findByRole("button", { name: /Review & approve/i }));
    await screen.findByText("Couldn’t read this proposal.");
    expect(screen.getByText("Newer wording is waiting for this draft.")).toBeTruthy();
    expect((screen.getByRole("button", { name: "Approve and start" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("keeps a refusal on screen", async () => {
    const calls = show();
    calls.approveChange.mockRejectedValue(Error("Reload and review the proposal again."));
    vi.spyOn(api.campaigns, "change").mockResolvedValue(changeFixture);
    render(<CampaignsView />);
    fireEvent.click(await screen.findByRole("button", { name: /Review & approve/i }));
    fireEvent.click(await screen.findByRole("button", { name: "Approve new wording" }));
    fireEvent.click(screen.getByRole("button", { name: /Confirm: approve/ }));
    await screen.findByText("Reload and review the proposal again.");
    expect(screen.getByText("Review new wording: Q4 Outreach")).toBeTruthy();
  });

  it("leaves the review when a lost answer turns out to have been approved", async () => {
    const calls = show();
    vi.spyOn(api.campaigns, "change").mockResolvedValue(changeFixture);
    const approved: CampaignSummary = { ...summaryFixture, status: "approved" };
    calls.approveChange.mockImplementation(async () => {
      vi.spyOn(api.campaigns, "list").mockResolvedValue([approved]);
      vi.spyOn(api.campaigns, "detail").mockResolvedValue({ ...detailFixture, summary: approved });
      throw Error("No answer from studio. The change may have gone through.");
    });
    render(<CampaignsView />);
    fireEvent.click(await screen.findByRole("button", { name: /Review & approve/i }));
    fireEvent.click(await screen.findByRole("button", { name: "Approve new wording" }));
    fireEvent.click(screen.getByRole("button", { name: /Confirm: approve/ }));
    await waitFor(() => expect(screen.queryByText("Review new wording: Q4 Outreach")).toBeNull());
    await waitFor(() =>
      expect(screen.queryByRole("button", { name: /^(Review & approve|Approve new wording|Approve and start)$/ })).toBeNull(),
    );
    expect(calls.approveChange).toHaveBeenCalledTimes(1);
  });

  it("never swaps another campaign into an open review", async () => {
    const calls = show();
    vi.spyOn(api.campaigns, "change").mockResolvedValue(null);
    render(<CampaignsView />);
    fireEvent.click(await screen.findByRole("button", { name: /Review & approve/i }));
    await screen.findByText("Review & approve: Q4 Outreach");
    const next: CampaignSummary = { ...summaryFixture, id: "camp-2", name: "Next one" };
    vi.spyOn(api.campaigns, "list").mockResolvedValue([next]);
    vi.spyOn(api.campaigns, "detail").mockResolvedValue({ ...detailFixture, summary: next });
    fireEvent.click(screen.getByRole("button", { name: "Refresh campaigns" }));
    await screen.findByRole("heading", { name: "Next one" });
    expect(screen.queryByText(/^Review & approve: /)).toBeNull();
    expect(calls.preview.mock.calls.every(([id]) => id === "camp-1")).toBe(true);
  });
});

describe("campaign links", () => {
  const other: CampaignSummary = { ...summaryFixture, id: "camp-2", name: "Linked" };
  const load = (rows: CampaignSummary[]) => {
    vi.spyOn(api.campaigns, "list").mockResolvedValue(rows);
    vi.spyOn(api.campaigns, "detail").mockImplementation(async (id) => ({
      ...detailFixture,
      summary: rows.find((r) => r.id === id)!,
    }));
    vi.spyOn(api.campaigns, "change").mockResolvedValue(null);
    return vi
      .spyOn(api.campaigns, "preview")
      .mockImplementation(async (id) => ({ ...previewFixture, campaign_id: id }));
  };

  it("opens the linked draft for review when the link came before the view", async () => {
    const preview = load([summaryFixture, other]);
    requestCampaignFocus("camp-2");
    render(<CampaignsView />);
    await screen.findByText("Review & approve: Linked");
    expect(preview.mock.calls.every(([id]) => id === "camp-2")).toBe(true);
  });

  it("switches to a link that arrives while another campaign is open", async () => {
    load([summaryFixture, { ...other, status: "completed" }]);
    render(<CampaignsView />);
    await screen.findByRole("button", { name: /Review & approve/i });
    requestCampaignFocus("camp-2");
    await screen.findByRole("heading", { name: "Linked" });
    expect(screen.queryByRole("button", { name: /Review & approve/i })).toBeNull();
  });

  it("follows only the newest of two links", async () => {
    load([summaryFixture, other]);
    render(<CampaignsView />);
    await screen.findByRole("button", { name: /Review & approve/i });
    let slow: (rows: CampaignSummary[]) => void = () => {};
    vi.spyOn(api.campaigns, "list").mockImplementationOnce(() => new Promise((done) => (slow = done)));
    requestCampaignFocus("camp-1");
    requestCampaignFocus("camp-2");
    await screen.findByText("Review & approve: Linked");
    slow([summaryFixture, other]);
    await new Promise((done) => setTimeout(done, 20));
    expect(screen.getByText("Review & approve: Linked")).toBeTruthy();
  });

  it("opens a running campaign's details, and its review when new wording is waiting", async () => {
    const running = { ...other, status: "sending" };
    load([summaryFixture, running]);
    requestCampaignFocus("camp-2");
    const { unmount } = render(<CampaignsView />);
    await screen.findByRole("heading", { name: "Linked" });
    expect(screen.queryByText(/Review new wording/)).toBeNull();
    unmount();

    vi.mocked(api.campaigns.change).mockResolvedValue({
      ...changeFixture,
      plan: { ...changeFixture.plan, campaign_id: "camp-2", continuing: 2 },
    });
    requestCampaignFocus("camp-2");
    render(<CampaignsView />);
    await screen.findByText("Review new wording: Linked");
    expect(screen.getByText(/2 already emailed stay on the earlier text/)).toBeTruthy();
  });

  it("says a deleted campaign is gone and never opens a different one for review", async () => {
    const preview = load([summaryFixture]);
    requestCampaignFocus("camp-gone");
    render(<CampaignsView />);
    await waitFor(() =>
      expect(useUIStore.getState().toasts.map((t) => t.message)).toEqual([
        "That campaign isn't here any more. It may have been deleted.",
      ]),
    );
    expect(preview).not.toHaveBeenCalled();
    expect(screen.queryByText(/Review & approve: /)).toBeNull();
  });

  it("ignores a slow preview for a campaign that is no longer the one on screen", async () => {
    const preview = load([summaryFixture, other]);
    let finish!: (p: CampaignPreview) => void;
    preview.mockImplementation((id) =>
      id === "camp-1"
        ? new Promise((done) => { finish = done; })
        : Promise.resolve({ ...previewFixture, campaign_id: id, eligible_count: 7 }),
    );
    render(<CampaignsView />);
    fireEvent.click(await screen.findByRole("button", { name: /Review & approve/i }));
    await waitFor(() => expect(preview).toHaveBeenCalled());
    requestCampaignFocus("camp-2");
    await screen.findByText("Review & approve: Linked");
    await waitFor(() => expect(preview).toHaveBeenCalledWith("camp-2", 3));
    finish(previewFixture);
    fireEvent.click(await screen.findByRole("button", { name: /Approve and start/i }));
    expect(screen.getByRole("button", { name: /Confirm: approve for 7 recipients/i })).toBeTruthy();
  });
});

describe("campaigns that run on another Mac", () => {
  it("names that Mac and hides what only it can do", async () => {
    vi.spyOn(api.campaigns, "host").mockResolvedValue({ remote: true, name: "studio" });
    const list = vi.spyOn(api.campaigns, "list").mockResolvedValue([summaryFixture]);
    vi.spyOn(api.campaigns, "detail").mockResolvedValue({
      ...detailFixture,
      recipients: [{ ...detailFixture.recipients[0], reply_account_id: "a", reply_folder_name: "INBOX", reply_message_uid: 4 }],
    });
    render(<CampaignsView />);
    await screen.findByText("on studio");
    fireEvent.click(await screen.findByRole("button", { name: /^Recipients/ }));
    await screen.findByText("alex@beta.example");
    expect(screen.queryByRole("button", { name: "Remove alex@beta.example" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Open thread" })).toBeNull();
    const before = list.mock.calls.length;
    window.dispatchEvent(new Event("focus"));
    await waitFor(() => expect(list.mock.calls.length).toBeGreaterThan(before));
  });
});
