import { api, type SessionHandoff, type SessionHarness } from "@/lib/tauri";
import { useUIStore } from "@/stores/uiStore";

export const HARNESS_LABELS: Record<SessionHarness, string> = {
  t3: "T3 Code",
  herdr: "Herdr",
  ghostty: "Claude Code in Ghostty",
};

function basename(path: string): string {
  return path.replace(/\/+$/, "").split("/").pop() || path;
}

/** The toast that says where a handoff landed. A wrong repo mapping is
 *  otherwise invisible: every window looks the same wherever it started. */
export function describeHandoff(h: SessionHandoff): { message: string; type: "success" | "error" } {
  if (h.kind === "t3") {
    const where = h.mapped ? basename(h.project) : "home folder";
    return { message: `Opened in T3${h.host ? ` on ${h.host}` : ""} (${where})`, type: "success" };
  }
  const app = HARNESS_LABELS[h.harness];
  if (h.missing_repo_path) {
    return {
      message: `Opened in ${app} — ${h.missing_repo_path} isn't there, so it started in the scratch folder`,
      type: "error",
    };
  }
  if (h.repo) {
    return { message: `Opened in ${app} — ${basename(h.repo.repo_path)} (${h.repo.source})`, type: "success" };
  }
  return { message: `Opened in ${app}`, type: "success" };
}

/** "Open in Session": the one handoff, sent where Settings → Open sessions in says. */
export async function openInSession(accountId: string, folder: string, uid: number): Promise<void> {
  const { addToast } = useUIStore.getState();
  addToast({ message: "Opening a session…", type: "info" });
  try {
    addToast(describeHandoff(await api.claude.openSession(accountId, folder, uid)));
  } catch (e) {
    const msg = e instanceof Error ? e.message : String(e);
    console.error("Open in Session failed:", msg);
    void api.system.logClientError("open-in-session", msg);
    addToast({ message: msg || "Failed to open a session", type: "error" });
  }
}
