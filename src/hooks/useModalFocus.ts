import { useEffect, type RefObject } from "react";

export function useModalFocus(
  ref: RefObject<HTMLElement | null>,
  open: boolean,
) {
  useEffect(() => {
    const dialog = ref.current;
    if (!open || !dialog) return;
    const previous = document.activeElement;
    const focusable = () =>
      Array.from(
        dialog.querySelectorAll<HTMLElement>(
          'button:not(:disabled),input:not(:disabled),select:not(:disabled),textarea:not(:disabled),a[href],summary,[tabindex="0"]',
        ),
      ).filter(
        (el) =>
          !el.closest("[hidden],[inert]") &&
          el.tabIndex >= 0 &&
          el.getClientRects().length,
      );
    (
      dialog.querySelector<HTMLElement>("[data-initial-focus]") ??
      focusable()[0] ??
      dialog
    ).focus();
    const cycle = (event: KeyboardEvent) => {
      if (event.key !== "Tab" || event.defaultPrevented) return;
      const items = focusable();
      const first = items[0] ?? dialog,
        last = items[items.length - 1] ?? dialog;
      if (
        !dialog.contains(document.activeElement) ||
        document.activeElement === (event.shiftKey ? first : last)
      ) {
        event.preventDefault();
        (event.shiftKey ? last : first).focus();
      }
    };
    document.addEventListener("keydown", cycle);
    return () => {
      document.removeEventListener("keydown", cycle);
      if (previous instanceof HTMLElement && previous.isConnected)
        previous.focus();
    };
  }, [ref, open]);
}
