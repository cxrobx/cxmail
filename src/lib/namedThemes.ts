/**
 * CXMail's built-in named themes, beyond the plain Light and Dark.
 *
 * Each one is a palette in the same shape Onyx sends for the vault look, and it
 * is painted by the same path (`deriveVaultTheme` → inline CSS variables on
 * `<html>`). That is deliberate: the vault path already re-derives light text
 * shades against the glass, raises the pane floor when a palette needs it, and
 * refuses an accent that cannot carry white text. A named theme gets every one
 * of those guards for free, instead of a second set of `[data-theme]` blocks
 * that would each need their own legibility tests.
 *
 * Light palettes list text shades for completeness only; `deriveVaultTheme`
 * replaces secondary, muted and faint with glass-safe mixes of the ink. Dark
 * palettes are taken as written, and `namedThemes.test.ts` holds their
 * contrast.
 */

import type { RGB } from "@/lib/contrast";
import type { VaultPalette } from "@/lib/vaultLook";

export const NAMED_THEME_IDS = ["cream", "white", "mist", "graphite", "midnight"] as const;

export type NamedThemeId = (typeof NAMED_THEME_IDS)[number];

export interface NamedTheme {
  id: NamedThemeId;
  label: string;
  /** One line for the picker's tooltip. */
  description: string;
  palette: VaultPalette;
}

const BLUE: RGB = [10, 132, 255];
const BLUE_HOVER: RGB = [8, 106, 204];

function palette(mode: "light" | "dark", c: Omit<VaultPalette, "mode" | "revision">): VaultPalette {
  return { mode, revision: "", ...c };
}

export const NAMED_THEMES: Record<NamedThemeId, NamedTheme> = {
  cream: {
    id: "cream",
    label: "Cream",
    description: "Warm off-white, like paper.",
    palette: palette("light", {
      bgPrimary: [246, 241, 231],
      bgSidebar: [239, 233, 220],
      bgSurface: [251, 248, 241],
      bgElevated: [250, 246, 238],
      bgInput: [251, 248, 241],
      ink: [36, 29, 18],
      secondary: [82, 72, 56],
      muted: [110, 100, 84],
      faint: [150, 140, 122],
      accent: BLUE,
      accentHover: BLUE_HOVER,
    }),
  },
  white: {
    id: "white",
    label: "White",
    description: "Crisp, neutral white.",
    palette: palette("light", {
      bgPrimary: [252, 252, 252],
      bgSidebar: [243, 243, 245],
      bgSurface: [255, 255, 255],
      bgElevated: [255, 255, 255],
      bgInput: [255, 255, 255],
      ink: [20, 20, 22],
      secondary: [70, 70, 75],
      muted: [100, 100, 106],
      faint: [140, 140, 146],
      accent: BLUE,
      accentHover: BLUE_HOVER,
    }),
  },
  mist: {
    id: "mist",
    label: "Mist",
    description: "Cool grey-green off-white.",
    palette: palette("light", {
      bgPrimary: [243, 246, 244],
      bgSidebar: [234, 239, 236],
      bgSurface: [250, 251, 250],
      bgElevated: [248, 250, 249],
      bgInput: [250, 251, 250],
      ink: [22, 32, 29],
      secondary: [66, 80, 76],
      muted: [96, 110, 106],
      faint: [136, 148, 144],
      accent: BLUE,
      accentHover: BLUE_HOVER,
    }),
  },
  graphite: {
    id: "graphite",
    label: "Graphite",
    description: "Neutral dark grey, no warm tint.",
    palette: palette("dark", {
      bgPrimary: [30, 31, 33],
      bgSidebar: [37, 38, 41],
      bgSurface: [44, 45, 49],
      bgElevated: [56, 57, 62],
      bgInput: [37, 38, 41],
      ink: [240, 240, 242],
      secondary: [200, 201, 205],
      muted: [152, 154, 160],
      faint: [114, 116, 122],
      accent: BLUE,
      accentHover: BLUE_HOVER,
    }),
  },
  midnight: {
    id: "midnight",
    label: "Midnight",
    description: "Deep navy dark.",
    palette: palette("dark", {
      bgPrimary: [16, 22, 36],
      bgSidebar: [21, 28, 45],
      bgSurface: [28, 36, 56],
      bgElevated: [38, 48, 72],
      bgInput: [21, 28, 45],
      ink: [234, 239, 248],
      secondary: [192, 202, 220],
      muted: [140, 152, 174],
      faint: [104, 116, 138],
      accent: BLUE,
      accentHover: BLUE_HOVER,
    }),
  },
};

export function isNamedTheme(value: unknown): value is NamedThemeId {
  return typeof value === "string" && (NAMED_THEME_IDS as readonly string[]).includes(value);
}
