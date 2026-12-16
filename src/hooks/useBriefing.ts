import { useEffect } from "react";
import { api } from "@/lib/tauri";
import {
  briefing,
  inNotificationWindow,
  localDay,
  preferences,
  savePreferences,
} from "@/lib/queuePreferences";
import { useMailStore } from "@/stores/mailStore";

/** A local summary while CXMail is running. No inference, read-state writes,
 * mail text on the lock screen, or surprise notification-permission prompt. */
export function useBriefing() {
  useEffect(() => {
    let disposed = false;
    let checking = false;
    let lastCheck = Date.now();
    const check = async () => {
      const prefs = preferences();
      const now = Date.now();
      if (
        Object.values(prefs.overrides).some(
          (v) => v.until && v.until > lastCheck && v.until <= now,
        )
      ) {
        window.dispatchEvent(new Event("cxmail:needs-you-changed"));
        window.dispatchEvent(new Event("cxmail:queue-refresh"));
      }
      lastCheck = now;
      if (
        checking ||
        !inNotificationWindow(prefs, new Date(now)) ||
        typeof Notification === "undefined" ||
        Notification.permission !== "granted"
      )
        return;
      checking = true;
      try {
        const items = await api.needsYou.list();
        const latest = preferences();
        const count = briefing(items, latest).length;
        if (disposed || !count || !inNotificationWindow(latest, new Date()))
          return;
        savePreferences({ notified: localDay() });
        const notice = new Notification("Your mail briefing", {
          body: count === 1 ? "1 item to review" : count + " items to review",
        });
        notice.onclick = () => {
          window.focus();
          sessionStorage.setItem("cxmail.openBriefing", "1");
          useMailStore.getState().setSpecialView("needs_you");
          window.dispatchEvent(new Event("cxmail:open-briefing"));
        };
      } catch {
        /* Retry during the chosen window. */
      } finally {
        checking = false;
      }
    };
    void check();
    const timer = setInterval(check, 60_000);
    window.addEventListener("focus", check);
    return () => {
      disposed = true;
      clearInterval(timer);
      window.removeEventListener("focus", check);
    };
  }, []);
}
