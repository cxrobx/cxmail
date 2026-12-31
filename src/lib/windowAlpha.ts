/**
 * Pure transparency arithmetic, outside `uiStore` so `vaultLook.ts` can use it without an import
 * cycle that would rehydrate the store early. `uiStore` re-exports it.
 */

/**
 * A theme that can actually be painted. Everything downstream of
 * `resolveTheme` — the palette floors, `data-theme`, the native pin — is keyed
 * by this, never by the preference.
 */
export type Theme = "dark" | "light";

/**
 * Desktop show-through, 0 to 1; a dial, since the right value depends on the wallpaper. Separate
 * from `Theme`; 0 must stay reachable.
 * The default is below cxtasks' 0.38 because mail bodies render transparently, with text directly
 * on the glass.
 */
export const TRANSPARENCY_DEFAULT = 0.3;

/**
 * Light needs a much higher floor: light glass over a dark desktop turns grey and muted text
 * vanishes.
 * 0.82 keeps muted text at 3:1 over black; check `windowTransparency.test.ts` before lowering it.
 */
export const PANE_FLOOR: Record<Theme, number> = { dark: 0.25, light: 0.82 };

/**
 * How far the sidebar's alpha leads the content's, as a fraction of pane alpha so `t = 0` is fully
 * opaque.
 * cxtasks' boost would invert the bar into a trench with cxmail's palette (35 vs 28), so the dark
 * lead must stay under 0.2 (0.12 keeps margin).
 * Light is 0.05 for legibility: the sidebar holds most muted text.
 */
export const SIDEBAR_LEAD: Record<Theme, number> = { dark: 0.12, light: 0.05 };

/**
 * A NaN alpha paints a pane fully TRANSPARENT, and zustand `persist` rehydration validates
 * nothing, so clamp here.
 * Non-finite falls back to the default, not 0, so corrupt storage behaves like none.
 */
export function clampTransparency(value: number): number {
  if (!Number.isFinite(value)) return TRANSPARENCY_DEFAULT;
  return Math.min(1, Math.max(0, value));
}

/**
 * One slider to three alphas: SIDEBAR below content, SURFACE above it (it lies on content), all 1
 * at `t = 0`.
 * `floor` replaces `PANE_FLOOR` and in practice only raises it (vault palettes).
 */
export function transparencyToAlphas(
  transparency: number,
  theme: Theme,
  floor: number = PANE_FLOOR[theme],
) {
  const t = clampTransparency(transparency);
  const pane = 1 - t * (1 - floor);
  return {
    pane,
    sidebar: pane * (1 - t * SIDEBAR_LEAD[theme]),
    surface: pane + (1 - pane) * 0.5,
  };
}
