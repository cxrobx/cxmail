import { create } from "zustand";
import { persist } from "zustand/middleware";
import { listen } from "@tauri-apps/api/event";
import { api } from "@/lib/tauri";
import {
  clampTransparency,
  transparencyToAlphas,
  TRANSPARENCY_DEFAULT,
  type Theme,
} from "@/lib/windowAlpha";
import {
  deriveVaultTheme,
  parseVaultPalette,
  samePalette,
  VAULT_VARS,
  type VaultPalette,
  type VaultTheme,
} from "@/lib/vaultLook";
import { isNamedTheme, NAMED_THEMES, type NamedThemeId } from "@/lib/namedThemes";

export { TRANSPARENCY_DEFAULT, transparencyToAlphas, type Theme };

export type DensityMode = "comfortable" | "compact" | "ultra-compact";

/**
 * What the user chose. `system` and `vault` are deferrals and must go through `resolveTheme`
 * before reaching floors or CSS. `vault` with no palette yet resolves like `system`.
 */
export type ThemePreference = Theme | "system" | "vault" | NamedThemeId;

export { isNamedTheme };

/** Every preference the store accepts, for validating a persisted value. */
export function isThemePreference(value: unknown): value is ThemePreference {
  return value === "light" || value === "dark" || value === "system" || value === "vault" || isNamedTheme(value);
}

/**
 * True when the preference paints inline variables. Anything setting `data-theme` below `<html>`
 * must use a value matching no CSS block, or it hides the palette (gotcha #65).
 */
export function paintsOwnPalette(preference: ThemePreference): boolean {
  return preference === "vault" || isNamedTheme(preference);
}

/** Where the vault palette in use came from: Onyx just now, the copy kept from
 * last time (Onyx not answering), or nowhere. */
export type VaultLookSource = "onyx" | "cache" | "none";

/** Onyx's default address — its server's default port. */
export const ONYX_URL_DEFAULT = "http://127.0.0.1:8899";

const DARK_QUERY = "(prefers-color-scheme: dark)";

/**
 * Guarded because jsdom lacks `matchMedia` and an unguarded read breaks every store test at
 * import. `dark` matches the store default, `lib.rs` and `tauri.conf.json`.
 */
function systemTheme(): Theme {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") return "dark";
  return window.matchMedia(DARK_QUERY).matches ? "dark" : "light";
}

/** Collapse a preference to the theme that actually gets painted. */
export function resolveTheme(preference: ThemePreference): Theme {
  if (preference === "vault") return useUIStore.getState().vaultLook?.mode ?? systemTheme();
  if (isNamedTheme(preference)) return NAMED_THEMES[preference].palette.mode;
  return preference === "system" ? systemTheme() : preference;
}

/**
 * The derived vault palette, or `null`. Module state because `applyWindow` and `applyGlass` run
 * every slider frame. Only `applyTheme` writes it.
 */
let activeVault: VaultTheme | null = null;

/**
 * Sets or removes the vault tokens as inline properties on `<html>`, clearing first so a rejected
 * accent doesn't inherit the old one.
 * Works only because `AppLayout`'s root `data-theme` is the preference (`"vault"`, matching no
 * block), not the resolved theme.
 */
function paintVaultVars(vault: VaultTheme | null): void {
  if (typeof document === "undefined") return;
  const root = document.documentElement;
  for (const name of VAULT_VARS) root.style.removeProperty(name);
  if (!vault) return;
  for (const [name, value] of Object.entries(vault.vars)) root.style.setProperty(name, value);
}


/**
 * The message body gets a second dial, as a veil, since its text lands directly on the glass. It
 * can only ADD opacity (one blur per window).
 * A veil, not a `--alpha-pane` override: `--color-base` resolves at `:root`, so an override
 * silently does nothing.
 *     (1 − under)(1 − veil) = 1 − target ⇒ veil = (target − under) / (1 − under)
 * Two veils: single view on `bg-base`, thread cards on `bg-surface` over it (surface-coloured, or
 * the card turns two-tone).
 */
