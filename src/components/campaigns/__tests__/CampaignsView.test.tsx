import { describe, it, expect, beforeEach, vi } from "vitest";
import { render, screen, waitFor, fireEvent } from "@testing-library/react";
import CampaignsView from "@/components/campaigns/CampaignsView";
import { api } from "@/lib/tauri";
import type { CampaignDetail, CampaignPreview, CampaignSummary } from "@/types/campaigns";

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

beforeEach(() => {
  vi.restoreAllMocks();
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
