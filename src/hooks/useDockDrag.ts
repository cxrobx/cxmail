import { useCallback, useEffect, useRef, useState, type RefObject } from "react";

/**
 * Drag the docked composer by its header, using `right`/`bottom` offsets, NOT a transform: a
 * transform would trap its `fixed inset-0` overlays (gotcha #37).
 * Dragging stays in the page, never `data-tauri-drag-region`, which moves the OS window (gotcha
 * #51).
 */

export interface DockOffset {
  right: number;
  bottom: number;
}

/** Where the composer sits when docked — Tailwind's `right-6 bottom-0`. */
export const DOCKED: DockOffset = { right: 24, bottom: 0 };

const clamp = (v: number, lo: number, hi: number) => Math.min(Math.max(v, lo), hi);

/**
 * Keep the whole box inside the viewport. A box larger than the viewport pins
 * to the bottom-right rather than going negative, so the header can't be
 * pushed off the top of the window.
 */
export function clampDockOffset(
  offset: DockOffset,
  box: { w: number; h: number },
  viewport: { w: number; h: number },
): DockOffset {
  return {
    right: clamp(offset.right, 0, Math.max(0, viewport.w - box.w)),
    bottom: clamp(offset.bottom, 0, Math.max(0, viewport.h - box.h)),
  };
}

const same = (a: DockOffset | null, b: DockOffset | null) =>
  a === b || (!!a && !!b && a.right === b.right && a.bottom === b.bottom);

export function useDockDrag(boxRef: RefObject<HTMLElement | null>, enabled: boolean) {
  // null = docked. Held per compose, not persisted: a new message opens in the
  // dock, the same call SettingsDialog makes about re-centring on each open.
  const [offset, setOffset] = useState<DockOffset | null>(null);
  const [dragging, setDragging] = useState(false);
  const offsetRef = useRef(offset);
  offsetRef.current = offset;

  const measure = useCallback(() => {
    const rect = boxRef.current?.getBoundingClientRect();
    return {
      box: { w: rect?.width ?? 0, h: rect?.height ?? 0 },
      viewport: { w: window.innerWidth, h: window.innerHeight },
    };
  }, [boxRef]);

  const onMouseDown = useCallback(
    (e: React.MouseEvent) => {
      if (!enabled || e.button !== 0) return;
      // The header's buttons are buttons first.
      if ((e.target as HTMLElement).closest("button")) return;
      // Stops text selection, and keeps the caret in the editor while moving.
      e.preventDefault();
      // Double-click docks it. Read the second mousedown's click count, NOT `dblclick`, which a
      // header handler never hears because the overlay takes each mouseup.
      if (e.detail >= 2) {
        setOffset(null);
        return;
      }
      const start = { x: e.clientX, y: e.clientY, ...(offsetRef.current ?? DOCKED) };
      const { box } = measure();
      // Raise the overlay NOW, not on the first move: otherwise the email iframe swallows the
      // mousemove and mouseup and the drag never ends.
      setDragging(true);

      const onMove = (ev: MouseEvent) => {
        const next = clampDockOffset(
          { right: start.right - (ev.clientX - start.x), bottom: start.bottom - (ev.clientY - start.y) },
          box,
          { w: window.innerWidth, h: window.innerHeight },
        );
        setOffset((prev) => (same(prev, next) ? prev : next));
      };
      const onUp = () => {
        setDragging(false);
        document.removeEventListener("mousemove", onMove);
        document.removeEventListener("mouseup", onUp);
      };
      document.addEventListener("mousemove", onMove);
      document.addEventListener("mouseup", onUp);
    },
    [enabled, measure],
  );

  // Keep the box on screen when the window shrinks or the box grows. `enabled` is false while
  // minimized (box unmounted); re-running on restore observes the new element.
  useEffect(() => {
    if (!enabled || !offset) return;
    const reclamp = () => {
      const current = offsetRef.current;
      if (!current) return;
      const { box, viewport } = measure();
      const next = clampDockOffset(current, box, viewport);
      if (!same(current, next)) setOffset(next);
    };
    reclamp();
    window.addEventListener("resize", reclamp);
    const ro = typeof ResizeObserver !== "undefined" ? new ResizeObserver(reclamp) : null;
    if (ro && boxRef.current) ro.observe(boxRef.current);
    return () => {
      window.removeEventListener("resize", reclamp);
      ro?.disconnect();
    };
    // Re-subscribe only when docking or undocking, not on every move.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [enabled, offset === null, measure, boxRef]);

  return { offset, dragging, onMouseDown };
}