export function emailVeilAlphas(transparency: number, emailTransparency: number, theme: Theme) {
  const windowT = clampTransparency(transparency);
  // No explicit cap needed: a glassier email dial solves to a negative alpha, which `solveVeil`
  // clamps to 0.
  const emailT = clampTransparency(emailTransparency);
  const w = transparencyToAlphas(windowT, theme);
  const e = transparencyToAlphas(emailT, theme);
  const cardUnder = 1 - (1 - w.pane) * (1 - w.surface);
  const cardTarget = 1 - (1 - e.pane) * (1 - e.surface);
  return { pane: solveVeil(w.pane, e.pane), card: solveVeil(cardUnder, cardTarget) };
}

/**
 * Alpha needed to raise coverage `under` to `target`; returns nothing if already opaque (avoids
 * divide by zero). The clamp at 0 IS the email dial's cap and absorbs float error.
 */
function solveVeil(under: number, target: number): number {
  if (under >= 1) return 0;
  return Math.min(1, Math.max(0, (target - under) / (1 - under)));
}

/**
 * Re-run on every theme change (`PANE_FLOOR` is theme-dependent).
 * Write CSS FIRST, never gated on the native call, so drags stay smooth and a failed IPC can't
 * strand the window half-transparent.
 */
export function applyWindow(transparency: number, theme: Theme, emailTransparency: number): void {
  const windowT = effectiveTransparency(transparency);
  // A vault palette may need a higher floor. Veils don't: the floor cancels out of `solveVeil`,
  // pinned by `vaultLook.test.ts`.
  const { pane, sidebar, surface } = transparencyToAlphas(windowT, theme, activeVault?.paneFloor);
  // Reduce Transparency pins both dials to 0, so the veils are 0 there too —
  // everything they would sit on is already opaque.
  const veil = emailVeilAlphas(windowT, effectiveTransparency(emailTransparency), theme);
  const root = document.documentElement;
  root.style.setProperty("--alpha-pane", String(pane));
  root.style.setProperty("--alpha-sidebar", String(sidebar));
  root.style.setProperty("--alpha-surface", String(surface));
  root.style.setProperty("--alpha-email-veil", String(veil.pane));
  root.style.setProperty("--alpha-email-veil-card", String(veil.card));
  applyGlass(transparency, theme);
}

/**
 * Blur radius follows the same slider, since more transparency needs more blur.
 * Past about 48 the wallpaper becomes featureless smoke; the floor is 10 because a sharp desktop
 * looks like a fault. `glass_macos::BLUR_MIN/MAX` is only a sanity bound.
 */
const BLUR_RADIUS_MIN = 10;
const BLUR_RADIUS_MAX = 48;

export function transparencyToBlurRadius(transparency: number): number {
  // `clampTransparency`, not a bare `Math.min`/`Math.max` pair: those pass NaN
  // straight through, `Math.round(NaN)` is NaN, and NaN reaches `invoke` as
  // JSON `null`, which serde refuses for a `u8` — so a corrupt `cxmail-ui`
  // entry would take the blur out entirely. Using the clamp the alphas use also
  // keeps the dial's two outputs agreeing on what a corrupt value means: the
  // DEFAULT, for both. (cxtasks maps NaN to the floor, which here would pair
  // default-translucent panes with the thinnest blur.)
  const t = clampTransparency(transparency);
  return Math.round(BLUR_RADIUS_MIN + t * (BLUR_RADIUS_MAX - BLUR_RADIUS_MIN));
}

/**
 * Opaque base RGB per theme. Must track `--bg-primary` in `globals.css` and the launch colour in
 * `lib.rs`; `glass.test.ts` fails on drift.
 */
export const THEME_BASE_RGB: Record<Theme, readonly [number, number, number]> = {
  dark: [28, 26, 23],
  light: [248, 247, 245],
};

/**
 * Glass waits for first paint: a clear window around an empty webview is bare wallpaper (gotcha
 * #59). `lib.rs` boots opaque; `startGlass` flips it.
 * `lastSent` avoids IPC on every slider frame.
 */
