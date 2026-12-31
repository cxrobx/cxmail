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

  /** True once the change is saved. */
  const change = async (
    op: VoiceChange | { kind: "build" } | { kind: "learn" },
  ) => {
    if (busy) return false;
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
      if (op.kind === "learn") {
        const { extracted } = await api.ai.learnFromEdits(accountId);
        setMessage(
          extracted
            ? `Found ${extracted} ${extracted === 1 ? "pattern" : "patterns"}.`
            : "Nothing repeats often enough yet.",
        );
      }
      const data = await api.ai.writingVoice(
        accountId,
        recipient,
        op.kind === "build" || op.kind === "learn" ? undefined : op,
      );
      setControls(data);
      return true;
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
      return false;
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
          <div className="space-y-3 border-y border-border-subtle py-2">
            {[false, true].map((suggestion) => (
              <Guidance
                key={String(suggestion)}
                suggestion={suggestion}
                entries={controls.rules.filter(
                  (r) => r.suggestion === suggestion,
                )}
                recipient={recipient}
                busy={busy}
                change={change}
              />
            ))}
          </div>
          {!controls.excluded && (
            <Lessons
              controls={controls}
              recipient={recipient}
              provider={provider}
              busy={busy}
              change={change}
            />
          )}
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
                  : "Erase this profile? Your rules, suggestions and sent mail will stay in place."}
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

/** What CXMail noticed in the changes between a first draft and the email that
 * was sent. A pattern does nothing until it's kept, and then it's a suggestion. */
function Lessons({
  controls,
  recipient,
  provider,
  busy,
  change,
}: {
  controls: VoiceControls;
  recipient: string;
  provider: string;
  busy: boolean;
  change: (op: VoiceChange | { kind: "learn" }) => Promise<boolean>;
}) {
  const { lessons, changed_emails, rounds } = controls;
  if (!lessons.length && (recipient || !changed_emails)) return null;
  return (
    <div className="border-b border-border-subtle pb-2">
      <div className="font-medium text-content">Patterns in your changes</div>
      <p className="mb-1 text-content-muted">
        From first draft to what you sent. Seen in at least three emails on
        different days. Nothing is used until you keep it.
      </p>
      {lessons.map((l) => (
        <div key={l.id} className="py-1">
          <p className="whitespace-pre-wrap">{l.text}</p>
          <p className="text-[11px] text-content-muted">
            {l.emails} emails,{" "}
            {l.recipient ? `only to ${l.recipient}` : `${l.contacts} people`}
          </p>
          <div className="-ml-1.5 flex flex-wrap">
            {[true, false].map((keep) => (
              <button
                type="button"
                key={String(keep)}
                disabled={busy}
                className={action}
                onClick={() => change({ kind: "lesson", id: l.id, keep })}
              >
                {keep ? "Keep as a suggestion" : "Dismiss"}
              </button>
            ))}
          </div>
        </div>
      ))}
      {!recipient && (
        <>
          {rounds && (
            <p>
              Rounds of changes per email: {rounds[0].toFixed(1)} lately,{" "}
              {rounds[1].toFixed(1)} before.
            </p>
          )}
          {provider && changed_emails >= 3 && (
            <>
              <p>
                {`Looking shares up to 40 changed emails, with what you asked for, with ${provider}.`}
              </p>
              <button
                type="button"
                className={`${action} -ml-1.5`}
                disabled={busy}
                onClick={() => change({ kind: "learn" })}
              >
                {`Look for patterns (${changed_emails} emails)`}
              </button>
            </>
          )}
        </>
      )}
    </div>
  );
}

/** One of the two lists: rules, which are absolute, or suggestions, which the
 * writer may set aside. The line under each title is what tells them apart. */
function Guidance({
  suggestion,
  entries,
  recipient,
  busy,
  change,
}: {
  suggestion: boolean;
  entries: VoiceControls["rules"];
  recipient: string;
  busy: boolean;
  change: (op: VoiceChange) => Promise<boolean>;
}) {
  const [text, setText] = useState("");
  const add = async () => {
    if (text.trim() && (await change({ kind: "pin", text, suggestion })))
      setText("");
  };
  return (
    <div>
      <div className="font-medium text-content">
        {suggestion ? "Style suggestions" : "Pinned writing rules"}
      </div>
      <p className="mb-1 text-content-muted">
        {suggestion
          ? "The writer weighs these and decides for each email."
          : "Followed in every email."}
      </p>
      {entries.map((r) => (
        <div key={r.id} className="py-1">
          <p className="whitespace-pre-wrap">{r.text}</p>
          {r.recipient === recipient ? (
            <div className="-ml-1.5 flex flex-wrap">
              <button
                type="button"
                disabled={busy}
                className={action}
                onClick={() =>
                  change({ kind: "move", id: r.id, suggestion: !suggestion })
                }
              >
                {suggestion ? "Make it a rule" : "Make it a suggestion"}
              </button>
              <button
                type="button"
                disabled={busy}
                className={action}
                onClick={() => change({ kind: "unpin", id: r.id })}
              >
                Remove
              </button>
            </div>
          ) : (
            <span className="text-[11px] text-content-muted">Account</span>
          )}
        </div>
      ))}
      <div className="flex gap-1.5">
        <input
          className={field}
          aria-label={suggestion ? "New style suggestion" : "New writing rule"}
          maxLength={500}
          placeholder={
            suggestion ? "Short replies often work best" : "Keep the greeting"
          }
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              e.stopPropagation();
              void add();
            }
          }}
        />
        <button
          type="button"
          className={action}
          disabled={!text.trim() || busy}
          onClick={add}
        >
          {suggestion ? "Add" : "Pin rule"}
        </button>
      </div>
    </div>
  );
}
