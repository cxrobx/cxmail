import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import { api } from "@/lib/tauri";
import { useUIStore } from "@/stores/uiStore";

/**
 * Copy ID: `cx-7k3qf2a · Dana: “Subject here”`. Pasted into any agent session,
 * the code alone names the email on every Mac. Rust builds the whole line
 * (`email_id.rs`): the sender and subject are a stranger's words, so they are
 * cleaned there and never added here.
 */
export async function copyEmailId(accountId: string, folder: string, uid: number): Promise<void> {
  const { addToast } = useUIStore.getState();
  try {
    const text = await api.claude.getEmailId(accountId, folder, uid);
    await writeText(text);
    addToast({ message: `Copied ${text.split(" ")[0]}`, type: "success" });
  } catch (e) {
    const msg = e instanceof Error ? e.message : String(e);
    console.error("Copy ID failed:", msg);
    addToast({ message: msg || "Couldn't copy the ID", type: "error" });
  }
}