let glassReady = false;
let lastSent: { enabled: boolean; radius: number; theme: Theme; base: string } | null = null;

/**
 * macOS Reduce transparency pins the EFFECTIVE transparency to 0, CSS too, else translucent panes
 * sit over an opaque window (`glass_macos::set_state`).
 * The stored slider is not moved, so turning it off restores the user's setting.
 */
let reduceTransparency = false;

/** What the window should actually render at, once accessibility has its say. */
function effectiveTransparency(transparency: number): number {
  return reduceTransparency ? 0 : transparency;
}

/**
 * Glass is truly off at transparency 0, giving a normal window and shadow. Failures are swallowed
 * (no Tauri bridge in `vite dev` or vitest).
 */
export function applyGlass(transparency: number, theme: Theme): void {
  if (!glassReady) return;
  const t = clampTransparency(effectiveTransparency(transparency));
  const enabled = t > 0;
  const radius = transparencyToBlurRadius(t);
  // Use the vault's ground colour while worn, so window and panes match; it is part of the send
  // guard.
  const rgb = activeVault?.base ?? THEME_BASE_RGB[theme];
  const base = rgb.join(" ");
  if (
    lastSent !== null &&
    lastSent.enabled === enabled &&
    lastSent.radius === radius &&
    lastSent.theme === theme &&
    lastSent.base === base
  ) {
    return;
  }
  // Radius-only when nothing else moved: the common case during a drag, and it
  // skips re-running the window setup (opacity, background, shadow).
  const radiusOnly =
    lastSent !== null &&
    lastSent.enabled &&
    enabled &&
    lastSent.theme === theme &&
    lastSent.base === base;
  lastSent = { enabled, radius, theme, base };
  try {
    const call = radiusOnly ? api.glass.setRadius(radius) : api.glass.set(enabled, radius, rgb);
    void call.catch(() => {
      // Not macOS, or the window is gone. The CSS half still applied.
    });
  } catch {
    // No Tauri runtime at all. CSS-only transparency is the correct degradation.
  }
}

/** Arm glass once after first paint; `main.tsx` calls it behind a double `requestAnimationFrame`. */
export function startGlass(): void {
  const paint = () => {
    const { transparency, emailTransparency, theme } = useUIStore.getState();
    applyWindow(transparency, resolveTheme(theme), emailTransparency);
  };

  // Read the accessibility setting BEFORE arming, so a user who has it on never
  // sees a frame of glass. A failed read means not-macOS or no Tauri bridge,
  // and `false` is the right answer for both.
  try {
    void api.glass
      .reduceTransparency()
      .catch(() => false)
      .then((on) => {
        reduceTransparency = on;
        glassReady = true;
        paint();
      });
  } catch {
    glassReady = true;
    paint();
  }

  // Someone turns this on because they are struggling NOW, so it has to apply
  // without a relaunch. The native half is the observer in `glass_macos`; this
  // is the CSS half.
  try {
    void listen<boolean>("reduce-transparency-changed", (event) => {
      reduceTransparency = event.payload;
      // The guard in `applyGlass` compares against the last values SENT, and
      // the native side has already moved underneath it — so clear it, or a
      // flip back to glass can be skipped as a no-op and leave the window opaque.
      lastSent = null;
      paint();
    }).catch(() => {
      // No Tauri event bus. The hydrate read above still applied.
    });
  } catch {
    // Same, thrown synchronously.
  }
}

/**
 * Push the theme to all three layers: `data-theme` CSS, theme-dependent pane alphas, and AppKit's
 * `NSApp.appearance` (NSMenu, sheets, scrollbars). Glass-off repaint follows too.
 */
