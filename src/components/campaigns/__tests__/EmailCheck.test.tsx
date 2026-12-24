import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import EmailCheck from "../EmailCheck";
import { api } from "@/lib/tauri";
import type { CampaignDetail, CheckedEmail } from "@/types/campaigns";

vi.mock("@/lib/tauri", () => ({ api: { campaigns: { sendAnyway: vi.fn() } } }));

const email = (id: number, over: Partial<CheckedEmail> = {}): CheckedEmail => ({
  recipient_id: id,
  email: `p${id}@example.org`,
  subject: `Subject ${id}`,
  state: "held",
  reasons: ["the subject is too long"],
  content_sha256: "ab".repeat(32),
  can_allow: true,
  ...over,
});
const check = (emails: CheckedEmail[], passed = 74) => ({
  passed,
  held: emails.filter((e) => e.state === "held").length,
  unchecked: emails.filter((e) => e.state === "unchecked").length,
  allowed: emails.filter((e) => e.state === "allowed").length,
  checked_at: null,
  emails,
});
const show = (emails: CheckedEmail[], passed?: number) => {
  const onChanged = vi.fn();
  const onError = vi.fn();
  render(
    <EmailCheck check={check(emails, passed)} campaignId="cmp_1" onChanged={onChanged} onError={onError} />,
  );
  return { onChanged, onError };
};

describe("email check", () => {
  it("stays away when the check isn't used or nothing is left to send", () => {
    const { container } = render(
      <EmailCheck check={null} campaignId="cmp_1" onChanged={() => {}} onError={() => {}} />,
    );
    expect(container.innerHTML).toBe("");
    show([], 0);
    expect(screen.queryByLabelText("Email check")).toBeNull();
  });

  it("says what won't send and why", () => {
    show([
      email(1),
      email(2, { state: "unchecked", reasons: [], can_allow: false }),
      email(3, { state: "allowed", can_allow: false }),
    ]);
    expect(
      screen.getByText("Email check: 74 passed · 1 held · 1 not checked yet · 1 sending anyway"),
    ).toBeTruthy();
    expect(screen.getByText("The subject is too long")).toBeTruthy();
    expect(screen.getByText("Not checked yet")).toBeTruthy();
    expect(screen.getByText("You chose to send this anyway. The subject is too long")).toBeTruthy();
    expect(screen.getAllByRole("button")).toHaveLength(1);
  });

  it("sends a held email only after a second click, with the words on screen", async () => {
    const next = { summary: { id: "cmp_1" } } as CampaignDetail;
    vi.mocked(api.campaigns.sendAnyway).mockResolvedValueOnce(next).mockRejectedValueOnce("this email changed");
    const { onChanged, onError } = show([email(1), email(2)]);
    fireEvent.click(screen.getAllByText("Send anyway")[0]);
    expect(api.campaigns.sendAnyway).not.toHaveBeenCalled();
    fireEvent.click(screen.getByText("Confirm send"));
    await waitFor(() => expect(onChanged).toHaveBeenCalledWith(next));
    expect(api.campaigns.sendAnyway).toHaveBeenCalledWith("cmp_1", 1, "ab".repeat(32));
    fireEvent.click(screen.getAllByText("Send anyway")[1]);
    fireEvent.click(screen.getByText("Confirm send"));
    await waitFor(() => expect(onError).toHaveBeenCalledWith("this email changed"));
    expect(onChanged).toHaveBeenCalledTimes(1);
  });

  it("moves the confirmation to whichever email was clicked last", () => {
    vi.mocked(api.campaigns.sendAnyway).mockClear();
    show([email(1), email(2)]);
    fireEvent.click(screen.getAllByText("Send anyway")[0]);
    fireEvent.click(screen.getByText("Send anyway"));
    expect(screen.getAllByText("Confirm send")).toHaveLength(1);
    expect(api.campaigns.sendAnyway).not.toHaveBeenCalled();
  });

  it("shows five and offers the rest", () => {
    show([1, 2, 3, 4, 5, 6, 7].map((n) => email(n)));
    expect(screen.queryByText("Subject 7")).toBeNull();
    fireEvent.click(screen.getByText("Show all 7"));
    expect(screen.getByText("Subject 7")).toBeTruthy();
  });
});
