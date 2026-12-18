import { describe, it, expect, afterEach } from "vitest";
import { contrast } from "@/lib/contrast";
import { NAMED_THEME_IDS, NAMED_THEMES } from "@/lib/namedThemes";
import { deriveVaultTheme, parseVaultPalette } from "@/lib/vaultLook";
import { PANE_FLOOR } from "@/lib/windowAlpha";
import {
  applyTheme,
  isThemePreference,
  paintsOwnPalette,
  resolveTheme,
  useUIStore,
} from "@/stores/uiStore";

/**
 * The built-in named themes ride the vault path (`deriveVaultTheme`), so the
 * light ones inherit its glass-safe text shades. What that path does NOT check
 * is a dark palette's own shades, nor whether a palette's accent survived — so
 * those are pinned here.
 */

const bg = (n: string) => document.documentElement.style.getPropertyValue(n);

describe("named themes", () => {
  afterEach(() => applyTheme("dark", null));

  it.each(NAMED_THEME_IDS)("%s is a valid palette, as strict as one from storage", (id) => {
    expect(parseVaultPalette(NAMED_THEMES[id].palette)).not.toBeNull();
  });

  it.each(NAMED_THEME_IDS)("%s keeps its own accent (it can carry white text)", (id) => {
    expect(deriveVaultTheme(NAMED_THEMES[id].palette).accentFromVault).toBe(true);
  });

  it.each(NAMED_THEME_IDS)("%s needs no more glass floor than the built-in theme", (id) => {
    const t = deriveVaultTheme(NAMED_THEMES[id].palette);
    expect(t.paneFloor).toBe(PANE_FLOOR[t.mode]);
  });

  it.each(NAMED_THEME_IDS.filter((id) => NAMED_THEMES[id].palette.mode === "dark"))(
    "%s's dark text holds the built-in dark hierarchy on its sidebar and pane",
    (id) => {
      const p = NAMED_THEMES[id].palette;
      for (const ground of [p.bgPrimary, p.bgSidebar, p.bgSurface]) {
        expect(contrast(p.ink, ground)).toBeGreaterThanOrEqual(12);
        expect(contrast(p.secondary, ground)).toBeGreaterThanOrEqual(7);
        expect(contrast(p.muted, ground)).toBeGreaterThanOrEqual(4.5);
        expect(contrast(p.faint, ground)).toBeGreaterThanOrEqual(2.5);
      }
    },
  );

  it("resolves each to its palette's mode and is accepted as a stored preference", () => {
    for (const id of NAMED_THEME_IDS) {
      expect(resolveTheme(id)).toBe(NAMED_THEMES[id].palette.mode);
      expect(isThemePreference(id)).toBe(true);
      expect(paintsOwnPalette(id)).toBe(true);
    }
    expect(isThemePreference("solarized")).toBe(false);
    expect(paintsOwnPalette("light")).toBe(false);
  });

  it("paints a named theme even while a vault palette is cached, and clears on the way out", () => {
    useUIStore.setState({ vaultLook: { ...NAMED_THEMES.midnight.palette } });
    applyTheme("cream");
    expect(bg("--bg-primary")).toBe("246 241 231");
    expect(document.documentElement.getAttribute("data-theme")).toBe("light");
    applyTheme("light");
    expect(bg("--bg-primary")).toBe("");
    useUIStore.setState({ vaultLook: null });
  });

  it("rehydrates an unknown stored theme as the default instead of painting nothing", async () => {
    localStorage.setItem(
      "cxmail-ui",
      JSON.stringify({ state: { theme: "solarized" }, version: 2 }),
    );
    await useUIStore.persist.rehydrate();
    expect(isThemePreference(useUIStore.getState().theme)).toBe(true);
    localStorage.setItem("cxmail-ui", JSON.stringify({ state: { theme: "mist" }, version: 2 }));
    await useUIStore.persist.rehydrate();
    expect(useUIStore.getState().theme).toBe("mist");
    localStorage.removeItem("cxmail-ui");
  });
});
