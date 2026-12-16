import { useEffect, useState } from "react";
import { useUIStore } from "@/stores/uiStore";
import { undoDelivery } from "@/lib/outbox";
import { api } from "@/lib/tauri";
import { listen } from "@tauri-apps/api/event";
import { motion, AnimatePresence } from "framer-motion";
import { X } from "lucide-react";

type SendFailedPayload = { sendId: string; error: string };

export default function UndoSendToast() {
  const { activeSend, setActiveSend } = useUIStore();
  const [progress, setProgress] = useState(100);
  const [failure, setFailure] = useState<{ subject: string; error: string } | null>(null);
  useEffect(() => {
    let disposed = false;
    const take = (id: string) => disposed ? undefined : useUIStore.getState().takePendingSend(id);
    const subscriptions = [
      listen<string>("send-completed", ({ payload }) => {
        const current = take(payload);
        if (!current) return;
        if (current.voiceLearning) {
          const { accountId, aiDraft, sentBody, recipientEmail } = current.voiceLearning;
          void api.ai.logReplyEdit(accountId, aiDraft, sentBody, recipientEmail).catch(() => {});
        }
      }),
      listen<string>("send-cancelled", ({ payload }) => { take(payload); }),
      listen<SendFailedPayload>("send-failed", ({ payload }) => {
        if (disposed) return;
        const current = take(payload.sendId);
        setFailure({
          subject: current?.subject || "(no subject)",
          error: payload.error || "Unknown SMTP error",
        });
      }),
    ];
    return () => {
      disposed = true;
      for (const subscription of subscriptions) void subscription.then((stop) => stop());
    };
  }, []);

  // Progress countdown
  useEffect(() => {
    if (!activeSend) {
      setProgress(100);
      return;
    }

    const { startedAt, delaySeconds } = activeSend;
    const totalMs = delaySeconds * 1000;

    const tick = () => {
      const elapsed = Date.now() - startedAt;
      const remaining = Math.max(0, 100 - (elapsed / totalMs) * 100);
      setProgress(remaining);

      if (remaining <= 0) {
        // Timer expired — backend will handle the actual send
        return;
      }
    };

    tick();
    const interval = setInterval(tick, 50);
    return () => clearInterval(interval);
  }, [activeSend]);

  const handleCancel = async () => {
    if (!activeSend || Date.now() >= activeSend.startedAt + activeSend.delaySeconds * 1000) return;
    try {
      await undoDelivery(activeSend.sendId);
    } catch (e) {
      useUIStore.getState().addToast({ type: "error", message: String(e) + " Check Outbox." });
    }
  };

  return (
    <AnimatePresence>
      {activeSend && (
        <motion.div
          key="active-send"
          initial={{ y: 80, opacity: 0 }}
          animate={{ y: 0, opacity: 1 }}
          exit={{ y: 80, opacity: 0 }}
          transition={{ type: "spring", damping: 25, stiffness: 300 }}
          className="fixed bottom-6 left-1/2 z-[100] -translate-x-1/2"
        >
          <div className="flex items-center gap-3 rounded-lg border border-border bg-surface px-4 py-3 shadow-2xl">
            <div className="flex-1">
              <div className="text-sm font-medium text-content">Sending...</div>
              <div className="mt-0.5 text-xs text-content-secondary truncate max-w-[200px]">
                {activeSend.subject}
              </div>
              {/* Progress bar */}
              <div className="mt-2 h-1 w-48 overflow-hidden rounded-full bg-elevated">
                <div
                  className="h-full rounded-full bg-accent transition-[width] duration-100 ease-linear"
                  style={{ width: `${progress}%` }}
                />
              </div>
            </div>
            {progress > 0 && <button
              onClick={handleCancel}
              className="shrink-0 rounded-md border border-[#555] px-3 py-1.5 text-sm font-medium text-content hover:bg-elevated"
            >
              Undo
            </button>}
            <button
              onClick={() => setActiveSend(null)}
              className="shrink-0 rounded p-1 text-content-muted hover:text-content"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
        </motion.div>
      )}
      {failure && (
        <motion.div
          key="send-failure"
          initial={{ y: 80, opacity: 0 }}
          animate={{ y: 0, opacity: 1 }}
          exit={{ y: 80, opacity: 0 }}
          transition={{ type: "spring", damping: 25, stiffness: 300 }}
          className="fixed bottom-6 left-1/2 z-[100] -translate-x-1/2"
        >
          <div className="flex items-start gap-3 rounded-lg border border-[#ff453a] bg-surface px-4 py-3 shadow-2xl max-w-[440px]">
            <div className="flex-1 min-w-0">
              <div className="text-sm font-medium text-[#ff6961]">Check Outbox</div>
              <div className="mt-0.5 text-xs text-content-secondary truncate">
                {failure.subject}
              </div>
              <div className="mt-1 text-xs text-content-secondary break-words">
                {failure.error}
              </div>
            </div>
            <button
              onClick={() => setFailure(null)}
              className="shrink-0 rounded p-1 text-content-muted hover:text-content"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
        </motion.div>
      )}
    </AnimatePresence>
  );
}
