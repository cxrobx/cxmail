import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import PersonalRules from "../PersonalRules";
import { api } from "@/lib/tauri";
import type { PersonalRuleOverview } from "@/types/personalRules";

vi.mock("@/lib/tauri", () => ({
  api: {
    rules: {
      personal: vi.fn(),
      previewPersonal: vi.fn(),
      activatePersonal: vi.fn(),
      dismissPersonal: vi.fn(),
      undoPersonal: vi.fn(),
    },
  },
}));
const pattern = {
  account_id: "studio",
  sender: "paper@example.org",
  target: "updates",
} as const;
const proposal = { pattern, account: "studio@example.org", examples: 3 };
const active: PersonalRuleOverview = {
  proposals: [],
  history: [
    {
      id: 18,
      account: proposal.account,
      pattern,
      state: "active",
      changes: 2,
      skip_files: true,
      skip_starred: true,
    },
  ],
};

describe("personal mail rules", () => {
  beforeEach(() => {
    vi.resetAllMocks();
    vi.mocked(api.rules.personal).mockResolvedValue({
      proposals: [proposal],
      history: [],
    });
    vi.mocked(api.rules.previewPersonal).mockResolvedValue({
      ids: [8, 9],
      count: 2,
      examples: ["Invoice 1", "Invoice 2"],
    });
  });
  it("requires an explicit review for each set of exclusions and defaults to future mail only", async () => {
    render(<PersonalRules />);
    expect(
      await screen.findByText(/Move mail from paper@example.org/),
    ).toBeInTheDocument();
    expect(screen.queryByText("Enable rule")).not.toBeInTheDocument();
    await userEvent.click(screen.getByText("Preview"));
    expect(await screen.findByText("Invoice 1")).toBeInTheDocument();
    expect(api.rules.activatePersonal).not.toHaveBeenCalled();
    await userEvent.click(screen.getByLabelText("Exclude attachments"));
    expect(screen.queryByText("Enable rule")).not.toBeInTheDocument();
    await userEvent.click(screen.getByText("Preview"));
    await userEvent.click(await screen.findByText("Enable rule"));
    await waitFor(() =>
      expect(api.rules.activatePersonal).toHaveBeenCalledWith(
        { pattern, skip_starred: true, skip_files: false },
        null,
      ),
    );
  });
  it("applies only exact reviewed IDs and clears the preview on a changed match set", async () => {
    vi.mocked(api.rules.activatePersonal).mockRejectedValue(
      new Error("Matches changed"),
    );
    render(<PersonalRules />);
    await userEvent.click(await screen.findByText("Preview"));
    await userEvent.click(await screen.findByLabelText(/Also apply/));
    await userEvent.click(screen.getByText(/Enable rule and update 2/));
    expect(api.rules.activatePersonal).toHaveBeenCalledWith(
      { pattern, skip_starred: true, skip_files: true },
      [8, 9],
    );
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Matches changed",
    );
    expect(screen.queryByText("Invoice 1")).not.toBeInTheDocument();
    expect(screen.getByText("Preview")).toBeInTheDocument();
  });
  it("shows conditional rollback result and never reactivates a rule", async () => {
    vi.mocked(api.rules.personal).mockResolvedValue(active);
    vi.mocked(api.rules.undoPersonal).mockResolvedValue(1);
    render(<PersonalRules />);
    await userEvent.click(await screen.findByText(/Personal rule history/));
    await userEvent.click(screen.getByText("Disable & undo"));
    expect(api.rules.undoPersonal).toHaveBeenCalledWith(18);
    expect(await screen.findByRole("status")).toHaveTextContent(
      /Restored 1 message/,
    );
    expect(api.rules.activatePersonal).not.toHaveBeenCalled();
  });
});
