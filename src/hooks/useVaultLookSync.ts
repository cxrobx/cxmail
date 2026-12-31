import { useEffect } from "react";
import { api } from "@/lib/tauri";
import { parseVaultPalette } from "@/lib/vaultLook";
import { useUIStore } from "@/stores/uiStore";

/** Meeting Copilot re-asks on the same minute; Onyx itself re-measures the vault
 * on every Obsidian theme change and every 30 s. */
const POLL_MS = 60_000;

let loggedRefusal: string | null = null;

/**
 * Asks Onyx now, on window focus and each minute, only while the theme is `vault` or Settings is
 * open, so users without Onyx see no traffic.
 * `setVaultLook` keeps the last good palette when Onyx doesn't answer.
 */
export function useVaultLookSync(): void {
  const theme = useUIStore((s) => s.theme);
  const settingsOpen = useUIStore((s) => s.settingsOpen);
  const onyxUrl = useUIStore((s) => s.onyxUrl);
  const active = theme === "vault" || settingsOpen;

  useEffect(() => {
    if (!active) return;
    let cancelled = false;
    const check = () => {
      let pending: Promise<unknown>;
      try {
        pending = api.vaultLook.fetch(onyxUrl);
      } catch {
        return; // No Tauri bridge (plain `vite dev`, tests). Nothing to ask.
      }
      pending
        .then((result) => {
          if (!cancelled) useUIStore.getState().setVaultLook(parseVaultPalette(result));
        })
        .catch((err: unknown) => {
          // Only a non-local address rejects. Treat it as no answer and keep the last palette;
          // logged once per address since this is polled.
          if (!cancelled) useUIStore.getState().setVaultLook(null);
          if (loggedRefusal !== onyxUrl) {
            loggedRefusal = onyxUrl;
            void api.system.logClientError("vault-look", String(err));
          }
        });
    };
    check();
    const timer = window.setInterval(check, POLL_MS);
    window.addEventListener("focus", check);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
      window.removeEventListener("focus", check);
    };
  }, [active, onyxUrl]);
}
