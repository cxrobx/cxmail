/**
 * An agent's propose_scheduled_send only snapshots drafts; this view is where a
 * person approves them (specs/scheduled-send-proposals.md). Pinned here: every
 * recipient — To, Cc and Bcc — is on screen, nothing is approved before a
 * click, and the approval carries the digest the person saw plus exactly the
 * items they unticked.
 */
import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import SendProposals from "@/components/mail/SendProposals";
import { api } from "@/lib/tauri";
import type { SendProposal } from "@/types/email";

vi.mock("@/lib/tauri", () => ({
  api: {
    schedule: {
      listProposals: vi.fn(),
      approveProposal: vi.fn(),
      rejectProposal: vi.fn(),
    },
  },
}));
const addToast = vi.fn();
vi.mock("@/stores/uiStore", () => ({
  useUIStore: { getState: () => ({ addToast }) },
}));

const list = api.schedule.listProposals as ReturnType<typeof vi.fn>;
const approve = api.schedule.approveProposal as ReturnType<typeof vi.fn>;
const reject = api.schedule.rejectProposal as ReturnType<typeof vi.fn>;

const item = (position: number, to: string, extra: Partial<SendProposal["items"][number]> = {}) => ({
  position,
  folder: "[Gmail]/Drafts",
  uid: 100 + position,
  draft_digest: "d",
  from_email: "me@example.com",
  from_name: "Me",
  to: [{ name: null, email: to }],
  cc: [],
  bcc: [],
  subject: `Intro ${position}`,
  body_preview: "Hello there",
  body_sha256: "b",
  status: "pending" as const,
  scheduled_email_id: null,
  note: null,
  ...extra,
});

const proposal: SendProposal = {
  id: "0b1d2c3e-1111-4222-8333-444455556666",
  account_id: "a",
  send_at: "2026-12-07T14:00:00.000Z",
  status: "pending",
  proposal_sha256: "f".repeat(64),
  proposed_by: "mcp",
  note: "PocketBuddy follow-ups",
  created_at: "2026-12-05T08:00:00.000Z",
  expires_at: "2026-12-07T08:00:00.000Z",
  decided_at: null,
  decided_by: null,
  items: [
    item(0, "ann@example.org", {
      cc: [{ name: "Cam", email: "cam@example.org" }],
      bcc: [{ name: null, email: "hidden@example.org" }],
    }),
    item(1, "bob@example.org"),
    item(2, "cat@example.org"),
  ],
};

beforeEach(() => {
  vi.clearAllMocks();
  list.mockResolvedValue([proposal]);
  approve.mockResolvedValue({ proposal: { ...proposal, status: "approved" }, scheduled: 2, stale: 0, rejected: 1, failed: 0 });
  reject.mockResolvedValue({ ...proposal, status: "rejected" });
});

describe("SendProposals", () => {
  it("shows every recipient, including Cc and Bcc, and approves nothing on render", async () => {
    render(<SendProposals onChanged={() => {}} />);
    expect(await screen.findByText(/3 emails proposed to send/)).toBeTruthy();
    expect(screen.getByText("ann@example.org")).toBeTruthy();
    expect(screen.getByText("Cam <cam@example.org>")).toBeTruthy();
    expect(screen.getByText("hidden@example.org")).toBeTruthy();
    expect(screen.getByText(/PocketBuddy follow-ups/)).toBeTruthy();
    expect(list).toHaveBeenCalledWith("pending");
    expect(approve).not.toHaveBeenCalled();
  });

  it("approves with the shown digest and only the unticked items rejected", async () => {
    const onChanged = vi.fn();
    render(<SendProposals onChanged={onChanged} />);
    await screen.findByText(/3 emails proposed/);
    await userEvent.click(screen.getByLabelText("Send “Intro 1”"));
    await userEvent.click(screen.getByRole("button", { name: "Approve 2" }));
    expect(approve).toHaveBeenCalledWith(proposal.id, proposal.proposal_sha256, [1]);
    expect(onChanged).toHaveBeenCalled();
  });

  it("rejects the whole proposal", async () => {
    render(<SendProposals onChanged={() => {}} />);
    await screen.findByText(/3 emails proposed/);
    await userEvent.click(screen.getByRole("button", { name: "Reject all" }));
    expect(reject).toHaveBeenCalledWith(proposal.id);
    expect(approve).not.toHaveBeenCalled();
  });

  it("expands a long email in full without ticking or unticking it, and flags a changed draft", async () => {
    const long = `${"word ".repeat(120)}the last line`;
    list.mockResolvedValue([
      {
        ...proposal,
        items: [item(0, "ann@example.org", { body_preview: long, draft_changed: true }), item(1, "bob@example.org")],
      },
    ]);
    render(<SendProposals onChanged={() => {}} />);
    const body = await screen.findByText(/the last line/);
    expect(body.className).toContain("line-clamp-3");
    expect(screen.getByText(/changed or was deleted after it was proposed/)).toBeTruthy();
    expect(screen.queryByText(/Nothing here can send/)).toBeNull();
    const box = screen.getAllByRole("checkbox")[0] as HTMLInputElement;
    expect(box.checked).toBe(true);
    await userEvent.click(screen.getByRole("button", { name: "Show full email" }));
    expect(body.className).not.toContain("line-clamp-3");
    expect(box.checked).toBe(true);
    await userEvent.click(screen.getByRole("button", { name: "Show less" }));
    expect(body.className).toContain("line-clamp-3");
  });

  it("offers only Reject when every draft changed since it was proposed", async () => {
    list.mockResolvedValue([
      { ...proposal, items: proposal.items.map((i) => ({ ...i, draft_changed: true })) },
    ]);
    render(<SendProposals onChanged={() => {}} />);
    expect(await screen.findByText(/Nothing here can send/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Approve/ })).toBeNull();
    expect(screen.getByRole("button", { name: "Reject all" })).toBeTruthy();
  });

  it("renders nothing when no proposal is pending", async () => {
    list.mockResolvedValue([]);
    const { container } = render(<SendProposals onChanged={() => {}} />);
    await vi.waitFor(() => expect(list).toHaveBeenCalled());
    expect(container.textContent).toBe("");
  });
});