export function applyTheme(
  preference: ThemePreference,
  vaultLook: VaultPalette | null = useUIStore.getState().vaultLook,
): void {
  const palette =
    preference === "vault" ? vaultLook : isNamedTheme(preference) ? NAMED_THEMES[preference].palette : null;
  const theme = palette?.mode ?? resolveTheme(preference === "vault" ? "system" : preference);
  // Palette, `data-theme` and alphas together, before anything paints: the
  // floor and the window colour below both read `activeVault`.
  activeVault = palette ? deriveVaultTheme(palette) : null;
  paintVaultVars(activeVault);
  document.documentElement.setAttribute("data-theme", theme);
  const { transparency, emailTransparency } = useUIStore.getState();
  applyWindow(transparency, theme, emailTransparency);
  // Fire-and-forget with a try: `invoke` throws SYNCHRONOUSLY without the Tauri bridge, which a
  // bare `.catch()` misses.
  try {
    // Use the PREFERENCE, not `theme`: under `system` (or `vault` with no palette) clear the pin,
    // or `prefers-color-scheme` freezes and `watchSystemTheme` goes silent.
    const followsSystem = preference === "system" || (preference === "vault" && !palette);
    void api.appearance.setNative(followsSystem ? null : theme === "dark").catch(() => {
      // Not macOS, or no window yet. The CSS half still applied.
    });
  } catch {
    // No Tauri runtime at all. CSS-only theming is the correct degradation.
  }
}

/**
 * Registered at module load so the pre-render window is watched; never torn down. It reads the
 * preference at fire time, avoiding stale closures.
 */
function watchSystemTheme(): void {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") return;
  window.matchMedia(DARK_QUERY).addEventListener("change", () => {
    const { theme, vaultLook } = useUIStore.getState();
    if (theme === "system" || (theme === "vault" && !vaultLook)) applyTheme(theme);
  });
}
watchSystemTheme();

interface ActiveSend {
  recovery?: [string, import("@/types/email").OutgoingEmail];
  sendId: string;
  subject: string;
  startedAt: number;
  delaySeconds: number;
  /** Captured at send-click time. Logged on send-completed only — never on cancel/fail. */
  voiceLearning?: {
    accountId: string;
    aiDraft: string;
    sentBody: string;
    recipientEmail?: string | null;
  };
}

export interface Toast {
  id: string;
  message: string;
  type: "success" | "error" | "info";
  action?: { label: string; onClick: () => void };
  /** null keeps a toast visible until its owner or the user dismisses it. */
  duration?: number | null;
}

interface UIState {
  sidebarWidth: number;
  sidebarCollapsed: boolean;
  listPaneHeight: number;
  messageListWidth: number;
  theme: ThemePreference;
  density: DensityMode;
  /** 0 = fully opaque, 1 = as translucent as the current theme allows. */
  transparency: number;
  /** How see-through the MESSAGE BODY may be, on the same 0 → 1 scale as
   * `transparency` and never more see-through than it (`emailVeilAlphas`). */
  emailTransparency: number;
  /**
   * Last Onyx vault palette, persisted to paint the first frame and to hold while Onyx is off.
   * Re-validated on rehydrate, since these values become CSS.
   */
  vaultLook: VaultPalette | null;
  /** Where `vaultLook` came from on the latest check. Not persisted. */
  vaultLookSource: VaultLookSource;
  /** Where to ask Onyx. Loopback only — the Rust side refuses anything else. */
  onyxUrl: string;
  /** The settings dialog. Chrome state like the rest of this store. */
  settingsOpen: boolean;
  undoSendDelaySeconds: number;
  activeSend: ActiveSend | null;
  // Closing or replacing the visible toast must not lose a pending send.
  pendingSends: Map<string, ActiveSend>;
  takePendingSend: (sendId: string) => ActiveSend | undefined;
  showShortcutSheet: boolean;
  calendarFullScreen: boolean;
  /** Last account used as From on a sent/scheduled compose — the new-compose
   * default when no account context (unified inbox) exists. */
  lastFromAccountId: string | null;
  /** Last 8 Enter-committed search queries, newest first (persisted). */
  recentSearches: string[];
  /** Last 8 command-palette command ids run, newest first (persisted). */
  recentCommandIds: string[];
  /** Sidebar account folders the user has opened (persisted). A folder is
   * closed unless it is listed here, so a new folder starts out of the way. */
  expandedAccountFolders: string[];
  toasts: Toast[];
  setSidebarWidth: (w: number) => void;
  toggleSidebar: () => void;
  toggleShortcutSheet: () => void;
  toggleCalendarFullScreen: () => void;
  setListPaneHeight: (h: number) => void;
  setMessageListWidth: (w: number) => void;
  setTheme: (theme: ThemePreference) => void;
  setDensity: (density: DensityMode) => void;
  setTransparency: (value: number) => void;
  setEmailTransparency: (value: number) => void;
  /** Record a vault-look check: a palette from Onyx, or `null` for "Onyx did
   * not answer" — which keeps the palette already held and marks it cached. */
  setVaultLook: (palette: VaultPalette | null) => void;
  setOnyxUrl: (url: string) => void;
  setSettingsOpen: (open: boolean) => void;
  setUndoSendDelay: (seconds: number) => void;
  setActiveSend: (send: ActiveSend | null) => void;
  setLastFromAccountId: (id: string) => void;
  addRecentSearch: (query: string) => void;
  addRecentCommand: (id: string) => void;
  toggleAccountFolder: (name: string) => void;
  addToast: (toast: Omit<Toast, "id">) => string;
  removeToast: (id: string) => void;
}

