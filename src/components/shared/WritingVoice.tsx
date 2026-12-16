import { useEffect, useState } from "react";
import { api, type VoiceChange, type VoiceControls } from "@/lib/tauri";
import { useAccountStore } from "@/stores/accountStore";

const action =
  "rounded px-1.5 py-1 text-xs font-medium text-accent hover:bg-elevated disabled:opacity-50";
const field =
  "min-w-0 flex-1 rounded-md border border-border bg-input px-2 py-1.5 text-xs text-content";

export default function WritingVoice({
  initialAccount,
}: { initialAccount?: string } = {}) {
  const accounts = useAccountStore((s) => s.accounts);
  const [chosen, setChosen] = useState(initialAccount ?? "");
  const account = accounts.find((a) => a.id === chosen) ?? accounts[0];
  if (!account) return null;
  return (
    <section className="space-y-3">
      <div className="flex flex-wrap items-center gap-2">
        <h3 className="text-sm font-medium text-content">Writing voice</h3>
        <select
          className={field}
          aria-label="Writing account"
          value={account.id}
          onChange={(e) => setChosen(e.target.value)}
        >
          {accounts.map((a) => (
            <option key={a.id} value={a.id}>
              {a.email}
            </option>
          ))}
        </select>
      </div>
      <ContactSelector key={account.id} accountId={account.id} />
    </section>
  );
}

function ContactSelector({ accountId }: { accountId: string }) {
  const [address, setAddress] = useState("");
  const [contact, setContact] = useState("");
  const choose = (email: string) => {
    setAddress(email);
    setContact(email);
  };
  return (
    <>
      <div className="flex flex-wrap items-center gap-1.5">
        <button type="button" className={action} onClick={() => choose("")}>
          Account
        </button>
        <input
          aria-label="Contact email"
          placeholder="Contact email"
          type="email"
          className={field}
          value={address}
          onChange={(e) => setAddress(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              choose(address.trim().toLowerCase());
            }
          }}
        />
        <button
          type="button"
          className={action}
          disabled={!address.trim()}
          onClick={() => choose(address.trim().toLowerCase())}
        >
          Manage contact
        </button>
      </div>
      <VoiceScope
        key={contact}
        accountId={accountId}
        recipient={contact}
        choose={choose}
      />
    </>
  );
}

/** A change of identity remounts this surface and discards outstanding reads.
 * The writing menu supplies a fixed scope to avoid editing another account. */
