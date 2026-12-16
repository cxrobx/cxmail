import { useMailPreferences } from "@/stores/mailPreferences";
import RulesManager from "@/components/mail/RulesManager";
import { useModalFocus } from "@/hooks/useModalFocus";
import NeedsYouSettings from "./NeedsYouSettings";
import WritingVoice from "./WritingVoice";
import { useCallback, useEffect, useRef, useState } from "react";
import { Gem, Mail, Monitor, Moon, Sun, X } from "lucide-react";
import { cn } from "@/lib/utils";
import { useUIStore, type DensityMode, type ThemePreference } from "@/stores/uiStore";
import { deriveVaultTheme } from "@/lib/vaultLook";
import { PANE_FLOOR } from "@/lib/windowAlpha";
import TriageSection from "./TriageSection";
import SendAsSection from "./SendAsSection";
import SignaturesSection from "./SignaturesSection";
import CampaignsSection from "./CampaignsSection";
import MenuBarSection from "./MenuBarSection";
import NotificationsSection from "./NotificationsSection";
import HerdrHostSection from "./HerdrHostSection";
import SessionHarnessSection from "./SessionHarnessSection";
import IntelligenceSection from "./IntelligenceSection";

// "System" sits last rather than first: the two explicit choices are the ones
// with muscle memory behind them, and moving them would retrain a click that
// already works.
const THEMES: { value: ThemePreference; label: string; icon: typeof Sun }[] = [
  { value: "dark", label: "Dark", icon: Moon },
  { value: "light", label: "Light", icon: Sun },
  { value: "system", label: "System", icon: Monitor },
];

// Offered only once a palette exists (live from Onyx, or kept from last time):
// a choice that cannot do anything for someone without Onyx is noise, and
// CXMail is used by people who have never heard of it.
const VAULT_THEME = { value: "vault" as const, label: "Vault", icon: Gem };

const DENSITIES: { value: DensityMode; label: string }[] = [
  { value: "comfortable", label: "Comfortable" },
  { value: "compact", label: "Compact" },
  { value: "ultra-compact", label: "Ultra" },
];

/**
 * Appearance settings.
 *
 * CXMail had no settings surface at all — theme and density were reachable only
 * through the command palette, which is a fine way to *run* a command and a bad
 * way to discover that a preference exists. A slider is not a command at all,
 * so the transparency dial forced the question.
 *
 * The dialog deliberately does NOT dim the app behind it. Every control in here
 * changes how the window itself looks, so the thing being adjusted has to stay
 * visible while it is adjusted; a standard scrim would black out the exact
 * surfaces the slider is moving. The `fixed inset-0` layer is a click-outside
 * catcher, nothing more — the same shape `KeyboardShortcutSheet` uses.
 *
 * The panel is `bg-base-solid` rather than `bg-base` for the reason spelled out
 * in `globals.css`: at high transparency a translucent settings panel over a
 * translucent window is two sheets of glass and no readable text.
 */
const sections = [
  ["Appearance", "theme density transparency glass color vault onyx reader"],
  ["General", "menu bar notifications alerts launch undo send reader delivery start inbox tabs accounts groups individual"],
  ["Accounts", "sender alias send as signatures"],
  ["Writing voice", "learning samples exclusions profile rules"],
  ["Mail intelligence", "ai triage search suggestions replies embeddings"],
  ["Campaigns", "approvals outreach sequences"],
  ["Integrations", "session harness terminal herdr"],
  ["Mail rules", "automation exceptions snooze dry run undo history"],
  ["Needs You", "feedback not important false positive suggestions marks alerts rules restore"],
] as const;

