import { useCallback, useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api, type AccountShareStatus } from "@/lib/tauri";

/** What the last event for an address means, in words. `other:` is the other Mac's answer. */
const EVENTS: Record<string, string> = {
  sent: "Sent to your other Mac",
  expired: "Sent, but your other Mac didn't pick it up within two weeks",
  kept_here: "Not sent, because every other account at its domain is hidden",
  asked: "Asked your other Mac for a sign-in that works",
  waiting: "Arrived from your other Mac, waiting to be checked",
  added: "Added from your other Mac",
  repaired: "Signed in again from your other Mac",
  calendar_connected: "Calendar connected from your other Mac",
  already_works: "Already works here, so nothing changed",
  doesnt_work: "Your other Mac's sign-in was refused",
  wrong_address: "Your other Mac's sign-in is for a different address",
  private: "Not added, because it's hidden on your other Mac",
  removed_here: "Not added, because you removed it from this Mac",
  not_here: "Not on this Mac",
  set_up_differently: "Set up differently on your two Macs",
  unsupported: "This kind of account can't be shared",
  "other:added": "Added to your other Mac",
  "other:repaired": "Your other Mac signed in again",
  "other:calendar_connected": "Calendar connected on your other Mac",
  "other:already_works": "Already works on your other Mac",
  "other:doesnt_work": "Your other Mac couldn't sign in with it",
  "other:no_working_copy": "Your other Mac's sign-in doesn't work either",
  "other:wrong_address": "Your other Mac found it's for a different address",
  "other:private": "Hidden accounts aren't added to your other Mac",
  "other:removed_here": "You removed it from your other Mac. To add it back, send it again in a few minutes",
  "other:not_here": "Not on your other Mac",
  "other:set_up_differently": "Set up differently on your two Macs",
  "other:unsupported": "Your other Mac can't share this kind of account",
};

const when = (seconds: number) =>
  new Date(seconds * 1000).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });

const button =
  "rounded-md border border-border px-2 py-1 text-[11px] text-content transition-colors hover:bg-elevated disabled:opacity-50";

/**
 * Share mail sign-ins with a second Mac. Off until a pairing key is delivered
 * (docs/account-sharing.md) and someone presses Turn on here, on both Macs.
 */
export default function AccountShareSection() {
  const [status, setStatus] = useState<AccountShareStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    try {
      setStatus(await api.accountShare.status());
    } catch (e) {
      setError("Could not load account sharing. Reopen Settings to retry.");
      void api.system.logClientError("account-share", String(e));
    }
  }, []);

  useEffect(() => {
    void load();
    const unlisten = listen("account-share-changed", () => void load());
    return () => { void unlisten.then((off) => off()); };
  }, [load]);

  async function act(work: () => Promise<unknown>) {
    setBusy(true);
    setError(null);
    try {
      await work();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
    await load();
    setBusy(false);
  }

  const state = status?.state;
  const events = new Map(status?.log.map((entry) => [entry.email, entry]));
  const unopened = events.get("");
  // Hidden accounts are never listed, but one can still be repaired.
  const listed = new Set(status?.accounts.map((a) => a.email.toLowerCase()));
  const others = status?.log.filter((entry) => entry.email && !listed.has(entry.email)) ?? [];

  const line = (entry?: { event: string; at: number }) =>
    entry && `${EVENTS[entry.event] ?? entry.event} · ${when(entry.at)}`;

  return (
    <section>
      <h3 className="mb-2 text-xs font-medium uppercase tracking-wider text-content-muted">
        Share sign-ins with your other Mac
      </h3>
      <p className="text-[11px] text-content-secondary">
        Sign in on one Mac and the account appears on the other. If a sign-in stops working on one
        Mac, it asks the other for a copy that does. Hidden and outreach accounts are never added.
      </p>

      {state === "unavailable" && (
        <p className="mt-2 text-[11px] text-content-secondary">Only the installed app can do this.</p>
      )}
      {state === "unpaired" && (
        <p className="mt-2 text-[11px] text-content-secondary">
          Off. This Mac has no pairing key yet; docs/account-sharing.md explains how to add one.
        </p>
      )}

      {(state === "ready" || state === "on") && (
        <div className="mt-3 flex items-center justify-between gap-3">
          <p className="text-xs text-content">
            {state === "on" ? "On" : "Off"} · check code{" "}
            <span className="font-mono" data-testid="check-code">{status?.check_code}</span>
            <span className="block text-[11px] text-content-secondary">
              {state === "ready"
                ? "Make sure your other Mac shows the same code, then turn it on there too."
                : status?.heard_at
                  ? `Last heard from your other Mac ${when(status.heard_at)}`
                  : "Nothing from your other Mac yet"}
            </span>
          </p>
          <button
            type="button"
            className={button}
            disabled={busy}
            onClick={() =>
              void act(() =>
                state === "on"
                  ? api.accountShare.turnOff()
                  : api.accountShare.turnOn(status?.check_code ?? ""))}
          >
            {state === "on" ? "Turn off" : "Turn on"}
          </button>
        </div>
      )}
      {state === "on" && (
        <p className="mt-1 text-[11px] text-content-faint">
          Turning it off deletes the pairing key. Accounts already on both Macs stay.
        </p>
      )}

      {state === "on" && unopened && (
        <p className="mt-2 text-[11px] text-amber-500">
          A file from {when(unopened.at)} couldn't be opened with this Mac's key. Compare the check
          codes.
        </p>
      )}

      {state === "on" && (
        <ul className="mt-3 space-y-2">
          {status?.accounts.map((account) => (
            <li key={account.email} className="flex items-center justify-between gap-3">
              <span className="min-w-0">
                <span className="block truncate text-xs text-content">{account.email}</span>
                <span className="block text-[11px] text-content-secondary">
                  {account.can_send
                    ? line(events.get(account.email.toLowerCase()))
                    : "This kind of account can't be shared"}
                </span>
              </span>
              {account.can_send && (
                <button
                  type="button"
                  className={button}
                  disabled={busy}
                  aria-label={`Send ${account.email} to your other Mac`}
                  onClick={() => void act(() => api.accountShare.send(account.email))}
                >
                  Send
                </button>
              )}
            </li>
          ))}
          {others.map((entry) => (
            <li key={entry.email} className="min-w-0">
              <span className="block truncate text-xs text-content">{entry.email}</span>
              <span className="block text-[11px] text-content-secondary">{line(entry)}</span>
            </li>
          ))}
        </ul>
      )}
      {error && <p role="alert" className="mt-2 text-[11px] text-red-400">{error}</p>}
    </section>
  );
}
