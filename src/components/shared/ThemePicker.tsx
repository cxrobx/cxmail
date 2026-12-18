import { cn } from "@/lib/utils";
import type { RGB } from "@/lib/contrast";
import { NAMED_THEME_IDS, NAMED_THEMES } from "@/lib/namedThemes";
import type { VaultPalette } from "@/lib/vaultLook";
import type { ThemePreference } from "@/stores/uiStore";

/** The five colours a swatch draws: a sidebar strip, the pane, a card, two
 * ink lines and the accent dot. */
interface Swatch {
  sidebar: RGB;
  pane: RGB;
  card: RGB;
  ink: RGB;
  accent: RGB;
}

// The built-in Light and Dark blocks in `globals.css`, by hand: they are CSS,
// not palettes, and `glass.test.ts` already pins `--bg-primary` against drift.
const LIGHT: Swatch = { sidebar: [243, 242, 240], pane: [248, 247, 245], card: [252, 251, 249], ink: [30, 25, 15], accent: [10, 132, 255] };
const DARK: Swatch = { sidebar: [35, 32, 28], pane: [28, 26, 23], card: [42, 39, 34], ink: [255, 255, 255], accent: [10, 132, 255] };

function fromPalette(p: VaultPalette): Swatch {
  return { sidebar: p.bgSidebar, pane: p.bgPrimary, card: p.bgSurface, ink: p.ink, accent: p.accent };
}

const rgb = (c: RGB) => `rgb(${c[0]} ${c[1]} ${c[2]})`;

function Preview({ swatch }: { swatch: Swatch }) {
  return (
    <div className="flex h-full w-full">
      <div className="w-[28%]" style={{ background: rgb(swatch.sidebar) }} />
      <div className="flex flex-1 flex-col justify-center gap-1 px-1.5" style={{ background: rgb(swatch.pane) }}>
        <div className="flex items-center gap-1 rounded-sm px-1 py-0.5" style={{ background: rgb(swatch.card) }}>
          <span className="h-1.5 w-1.5 shrink-0 rounded-full" style={{ background: rgb(swatch.accent) }} />
          <span className="h-[3px] flex-1 rounded-full opacity-80" style={{ background: rgb(swatch.ink) }} />
        </div>
        <span className="mx-1 h-[3px] w-3/4 rounded-full opacity-40" style={{ background: rgb(swatch.ink) }} />
      </div>
    </div>
  );
}

interface Option {
  value: ThemePreference;
  label: string;
  title: string;
  /** Two swatches draw split down the diagonal: System's light and dark. */
  swatch: Swatch | [Swatch, Swatch];
}

/**
 * The theme grid: Light, Dark and System first (the choices with muscle
 * memory behind them), then the named themes, then Vault — offered only once
 * Onyx has served a palette, since for anyone without Onyx it does nothing.
 */
export default function ThemePicker({
  theme,
  onChange,
  vaultLook,
}: {
  theme: ThemePreference;
  onChange: (theme: ThemePreference) => void;
  vaultLook: VaultPalette | null;
}) {
  const options: Option[] = [
    { value: "light", label: "Light", title: "Warm off-white (the default light theme).", swatch: LIGHT },
    { value: "dark", label: "Dark", title: "Warm dark.", swatch: DARK },
    { value: "system", label: "System", title: "Follows macOS: Light by day, Dark at night.", swatch: [LIGHT, DARK] },
    ...NAMED_THEME_IDS.map((id): Option => {
      const t = NAMED_THEMES[id];
      return { value: id, label: t.label, title: t.description, swatch: fromPalette(t.palette) };
    }),
  ];
  if (vaultLook || theme === "vault") {
    options.push({
      value: "vault",
      label: "Vault",
      title: "Your Obsidian vault's colours, from Onyx.",
      swatch: vaultLook ? fromPalette(vaultLook) : [LIGHT, DARK],
    });
  }

  return (
    <div role="radiogroup" aria-label="Theme" className="grid grid-cols-4 gap-2">
      {options.map(({ value, label, title, swatch }) => {
        const selected = theme === value;
        return (
          <button
            key={value}
            type="button"
            role="radio"
            aria-checked={selected}
            aria-label={label}
            title={title}
            onClick={() => onChange(value)}
            className={cn(
              "group flex flex-col items-stretch gap-1.5 rounded-lg p-1.5 text-xs transition-colors",
              selected ? "bg-accent/10 text-content" : "text-content-secondary hover:bg-surface hover:text-content",
            )}
          >
            <div
              className={cn(
                "relative h-12 overflow-hidden rounded-md border",
                selected ? "border-accent ring-1 ring-accent" : "border-border",
              )}
            >
              {Array.isArray(swatch) ? (
                <>
                  <div className="absolute inset-0"><Preview swatch={swatch[0]} /></div>
                  <div className="absolute inset-0" style={{ clipPath: "polygon(100% 0, 100% 100%, 0 100%)" }}>
                    <Preview swatch={swatch[1]} />
                  </div>
                </>
              ) : (
                <Preview swatch={swatch} />
              )}
            </div>
            <span className="text-center font-medium">{label}</span>
          </button>
        );
      })}
    </div>
  );
}
