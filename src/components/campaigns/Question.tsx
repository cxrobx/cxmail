import { useState, type ReactNode } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import { cn } from "@/lib/utils";

export const button =
  "inline-flex shrink-0 items-center justify-center gap-1.5 whitespace-nowrap rounded-md px-3 py-1.5 text-[13px] font-semibold outline-none transition-colors focus-visible:ring-2 focus-visible:ring-accent focus-visible:ring-offset-1 focus-visible:ring-offset-base-solid disabled:opacity-40";
export const primary = cn(button, "bg-accent text-white hover:bg-accent-hover");
export const quiet = cn(button, "bg-elevated text-content hover:bg-border");
export const danger = cn(button, "bg-error text-black hover:opacity-90");
export const link =
  "rounded-sm text-[13px] font-medium text-accent outline-none hover:underline focus-visible:ring-2 focus-visible:ring-accent disabled:opacity-40";

/** One question over the campaign. Escape and a click outside mean "not now". */
export function Question({
  title,
  children,
  busy = false,
  onClose,
}: {
  title: string;
  children: ReactNode;
  busy?: boolean;
  onClose: () => void;
}) {
  const [from] = useState(() => document.activeElement as HTMLElement | null);
  return (
    <Dialog.Root open onOpenChange={(open) => !open && !busy && onClose()}>
      <Dialog.Portal>
        <Dialog.Overlay className="fixed inset-0 z-50 bg-overlay" />
        <Dialog.Content
          aria-describedby={undefined}
          // Single-key mail shortcuts look for this before they act.
          aria-modal="true"
          onCloseAutoFocus={(e) => {
            e.preventDefault();
            const back = from?.isConnected && from !== document.body ? from : null;
            (back ?? document.querySelector<HTMLElement>("[data-person][aria-current]"))?.focus();
          }}
          className="fixed left-1/2 top-1/2 z-50 max-h-[85vh] w-[400px] max-w-[calc(100vw-32px)] -translate-x-1/2 -translate-y-1/2 space-y-3 overflow-y-auto rounded-xl border border-border bg-surface-solid p-5 text-[13px] leading-relaxed text-content shadow-macos-lg outline-none"
        >
          <Dialog.Title className="text-base font-semibold leading-snug text-content">{title}</Dialog.Title>
          {children}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

/** "Are you sure", for what can't be undone. */
export function Confirm({
  title,
  message,
  action,
  keep = "Cancel",
  destructive = false,
  busy,
  error,
  onConfirm,
  onClose,
}: {
  title: string;
  message: string;
  action: string;
  keep?: string;
  destructive?: boolean;
  busy: boolean;
  error?: string | null;
  onConfirm: () => void;
  onClose: () => void;
}) {
  return (
    <Question title={title} busy={busy} onClose={onClose}>
      <p className="text-content-secondary">{message}</p>
      <Problem text={error} />
      <div className="flex justify-end gap-2 pt-1">
        <button type="button" className={quiet} disabled={busy} onClick={onClose}>
          {keep}
        </button>
        <button type="button" className={destructive ? danger : primary} disabled={busy} onClick={onConfirm}>
          {action}
        </button>
      </div>
    </Question>
  );
}

export function Problem({ text }: { text?: string | null }) {
  if (!text) return null;
  return (
    <p role="alert" className="rounded-lg bg-error/10 px-3 py-2 text-error">
      {text}
    </p>
  );
}
