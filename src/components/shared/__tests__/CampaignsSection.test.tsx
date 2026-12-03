import { describe, it, expect, beforeEach, vi } from "vitest";
import { render, screen, waitFor, fireEvent } from "@testing-library/react";
import CampaignsSection from "@/components/shared/CampaignsSection";
import { api } from "@/lib/tauri";
import { useAccountStore } from "@/stores/accountStore";

const makeAccount = (id: string, email: string, campaign_sender: boolean) => ({
  id,
  email,
  display_name: null,
  provider: "gmail",
  imap_host: "imap.example",
  imap_port: 993,
  smtp_host: "smtp.example",
  smtp_port: 587,
  imap_security: "implicit",
  smtp_security: "starttls",
  imap_username: null,
  smtp_username: null,
  color: null,
  is_active: true,
  sort_order: 0,
  group_name: null,
  notify_enabled: true,
  track_opens_enabled: false,
  hidden_from_aggregates: false,
  triage_enabled: false,
  campaign_sender,
});

beforeEach(() => {
  vi.restoreAllMocks();
  useAccountStore.setState({
    accounts: [
      makeAccount("acct-1", "outreach@try.acme.example", false),
      makeAccount("acct-2", "founder@acme.example", false),
    ],
  });
});

describe("CampaignsSection", () => {
  it("loads and saves protected sender domains", async () => {
    vi.spyOn(api.campaigns, "getPostalAddress").mockResolvedValue(null);
    vi.spyOn(api.campaigns, "listSuppressions").mockResolvedValue([]);
    vi.spyOn(api.campaigns, "getProtectedSenderDomains").mockResolvedValue("cxventures.io");
    const save = vi.spyOn(api.campaigns, "setProtectedSenderDomains").mockResolvedValue("example.com");

    render(<CampaignsSection />);

    const domains = screen.getByLabelText("Protected sender domains");
    await waitFor(() => expect(domains).toHaveValue("cxventures.io"));
    fireEvent.change(domains, { target: { value: "Example.COM" } });
    fireEvent.click(screen.getByRole("button", { name: "Save protected domains" }));
    expect(save).toHaveBeenCalledWith("Example.COM");
    await waitFor(() => expect(domains).toHaveValue("example.com"));
  });

  it("toggles campaign_sender, saves postal address on blur, and manages suppressions", async () => {
    vi.spyOn(api.campaigns, "getPostalAddress").mockResolvedValue("123 Main St");
    vi.spyOn(api.campaigns, "listSuppressions").mockResolvedValue([
      {
        id: 7,
        pattern: "optedout@client.example",
        kind: "address",
        source: "unsubscribe",
        reason: "Reply unsubscribe",
        created_at: "2026-11-29T10:00:00Z",
      },
    ]);
    const toggleSpy = vi.spyOn(api.campaigns, "setAccountCampaignSender").mockResolvedValue(0);
    const postalSpy = vi.spyOn(api.campaigns, "setPostalAddress").mockResolvedValue(undefined);
    const addSpy = vi.spyOn(api.campaigns, "addSuppression").mockResolvedValue({
      id: 8,
      pattern: "competitor.example",
      kind: "domain",
      source: "manual",
      reason: null,
      created_at: "2026-11-29T10:05:00Z",
    });

    render(<CampaignsSection />);

    await waitFor(() =>
      expect((screen.getByLabelText(/Physical postal address/i) as HTMLTextAreaElement).value).toBe(
        "123 Main St",
      ),
    );

    fireEvent.click(screen.getByLabelText("Allow campaigns from outreach@try.acme.example"));
    await waitFor(() => expect(toggleSpy).toHaveBeenCalledWith("acct-1", true));

    const postal = screen.getByLabelText(/Physical postal address/i);
    fireEvent.change(postal, { target: { value: "456 Oak Ave, Austin TX" } });
    fireEvent.blur(postal);
    await waitFor(() => expect(postalSpy).toHaveBeenCalledWith("456 Oak Ave, Austin TX"));

    fireEvent.change(screen.getByLabelText("Suppress email or domain"), {
      target: { value: "@competitor.example" },
    });
    fireEvent.click(screen.getByRole("button", { name: /^Add$/i }));
    await waitFor(() => expect(addSpy).toHaveBeenCalledWith("@competitor.example", null));

    // Clicking trash on an unsubscribe row shows the extra unsubscribe warning before removal
    fireEvent.click(screen.getByLabelText("Remove optedout@client.example"));
    expect(screen.getByText(/asked to unsubscribe/i)).toBeTruthy();
  });
});