export function VoiceScope({
  accountId,
  recipient,
  choose,
}: {
  accountId: string;
  recipient: string;
  choose?: (recipient: string) => void;
}) {
  const [controls, setControls] = useState<VoiceControls | null>(null);
  const [provider, setProvider] = useState("");
  const [rule, setRule] = useState("");
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  const [error, setError] = useState("");
  const [confirm, setConfirm] = useState<"reset" | "exclude" | null>(null);

  useEffect(() => {
    let live = true;
    api.ai
      .writingVoice(accountId, recipient)
      .then((data) => {
        if (live) setControls(data);
      })
      .catch((e) => {
        if (live) setError(String(e));
      });
    api.ai
      .getProviderSettings()
      .then((s) => {
        if (live)
          setProvider(
            `${s.provider === "compatible" ? "Compatible provider" : s.provider === "openai" ? "OpenAI" : "Anthropic"} · ${s.model}`,
          );
      })
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [accountId, recipient]);

  const change = async (op: VoiceChange | { kind: "build" }) => {
    if (busy) return;
    setBusy(true);
    setError("");
    setMessage("");
    setConfirm(null);
    try {
      if (op.kind === "build") {
        if (recipient) {
          const result = await api.ai.refreshRecipientProfile(
            accountId,
            recipient,
          );
          if (result.status === "insufficient_samples")
            throw new Error(
              `Found ${result.sample_count} usable samples. Three are needed.`,
            );
          if (result.status !== "fresh")
            throw new Error(
              "Could not rebuild. Any saved profile has been kept.",
            );
        } else {
          await api.ai.extractVoiceProfile(accountId);
        }
        setMessage("Profile updated.");
      }
      const data = await api.ai.writingVoice(
        accountId,
        recipient,
        op.kind === "build" ? undefined : op,
      );
      setControls(data);
      if (op.kind === "pin") setRule("");
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="space-y-2 break-words text-xs leading-relaxed text-content-secondary">
      <p className="font-medium text-content">
        {recipient || "Account defaults"}
      </p>
      {controls && (
        <>
          <p>
            {controls.excluded
              ? "Excluded from voice learning"
              : controls.sample_count
                ? `Saved locally · ${controls.sample_count} messages represented${controls.model ? " · " + controls.model : ""}`
                : "No saved profile for this scope"}
          </p>
          <div className="border-y border-border-subtle py-2">
            <div className="mb-1 font-medium text-content">
              Pinned writing rules
            </div>
            {controls.rules.map((r) => (
              <div key={r.id} className="flex items-center gap-2 py-1">
                <span className="min-w-0 flex-1 whitespace-pre-wrap">
                  {r.text}
                </span>
                {r.recipient === recipient ? (
                  <button
                    type="button"
                    disabled={busy}
                    className={action}
                    onClick={() => change({ kind: "unpin", id: r.id })}
                  >
                    Remove
                  </button>
                ) : (
                  <span className="text-[11px] text-content-muted">
                    Account
                  </span>
                )}
              </div>
            ))}
            <div className="flex gap-1.5">
              <input
                className={field}
                aria-label="New writing rule"
                maxLength={500}
                placeholder="Keep the greeting"
                value={rule}
                onChange={(e) => setRule(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    e.stopPropagation();
                    if (rule.trim()) void change({ kind: "pin", text: rule });
                  }
                }}
              />
              <button
                type="button"
                className={action}
                disabled={!rule.trim() || busy}
                onClick={() => change({ kind: "pin", text: rule })}
              >
                Pin rule
              </button>
            </div>
          </div>
          {!controls.excluded && (
            <p>
              {provider
                ? `Building shares up to ${recipient ? 16 : 50} sent samples ${recipient ? "to this contact" : "from this account"} with ${provider}.`
                : "Choose an AI provider before building."}
            </p>
          )}
          <div className="-ml-1 flex flex-wrap gap-x-1">
            {!controls.excluded && (
              <button
                type="button"
                className={action}
                disabled={busy || !provider}
                onClick={() => change({ kind: "build" })}
              >
                {controls.sample_count ? "Rebuild profile" : "Build profile"}
              </button>
            )}
            {recipient && (
              <button
                type="button"
                className={action}
                disabled={busy}
                onClick={() =>
                  controls.excluded
                    ? change({ kind: "exclude", enabled: false })
                    : setConfirm("exclude")
                }
              >
                {controls.excluded ? "Include contact" : "Exclude contact"}
              </button>
            )}
            {!!controls.sample_count && (
              <button
                type="button"
                className={action}
                disabled={busy}
                onClick={() => setConfirm("reset")}
              >
                Reset profile
              </button>
            )}
          </div>
          {confirm && (
            <div className="rounded-md bg-elevated p-2">
              <p>
                {confirm === "exclude"
                  ? "Erase this contact’s profile and edit history, and skip future samples? Existing account profiles stay in place."
                  : "Erase this profile? Pinned rules and sent mail will stay in place."}
              </p>
              <button
                type="button"
                className={action}
                onClick={() => setConfirm(null)}
              >
                Cancel
              </button>
              <button
                type="button"
                className={action}
                onClick={() =>
                  change(
                    confirm === "exclude"
                      ? { kind: "exclude", enabled: true }
                      : { kind: "reset" },
                  )
                }
              >
                Confirm
              </button>
            </div>
          )}
          {!recipient && choose && controls.exclusions.length > 0 && (
            <div>
              Excluded contacts
              {controls.exclusions.map((e) => (
                <button
                  type="button"
                  key={e}
                  className={action}
                  onClick={() => choose(e)}
                >
                  {e}
                </button>
              ))}
            </div>
          )}
        </>
      )}
      {error && (
        <p role="alert" className="text-error">
          {error}
        </p>
      )}
      {(busy || message) && <p role="status">{busy ? "Updating…" : message}</p>}
    </div>
  );
}