export const useUIStore = create<UIState>()(
  persist(
    (set) => ({
      sidebarWidth: 240,
      sidebarCollapsed: false,
      listPaneHeight: 40,
      messageListWidth: 500,
      theme: "dark",
      density: "comfortable",
      transparency: TRANSPARENCY_DEFAULT,
      emailTransparency: TRANSPARENCY_DEFAULT,
      vaultLook: null,
      vaultLookSource: "none",
      onyxUrl: ONYX_URL_DEFAULT,
      settingsOpen: false,
      undoSendDelaySeconds: 5,
      activeSend: null,
      pendingSends: new Map(),
      showShortcutSheet: false,
      calendarFullScreen: false,
      lastFromAccountId: null,
      recentSearches: [],
      recentCommandIds: [],
      expandedAccountFolders: [],
      toasts: [],
      setSidebarWidth: (sidebarWidth) => set({ sidebarWidth }),
      toggleShortcutSheet: () =>
        set((state) => ({ showShortcutSheet: !state.showShortcutSheet })),
      toggleSidebar: () =>
        set((state) => ({ sidebarCollapsed: !state.sidebarCollapsed })),
      toggleCalendarFullScreen: () =>
        set((state) => ({ calendarFullScreen: !state.calendarFullScreen })),
      setListPaneHeight: (listPaneHeight) => set({ listPaneHeight }),
      setMessageListWidth: (messageListWidth) => set({ messageListWidth }),
      setTheme: (theme) => {
        // Paint first, store second — `applyTheme` moves the CSS variables, the
        // pane alphas and native chrome together, and a re-render that beat it
        // would show one frame of the new theme at the old theme's alphas.
        applyTheme(theme);
        set({ theme });
      },
      setDensity: (density) => set({ density }),
      setTransparency: (value) => {
        const next = clampTransparency(value);
        // Runs on every frame of a slider drag, and the DOM write is what the
        // user is actually watching; putting the Zustand set first would
        // re-render the dialog before the window updates.
        const { theme, emailTransparency } = useUIStore.getState();
        applyWindow(next, resolveTheme(theme), emailTransparency);
        set({ transparency: next });
      },
      setEmailTransparency: (value) => {
        const next = clampTransparency(value);
        // Same order as `setTransparency`: the window repaints before the dialog
        // re-renders.
        const { theme, transparency } = useUIStore.getState();
        applyWindow(transparency, resolveTheme(theme), next);
        set({ emailTransparency: next });
      },
      setVaultLook: (palette) => {
        const { theme, vaultLook } = useUIStore.getState();
        if (!palette) {
          // Onyx is down or has no palette. Keep wearing the last good one —
          // restarting Onyx or quitting Obsidian must not repaint the window.
          set({ vaultLookSource: vaultLook ? "cache" : "none" });
          return;
        }
        // Polled every minute: an unchanged palette must not repaint anything.
        const same = vaultLook !== null && samePalette(vaultLook, palette);
        if (!same && theme === "vault") applyTheme("vault", palette);
        set(same ? { vaultLookSource: "onyx" } : { vaultLook: palette, vaultLookSource: "onyx" });
      },
      setOnyxUrl: (onyxUrl) => set({ onyxUrl: onyxUrl.trim() || ONYX_URL_DEFAULT }),
      setSettingsOpen: (settingsOpen) => set({ settingsOpen }),
      setUndoSendDelay: (undoSendDelaySeconds) => set({ undoSendDelaySeconds }),
      setActiveSend: (activeSend) => set((state) => ({
        activeSend,
        pendingSends: activeSend
          ? new Map(state.pendingSends).set(activeSend.sendId, activeSend)
          : state.pendingSends,
      })),
      takePendingSend: (id) => {
        let result: ActiveSend | undefined;
        set((state) => {
          result = state.pendingSends.get(id);
          if (!result) return state;
          const pendingSends = new Map(state.pendingSends);
          pendingSends.delete(id);
          return {
            pendingSends,
            activeSend: state.activeSend?.sendId === id ? null : state.activeSend,
          };
        });
        return result;
      },
      setLastFromAccountId: (lastFromAccountId) => set({ lastFromAccountId }),
      addRecentSearch: (query) =>
        set((state) => {
          const q = query.trim();
          if (!q) return {};
          return {
            recentSearches: [q, ...state.recentSearches.filter((s) => s !== q)].slice(0, 8),
          };
        }),
      addRecentCommand: (id) =>
        set((state) => ({
          recentCommandIds: [id, ...state.recentCommandIds.filter((c) => c !== id)].slice(0, 8),
        })),
      toggleAccountFolder: (name) =>
        set((state) => ({
          expandedAccountFolders: state.expandedAccountFolders.includes(name)
            ? state.expandedAccountFolders.filter((n) => n !== name)
            : [...state.expandedAccountFolders, name],
        })),
      addToast: (toast) => {
        const id = crypto.randomUUID();
        set((state) => ({ toasts: [...state.toasts, { ...toast, id }] }));
        return id;
      },
      removeToast: (id) =>
        set((state) => ({
          toasts: state.toasts.filter((t) => t.id !== id),
        })),
    }),
    {
      name: "cxmail-ui",
      version: 2,
      migrate: (persistedState, version) => {
        const s = persistedState as Partial<UIState> | undefined;
        if (s && version < 1) {
          delete (s as { messageListWidth?: number }).messageListWidth;
        }
        // v2 added the body dial; seed it from the window's value (a veil of 0) so upgrades look
        // identical.
        if (s && version < 2 && typeof s.emailTransparency !== "number") {
          s.emailTransparency =
            typeof s.transparency === "number" ? s.transparency : TRANSPARENCY_DEFAULT;
        }
        return s as UIState;
      },
      partialize: (state) => {
        const { toasts, activeSend, pendingSends, settingsOpen, vaultLookSource, ...persisted } = state;
        return persisted;
      },
      // The default merge is a blind spread. Two persisted values become CSS or
      // a network address, so they are re-checked on the way in; anything that
      // fails reads as never having been stored.
      merge: (persisted, current) => {
        const p = (persisted ?? {}) as Partial<UIState>;
        return {
          ...current,
          ...p,
          pendingSends: current.pendingSends,
          activeSend: current.activeSend,
          // A theme id that this build doesn't know (hand-edited, or from a
          // newer build) falls back to the default instead of painting nothing.
          theme: isThemePreference(p.theme) ? p.theme : current.theme,
          vaultLook: parseVaultPalette(p.vaultLook),
          onyxUrl: typeof p.onyxUrl === "string" && p.onyxUrl.trim() ? p.onyxUrl : ONYX_URL_DEFAULT,
          // A palette read from storage is by definition not fresh from Onyx.
          vaultLookSource: parseVaultPalette(p.vaultLook) ? "cache" : "none",
          expandedAccountFolders: Array.isArray(p.expandedAccountFolders)
            ? p.expandedAccountFolders.filter((n): n is string => typeof n === "string")
            : [],
        };
      },
    }
  )
);
