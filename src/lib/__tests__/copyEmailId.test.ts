import { beforeEach, describe, expect, it, vi } from "vitest";

const writeText = vi.hoisted(() => vi.fn());
const getEmailId = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/plugin-clipboard-manager", () => ({ writeText }));
vi.mock("@/lib/tauri", () => ({ api: { claude: { getEmailId } } }));

import { copyEmailId } from "@/lib/copyEmailId";
import { useUIStore } from "@/stores/uiStore";

const toasts = () => useUIStore.getState().toasts.map((t) => [t.type, t.message]);

describe("copyEmailId", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    useUIStore.setState({ toasts: [] });
  });

  it("copies the line exactly as Rust built it and names only the code", async () => {
    getEmailId.mockResolvedValue("cx-7k3qf2a · Dana: “Subject here”");
    await copyEmailId("acc-1", "INBOX", 7);
    expect(getEmailId).toHaveBeenCalledWith("acc-1", "INBOX", 7);
    expect(writeText).toHaveBeenCalledWith("cx-7k3qf2a · Dana: “Subject here”");
    expect(toasts()).toEqual([["success", "Copied cx-7k3qf2a"]]);
  });

  it("says why when the email has no ID, and leaves the clipboard alone", async () => {
    getEmailId.mockRejectedValue("This one has no ID.");
    await copyEmailId("acc-1", "[Gmail]/Drafts", 7);
    expect(writeText).not.toHaveBeenCalled();
    expect(toasts()).toEqual([["error", "This one has no ID."]]);
  });
});
