import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { api } from "@/lib/tauri";
import SessionHarnessSection from "../SessionHarnessSection";
import { describeHandoff } from "@/lib/openInSession";

vi.mock("@/lib/tauri", () => ({
  api: { system: {
    getSessionHarness: vi.fn(),
    setSessionHarness: vi.fn(),
    logClientError: vi.fn(),
  } },
}));

describe("SessionHarnessSection", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(api.system.getSessionHarness).mockResolvedValue("t3");
    vi.mocked(api.system.setSessionHarness).mockImplementation(async (h) => h);
  });

  it("shows the saved choice and switches through the backend", async () => {
    render(<SessionHarnessSection />);
    const t3 = screen.getByRole("radio", { name: "T3 Code" });
    await waitFor(() => expect(t3).toHaveAttribute("aria-checked", "true"));
    const herdr = screen.getByRole("radio", { name: "Herdr" });
    fireEvent.click(herdr);
    await waitFor(() => expect(herdr).toHaveAttribute("aria-checked", "true"));
    expect(api.system.setSessionHarness).toHaveBeenLastCalledWith("herdr");
    expect(t3).toHaveAttribute("aria-checked", "false");
    expect(screen.getByText(/opens Rex/)).toBeInTheDocument();
  });

  it("keeps the old choice and says so when saving fails", async () => {
    vi.mocked(api.system.setSessionHarness).mockRejectedValue(new Error("disk"));
    render(<SessionHarnessSection />);
    const t3 = screen.getByRole("radio", { name: "T3 Code" });
    await waitFor(() => expect(t3).toHaveAttribute("aria-checked", "true"));
    fireEvent.click(screen.getByRole("radio", { name: "Claude Code in Ghostty" }));
    await screen.findByRole("alert");
    expect(t3).toHaveAttribute("aria-checked", "true");
  });
});

describe("describeHandoff", () => {
  it("names the app and where it landed", () => {
    expect(describeHandoff({
      kind: "t3", thread_id: "t", url: "u", project: "/Users/x/Projects/cxmail", mapped: true, host: null,
    }).message).toBe("Opened in T3 (cxmail)");
    expect(describeHandoff({
      kind: "terminal", harness: "herdr", working_dir: "/w",
      repo: { repo_path: "/r/acme/", scope: "contact", source: "acme.example" }, missing_repo_path: null,
    }).message).toBe("Opened in Herdr — acme (acme.example)");
    const missing = describeHandoff({
      kind: "terminal", harness: "ghostty", working_dir: "/w", repo: null, missing_repo_path: "/gone",
    });
    expect(missing.type).toBe("error");
    expect(missing.message).toContain("Claude Code in Ghostty — /gone isn't there");
  });
});