export default function SettingsDialog() {
  const open = useUIStore((s) => s.settingsOpen);
  const setOpen = useUIStore((s) => s.setSettingsOpen);
  const dialog = useRef<HTMLDivElement>(null);
  const [rules, setRules] = useState(false);
  const [query, setQuery] = useState("");
  const [chosen, setChosen] = useState(0);
  const [voiceAccount, setVoiceAccount] = useState<string>();
  useModalFocus(dialog, open && !rules);
  useEffect(() => {
    const showVoice = (event: Event) => {
      setVoiceAccount((event as CustomEvent<string>).detail);
      setQuery("");
      setChosen(3);
    };
    const showNeedsYou = () => {
      setQuery("");
      setChosen(8);
    };
    window.addEventListener("cxmail:voice-settings", showVoice);
    window.addEventListener("cxmail:needs-you-settings", showNeedsYou);
    return () => {
      window.removeEventListener("cxmail:voice-settings", showVoice);
      window.removeEventListener("cxmail:needs-you-settings", showNeedsYou);
    };
  }, []);
  useEffect(() => {
    if (!open) { setQuery(""); setVoiceAccount(undefined); setChosen(0); }
  }, [open]);
  const matches = sections.map(([name, terms], i) => ({name, terms, i}))
    .filter(({name, terms}) => query.trim().toLowerCase().split(/\s+/).every(word => (name.toLowerCase()+" "+terms).includes(word)));
  const active = matches.some(m => m.i === chosen) ? chosen : matches[0]?.i;
  const inboxTabs=useMailPreferences(s=>s.inboxTabs);
  const start=useMailPreferences(s=>s.start);
  const reader=useMailPreferences(s=>s.reader);
  const undo=useUIStore(s=>s.undoSendDelaySeconds);
  const theme = useUIStore((s) => s.theme);
  const setTheme = useUIStore((s) => s.setTheme);
  const density = useUIStore((s) => s.density);
  const setDensity = useUIStore((s) => s.setDensity);
  const transparency = useUIStore((s) => s.transparency);
  const setTransparency = useUIStore((s) => s.setTransparency);
  const emailTransparency = useUIStore((s) => s.emailTransparency);
  const setEmailTransparency = useUIStore((s) => s.setEmailTransparency);
  const vaultLook = useUIStore((s) => s.vaultLook);
  const vaultLookSource = useUIStore((s) => s.vaultLookSource);
  const onyxUrl = useUIStore((s) => s.onyxUrl);
  const setOnyxUrl = useUIStore((s) => s.setOnyxUrl);
  const [onyxDraft, setOnyxDraft] = useState(onyxUrl);
  useEffect(() => setOnyxDraft(onyxUrl), [onyxUrl]);

  // Dragging is done in the PAGE, with a transform — deliberately not with
  // `data-tauri-drag-region`, which moves the OS window (gotcha #51). Grabbing
  // this dialog's header must move the dialog, not slide CXMail across the
  // desktop, and the two are one attribute apart.
  const [offset, setOffset] = useState({ x: 0, y: 0 });
  const drag = useRef<{ x: number; y: number } | null>(null);

  // Re-centre on each open. A dialog that reappears wherever it was dragged
  // three days ago reads as broken placement rather than as memory.
  useEffect(() => {
    if (open) setOffset({ x: 0, y: 0 });
  }, [open]);

  const onHeaderPointerDown = useCallback(
    (e: React.PointerEvent) => {
      // Let the close button behave like a button.
      if ((e.target as HTMLElement).closest("button")) return;
      drag.current = { x: e.clientX - offset.x, y: e.clientY - offset.y };
      const move = (ev: PointerEvent) => {
        if (!drag.current) return;
        setOffset({ x: ev.clientX - drag.current.x, y: ev.clientY - drag.current.y });
      };
      const up = () => {
        drag.current = null;
        window.removeEventListener("pointermove", move);
        window.removeEventListener("pointerup", up);
      };
      window.addEventListener("pointermove", move);
      window.addEventListener("pointerup", up);
    },
    [offset.x, offset.y],
  );

  useEffect(() => {
    if (!open) return;
    const handleKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !rules && !e.defaultPrevented) {
        e.preventDefault();
        setOpen(false);
      }
    };
    window.addEventListener("keydown", handleKey);
    return () => window.removeEventListener("keydown", handleKey);
  }, [open, setOpen, rules]);

  if (!open) return null;

  const pct = Math.round(transparency * 100);
  const emailPct = Math.round(emailTransparency * 100);
  // The email dial never outruns the window's. Say so, rather than leave a
  // slider that looks broken because dragging it past the window does nothing.
  const emailCapped = emailPct > pct;

  const themes = vaultLook || theme === "vault" ? [...THEMES, VAULT_THEME] : THEMES;
  const vault = vaultLook ? deriveVaultTheme(vaultLook) : null;
  // Said out loud rather than done silently: a palette whose text cannot survive
  // the theme's usual glass gets a more opaque window (`deriveVaultTheme`).
  const vaultCapped = vault !== null && vault.paneFloor > PANE_FLOOR[vault.mode];
  const vaultStatus =
    vaultLookSource === "onyx" && vaultLook
      ? `Using your vault's ${vaultLook.mode} palette from Onyx.`
      : vaultLookSource === "cache" && vaultLook
        ? `Onyx isn't answering at ${onyxUrl}, so the palette from last time is in use.`
        : `No vault palette yet. Onyx shares one at ${onyxUrl} while it is running with "Match vault appearance" on.`;

  const segment = (active: boolean) =>
    cn(
      "flex flex-1 items-center justify-center gap-1.5 rounded-md px-2 py-1.5 text-xs transition-colors",
      active
        ? "bg-elevated text-content shadow-macos"
        : "text-content-secondary hover:text-content",
    );

  return (
    <>
    {rules && <RulesManager onClose={() => setRules(false)} />}
    <div
      hidden={rules}
      className="fixed inset-0 z-[100] flex items-start justify-center pt-[10vh]"
      onClick={() => setOpen(false)}
    >
      <div
        ref={dialog} aria-modal="true" tabIndex={-1} role="dialog"
        aria-label="Settings"
        className="flex h-[650px] max-h-[80vh] w-[min(744px,94vw)] flex-col overflow-hidden rounded-xl border border-border bg-base-solid shadow-2xl"
        style={{ transform: `translate(${offset.x}px, ${offset.y}px)` }}
        onClick={(e) => e.stopPropagation()}
      >
        <div
          onPointerDown={onHeaderPointerDown}
          className="flex shrink-0 cursor-grab select-none items-center justify-between border-b border-border-subtle px-4 py-3 active:cursor-grabbing"
        >
          <h2 className="text-sm font-medium text-content">Settings</h2>
          <button
            onClick={() => setOpen(false)}
            aria-label="Close settings"
            className="rounded p-1 text-content-secondary hover:text-content"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="flex min-h-0 flex-1">
          <nav aria-label="Settings sections" className="w-48 shrink-0 space-y-1 overflow-auto border-r border-border-subtle bg-surface p-2.5">
            <input data-initial-focus aria-label="Search settings" type="search" value={query}
              onChange={e => setQuery(e.target.value)} placeholder="Search settings"
              className="mb-2 w-full rounded-md border border-border bg-base-solid px-2 py-1.5 text-xs text-content"/>
            {matches.map(({name,i}) => <button key={name} aria-pressed={active===i} onClick={()=>setChosen(i)}
              className={cn("block w-full rounded-md px-2.5 py-2 text-left text-xs font-medium",
                active === i ? "bg-accent/15 text-accent" : "text-content-secondary hover:bg-elevated")}>{name}</button>)}
          </nav>
          <div className="min-w-0 flex-1 overflow-y-auto p-5">
          {active === undefined && <p className="text-sm text-content-secondary">No matching settings</p>}
          <div hidden={active !== 0} className="space-y-5">
          <section>
            <h3 className="mb-2 text-xs font-medium uppercase tracking-wider text-content-muted">
              Theme
            </h3>
            <div className="flex gap-1 rounded-lg bg-surface p-1">
              {themes.map(({ value, label, icon: Icon }) => (
                <button
                  key={value}
                  onClick={() => setTheme(value)}
                  aria-pressed={theme === value}
                  className={segment(theme === value)}
                >
                  <Icon className="h-3.5 w-3.5" />
                  {label}
                </button>
              ))}
            </div>
            <details className="mt-2 text-[11px] text-content-secondary">
              <summary className="cursor-pointer select-none text-content-muted hover:text-content">
                Obsidian vault colours (via Onyx)
              </summary>
              <div className="mt-2 space-y-2">
                <p className="leading-snug">{vaultStatus}</p>
                {theme === "vault" && vault && !vault.accentFromVault && (
                  <p className="leading-snug text-content-muted">
                    The vault's accent can't carry white text, so buttons keep CXMail's blue.
                  </p>
                )}
                {theme === "vault" && vaultCapped && (
                  <p className="leading-snug text-content-muted">
                    This palette's text needs a more opaque window, so transparency is capped
                    lower than usual to keep it readable.
                  </p>
                )}
                <label className="flex items-center gap-2">
                  <span className="shrink-0 text-content-muted">Onyx address</span>
                  <input
                    value={onyxDraft}
                    onChange={(e) => setOnyxDraft(e.target.value)}
                    onBlur={() => setOnyxUrl(onyxDraft)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") setOnyxUrl(onyxDraft);
                    }}
                    spellCheck={false}
                    aria-label="Onyx address"
                    className="min-w-0 flex-1 rounded-md border border-border bg-input px-2 py-1 font-mono text-[11px] text-content outline-none focus:border-accent"
                  />
                </label>
              </div>
            </details>
          </section>

          <section>
            <h3 className="mb-2 text-xs font-medium uppercase tracking-wider text-content-muted">
              Density
            </h3>
            <div className="flex gap-1 rounded-lg bg-surface p-1">
              {DENSITIES.map(({ value, label }) => (
                <button
                  key={value}
                  onClick={() => setDensity(value)}
                  aria-pressed={density === value}
                  className={segment(density === value)}
                >
                  {label}
                </button>
              ))}
            </div>
          </section>

          <section>
            <div className="mb-1.5 flex items-baseline justify-between">
              <h3 className="text-xs font-medium uppercase tracking-wider text-content-muted">
                Window transparency
              </h3>
              <span className="tabular-nums text-[11px] text-content-muted">{pct}%</span>
            </div>
            <input
              type="range"
              className="cx-slider"
              min={0}
              max={100}
              step={1}
              value={pct}
              aria-label="Window transparency"
              // `--fill` drives the track's filled portion; see globals.css.
              style={{ ["--fill" as string]: `${pct}%` }}
              onChange={(e) => setTransparency(Number(e.target.value) / 100)}
            />
            <div className="mt-1 flex justify-between text-[11px] text-content-faint">
              <span>Opaque</span>
              <span>Glass</span>
            </div>
            <p className="mt-2.5 flex items-start gap-1.5 text-[11px] leading-snug text-content-faint">
              <Monitor className="mt-px h-3 w-3 shrink-0" />
              {/* Worth saying out loud: the same percentage is not the same
                  result in both themes, and without this the light window looks
                  like the slider is broken at the top of its range. */}
              <span>
                Light mode holds more opacity at the same setting — dark text loses to a bright
                wallpaper much faster than light text does.
              </span>
            </p>
          </section>

          <section>
            <div className="mb-1.5 flex items-baseline justify-between">
              <h3 className="text-xs font-medium uppercase tracking-wider text-content-muted">
                Email transparency
              </h3>
              <span className="tabular-nums text-[11px] text-content-muted">
                {emailCapped ? `capped at ${pct}%` : `${emailPct}%`}
              </span>
            </div>
            <input
              type="range"
              className="cx-slider"
              min={0}
              max={100}
              step={1}
              value={emailPct}
              aria-label="Email transparency"
              style={{ ["--fill" as string]: `${emailPct}%` }}
              onChange={(e) => setEmailTransparency(Number(e.target.value) / 100)}
            />
            <div className="mt-1 flex justify-between text-[11px] text-content-faint">
              <span>Opaque</span>
              {/* Not "Glass": anywhere at or past the window's own value the body
                  is exactly as see-through as the window, never more. */}
              <span>Same as window</span>
            </div>
            <p className="mt-2.5 flex items-start gap-1.5 text-[11px] leading-snug text-content-faint">
              <Mail className="mt-px h-3 w-3 shrink-0" />
              <span>
                The body of the message you are reading. Its text sits right on the glass, so
                it can be held more opaque than the rest of the window — never less.
              </span>
            </p>
          </section>

          </div>
          <div hidden={active !== 1} className="space-y-5">
            <section className="space-y-3 text-sm text-content-secondary">
              <h3 className="font-medium text-content">Reader & delivery</h3>
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span id="inbox-tabs-label">Inbox tabs</span>
                <div role="group" aria-labelledby="inbox-tabs-label" className="flex rounded-lg bg-surface p-0.5 text-xs">
                  {(["groups","accounts"] as const).map(mode=><button key={mode} type="button"
                    aria-pressed={inboxTabs===mode}
                    className="rounded-md px-2 py-1.5 hover:text-content aria-pressed:bg-elevated aria-pressed:text-content aria-pressed:shadow-sm"
                    onClick={()=>useMailPreferences.setState({inboxTabs:mode})}>
                    {mode==="groups"?"Mail groups":"Individual accounts"}
                  </button>)}
                </div>
              </div>
              <label className="flex items-center justify-between gap-2">Open at launch
                <select className="rounded bg-surface p-1" value={start} onChange={e=>useMailPreferences.setState({start:e.target.value==="inbox"?"inbox":"needs_you"})}>
                  <option value="inbox">All Inboxes</option><option value="needs_you">Needs You</option>
                </select>
              </label>
              <label className="flex items-center justify-between gap-2">Reading tools
                <select className="rounded bg-surface p-1" value={reader} onChange={e=>useMailPreferences.setState({reader:e.target.value==="expanded"?"expanded":"contextual"})}>
                  <option value="contextual">Contextual</option><option value="expanded">Expanded</option>
                </select>
              </label>
              <label className="flex items-center justify-between gap-2">Undo Send
                <select className="rounded bg-surface p-1" value={undo} onChange={e=>useUIStore.getState().setUndoSendDelay(Number(e.target.value))}>
                  {[...new Set([0,5,10,15,30,undo])].sort((a,b)=>a-b).map(t=><option key={t} value={t}>{t?t+" seconds":"Off"}</option>)}
                </select>
              </label>
            </section>
            <MenuBarSection /><NotificationsSection /></div>
          <div hidden={active !== 2} className="space-y-5"><SendAsSection /><SignaturesSection /></div>
          {active === 3 && <WritingVoice initialAccount={voiceAccount} />}
          <div hidden={active !== 4} className="space-y-5"><TriageSection /><IntelligenceSection /></div>
          <div hidden={active !== 5}><CampaignsSection /></div>
          {active === 8 && <NeedsYouSettings />}
          {active === 7 && <button className="text-sm text-accent" onClick={() => setRules(true)}>Review mail rules</button>}
          <div hidden={active !== 6} className="space-y-5"><SessionHarnessSection /><HerdrHostSection /></div>
          </div>
        </div>
      </div>
    </div>
    </>
  );
}
