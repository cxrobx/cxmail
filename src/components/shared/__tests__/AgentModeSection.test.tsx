import { describe, it, expect, beforeEach, vi } from "vitest";
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import AgentModeSection, { nextAccountScope } from "../AgentModeSection";
import { useAccountStore } from "@/stores/accountStore";
import { api, type AgentModeConfig } from "@/lib/tauri";

const DEFAULT_CFG: AgentModeConfig = {
  enabled: false,
  allowlist: ["dana@kestrel.example"],
  replied_threads: true,
  require_actionable_for_replied: true,
  suppress_initial_push: true,
  accounts: [],
  max_concurrent: 2,
  max_daily_runs: 25,
  timeout_seconds: 600,
  runtime_mode: "approval-required",
  revision: 4,
  start_id: null,
};

describe("AgentModeSection", () => {
  beforeEach(() => {
    vi.restoreAllMocks();
  });

  it("loads config and activity, toggles Agent Mode, and adds/removes allowlist entries", async () => {
    const getSpy = vi.spyOn(api.system, "getAgentModeConfig").mockResolvedValue(DEFAULT_CFG);
    const setSpy = vi
      .spyOn(api.system, "setAgentModeConfig")
      .mockImplementation(async (cfg) => cfg);
    vi.spyOn(api.system, "listAgentModeRuns").mockResolvedValue({
      active: true,
      daily_runs: 1,
      runs: [
        {
          id: "am_1",
          account_id: "a",
          folder_name: "INBOX",
          uid: 10,
          from_email: "dana@kestrel.example",
          from_name: "Dana",
          subject: "Course launch",
          trigger_reason: "allowlist",
          status: "ready",
          t3_thread_id: "t-1",
          session_url: "https://app.t3.codes/threads/env-1/t-1",
          project: "/Users/cx/Projects/kestrel-site",
          summary: "Prepared launch checklist and reply draft.",
          question: null,
          draft_folder: "Drafts",
          draft_uid: 9,
          error: null,
          created: 1766000000,
          finished: 1766000040,
        },
      ],
    });
    const openSpy = vi.spyOn(api.system, "openAgentSessionUrl").mockResolvedValue();

    render(<AgentModeSection />);

    await waitFor(() => expect(getSpy).toHaveBeenCalled());
    expect(screen.getByText("dana@kestrel.example")).toBeInTheDocument();
    expect(screen.getByText("Course launch")).toBeInTheDocument();
    expect(screen.getByText("Prepared launch checklist and reply draft.")).toBeInTheDocument();

    fireEvent.click(screen.getByLabelText("Enable Agent Mode"));
    await waitFor(() =>
      expect(setSpy).toHaveBeenCalledWith(expect.objectContaining({ enabled: true })),
    );

    const input = screen.getByPlaceholderText("dana@kestrel.example or @kestrel.example");
    fireEvent.change(input, { target: { value: "@kestrel.example" } });
    fireEvent.click(screen.getByRole("button", { name: /add/i }));
    await waitFor(() =>
      expect(setSpy).toHaveBeenCalledWith(
        expect.objectContaining({ allowlist: ["dana@kestrel.example", "@kestrel.example"] }),
      ),
    );

    fireEvent.click(screen.getByRole("button", { name: /t3/i }));
    await waitFor(() =>
      expect(openSpy).toHaveBeenCalledWith("https://app.t3.codes/threads/env-1/t-1"),
    );
  });

  it("offers only the approval-required runtime mode", async () => {
    vi.spyOn(api.system, "getAgentModeConfig").mockResolvedValue(DEFAULT_CFG);
    vi.spyOn(api.system, "listAgentModeRuns").mockResolvedValue(null);

    render(<AgentModeSection />);
    const select = await screen.findByLabelText("What the agent may do");
    expect(select).toHaveValue("approval-required");
    expect(
      Array.from((select as HTMLSelectElement).options).map((o) => o.value),
    ).toEqual(["approval-required"]);
  });

  it("reloads the settings when they changed somewhere else", async () => {
    const changed = { ...DEFAULT_CFG, allowlist: ["@kestrel.example"], revision: 5 };
    const getSpy = vi
      .spyOn(api.system, "getAgentModeConfig")
      .mockResolvedValueOnce(DEFAULT_CFG)
      .mockResolvedValueOnce(changed);
    vi.spyOn(api.system, "listAgentModeRuns").mockResolvedValue(null);
    vi.spyOn(api.system, "setAgentModeConfig").mockRejectedValue(
      "Agent Mode settings changed somewhere else. Reload them and try again.",
    );

    render(<AgentModeSection />);
    fireEvent.click(await screen.findByLabelText("Enable Agent Mode"));

    expect(await screen.findByRole("alert")).toHaveTextContent("changed somewhere else");
    await waitFor(() => expect(getSpy).toHaveBeenCalledTimes(2));
    expect(await screen.findByText("@kestrel.example")).toBeInTheDocument();
    expect(screen.queryByText("dana@kestrel.example")).not.toBeInTheDocument();
  });
  it("never widens the account scope to all by deselecting the last account (N8)", () => {
    const all = ["a", "b"];
    expect(nextAccountScope([], all, "a")).toEqual(["b"]);
    expect(nextAccountScope(["b"], all, "b")).toBeNull();
    expect(nextAccountScope(["b"], all, "a")).toEqual(["b", "a"]);
  });

  it("refuses to deselect the last account and offers All active accounts explicitly (N8)", async () => {
    useAccountStore.setState({
      accounts: [
        { id: "a", email: "one@example.org", hidden_from_aggregates: false },
        { id: "b", email: "two@example.org", hidden_from_aggregates: false },
      ] as never,
    });
    vi.spyOn(api.system, "getAgentModeConfig").mockResolvedValue({ ...DEFAULT_CFG, accounts: ["b"] });
    vi.spyOn(api.system, "listAgentModeRuns").mockResolvedValue(null);
    const setSpy = vi.spyOn(api.system, "setAgentModeConfig").mockImplementation(async (cfg) => cfg);

    render(<AgentModeSection />);
    fireEvent.click(await screen.findByRole("button", { name: "two@example.org" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Keep at least one account selected");
    expect(setSpy).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "All active accounts" }));
    await waitFor(() => expect(setSpy).toHaveBeenCalledWith(expect.objectContaining({ accounts: [] })));
    useAccountStore.setState({ accounts: [] });
  });
});
