import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { api } from "@/lib/tauri";
import NotificationsSection from "../NotificationsSection";

vi.mock("@/lib/tauri", () => ({
  api: { system: {
    getNotifyCategories: vi.fn(),
    setNotifyCategories: vi.fn(),
    logClientError: vi.fn(),
  } },
}));

describe("NotificationsSection", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(api.system.getNotifyCategories).mockResolvedValue(["primary"]);
    vi.mocked(api.system.setNotifyCategories).mockImplementation(async (c) => c);
  });

  it("shows Primary on and the rest off by default", async () => {
    render(<NotificationsSection />);
    const primary = screen.getByRole("switch", { name: "Primary" });
    await waitFor(() => expect(primary).toBeEnabled());
    expect(primary).toHaveAttribute("aria-checked", "true");
    for (const name of ["Updates", "Social", "Promotions", "Junk"]) {
      expect(screen.getByRole("switch", { name })).toHaveAttribute("aria-checked", "false");
    }
  });

  it("adds and removes a category through the backend", async () => {
    render(<NotificationsSection />);
    const social = screen.getByRole("switch", { name: "Social" });
    await waitFor(() => expect(social).toBeEnabled());
    fireEvent.click(social);
    await waitFor(() => expect(social).toHaveAttribute("aria-checked", "true"));
    expect(api.system.setNotifyCategories).toHaveBeenLastCalledWith(["primary", "social"]);
    const primary = screen.getByRole("switch", { name: "Primary" });
    await waitFor(() => expect(primary).toBeEnabled());
    fireEvent.click(primary);
    await waitFor(() => expect(primary).toHaveAttribute("aria-checked", "false"));
    expect(api.system.setNotifyCategories).toHaveBeenLastCalledWith(["social"]);
  });

  it("keeps the old state and says so when saving fails", async () => {
    vi.mocked(api.system.setNotifyCategories).mockRejectedValue(new Error("disk"));
    render(<NotificationsSection />);
    const social = screen.getByRole("switch", { name: "Social" });
    await waitFor(() => expect(social).toBeEnabled());
    fireEvent.click(social);
    await screen.findByRole("alert");
    expect(social).toHaveAttribute("aria-checked", "false");
  });
});
