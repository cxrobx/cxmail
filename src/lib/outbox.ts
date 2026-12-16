import { api } from "@/lib/tauri";
import { useMailStore } from "@/stores/mailStore";
import { useUIStore } from "@/stores/uiStore";
import type { OutgoingEmail } from "@/types/email";

export function refreshOutbox() {
  window.dispatchEvent(new CustomEvent("cxmail:scheduled-changed"));
}

/** Restoring never replaces an open editor. A durable copy remains in Outbox
 * until explicitly dismissed, even if the window closes during recovery. */
export async function restoreDelivery(
  id: number,
  local?: [string, OutgoingEmail],
) {
  const [accountId, email] = local ?? (await api.schedule.recover(id));
  const mail = useMailStore.getState();
  if (mail.isComposing || mail.inlineComposeTarget) {
    useUIStore.getState().addToast({
      type: "info",
      message:
        "Your other draft is still open. Restore this message from Outbox.",
    });
    return;
  }
  mail.openComposeWith({ recovery: { accountId, email } });
}

export async function undoDelivery(sendId: string) {
  const ui = useUIStore.getState();
  const local = ui.pendingSends.get(sendId)?.recovery;
  await api.compose.cancelSend(sendId);
  ui.takePendingSend(sendId);
  refreshOutbox();
  await restoreDelivery(Number(sendId), local);
}
