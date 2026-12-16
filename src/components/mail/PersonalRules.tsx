import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "@/lib/tauri";
import type {
  PersonalRuleDraft,
  PersonalRulePreview,
  PersonalRuleOverview,
  RulePattern,
} from "@/types/personalRules";

const action =
  "rounded-md px-2 py-1 text-xs text-accent hover:bg-elevated disabled:opacity-50";
const secondary =
  "rounded-md px-2 py-1 text-xs text-content-secondary hover:bg-elevated disabled:opacity-50";
const describe = (p: RulePattern) =>
  p.target === "snooze"
    ? `Snooze mail from ${p.sender} for 24 hours`
    : `Move mail from ${p.sender} to ${p.target[0].toUpperCase() + p.target.slice(1)}`;

function Suggestion({
  proposal,
  reload,
}: {
  proposal: PersonalRuleOverview["proposals"][number];
  reload: (message: string) => void;
}) {
  const [draft, setDraft] = useState<PersonalRuleDraft>({
    pattern: proposal.pattern,
    skip_starred: true,
    skip_files: true,
  });
  const [preview, setPreview] = useState<PersonalRulePreview | null>(null);
  const [includeExisting, setIncludeExisting] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const run = async (command: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      await command();
    } catch (e) {
      setPreview(null);
      setIncludeExisting(false);
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };
  const adjust = (name: "skip_starred" | "skip_files", value: boolean) => {
    setDraft({ ...draft, [name]: value });
    setPreview(null);
    setIncludeExisting(false);
    setError("");
  };
  return (
    <article className="border-b border-border-subtle py-3 last:border-none">
      <h4 className="break-words text-sm font-medium text-content">
        {describe(draft.pattern)}
      </h4>
      <p className="mt-0.5 text-xs text-content-muted">
        {proposal.account} · {proposal.examples} manual{" "}
        {draft.pattern.target === "snooze" ? "snoozes" : "moves"} in 30 days
      </p>
      <div className="my-2 flex flex-wrap gap-x-4 gap-y-1 text-xs text-content-secondary">
        <label>
          <input
            disabled={busy}
            type="checkbox"
            checked={draft.skip_starred}
            onChange={(e) => adjust("skip_starred", e.target.checked)}
          />{" "}
          Exclude starred
        </label>
        <label>
          <input
            disabled={busy}
            type="checkbox"
            checked={draft.skip_files}
            onChange={(e) => adjust("skip_files", e.target.checked)}
          />{" "}
          Exclude attachments
        </label>
      </div>
      {preview && (
        <div className="my-2 rounded-lg bg-surface p-3 text-xs text-content-secondary">
          <p className="font-medium text-content">
            {preview.count} {preview.count === 1 ? "match" : "matches"} in the
            last 30 days · No changes yet
          </p>
          <p className="mt-1 text-content-muted">
            Keeps pinned, muted, snoozed, junk and manually sorted messages
            untouched.
          </p>
          {draft.skip_files && <p className="mt-1 text-content-muted">Waits for attachment checks before sorting.</p>}
          {preview.examples.length > 0 && (
            <ul className="my-2 space-y-0.5">
              {preview.examples.map((subject, index) => (
                <li className="truncate" key={index}>
                  {subject}
                </li>
              ))}
            </ul>
          )}
          {preview.ids.length > 0 ? (
            <label className="flex items-center gap-1.5">
              <input
                disabled={busy}
                type="checkbox"
                checked={includeExisting}
                onChange={(e) => setIncludeExisting(e.target.checked)}
              />
              Also apply to {preview.count} existing{" "}
              {preview.count === 1 ? "message" : "messages"}
            </label>
          ) : (
            <p className="mt-1">This rule will only run on incoming mail.</p>
          )}
        </div>
      )}
      <div className="-ml-2 flex flex-wrap gap-1">
        {!preview ? (
          <button
            disabled={busy}
            className={action}
            onClick={() =>
              run(async () =>
                setPreview(await api.rules.previewPersonal(draft)),
              )
            }
          >
            Preview
          </button>
        ) : (
          <button
            disabled={busy}
            className={action + " bg-accent/10"}
            onClick={() =>
              run(async () => {
                await api.rules.activatePersonal(
                  draft,
                  includeExisting ? preview.ids : null,
                );
                reload(
                  includeExisting
                    ? "Rule enabled and reviewed matches updated."
                    : "Rule enabled for incoming mail.",
                );
              })
            }
          >
            Enable rule{includeExisting ? ` and update ${preview.count}` : ""}
          </button>
        )}
        <button
          disabled={busy}
          className={secondary}
          onClick={() =>
            run(async () => {
              await api.rules.dismissPersonal(draft);
              reload("Suggestion dismissed.");
            })
          }
        >
          Dismiss
        </button>
      </div>
      {error && (
        <p className="mt-1 text-xs text-error" role="alert">
          {error}
        </p>
      )}
    </article>
  );
}

export default function PersonalRules() {
  const [data, setData] = useState<PersonalRuleOverview | null>(null);
  const [error, setError] = useState("");
  const [message, setMessage] = useState("");
  const [undoing, setUndoing] = useState(false);
  const revision = useRef(0);
  const load = useCallback(async () => {
    const request = ++revision.current;
    setError("");
    try {
      const overview = await api.rules.personal();
      if (revision.current === request) setData(overview);
    } catch (e) {
      if (revision.current === request) setError(String(e));
    }
  }, []);
  useEffect(() => {
    void load();
    return () => {
      revision.current++;
    };
  }, [load]);
  const reload = (result: string) => {
    setMessage(result);
    window.dispatchEvent(new CustomEvent("cxmail:refresh-messages"));
    void load();
  };
  return (
    <section
      className="mb-4 border-y border-border-subtle py-3"
      aria-label="Personal rules"
    >
      <h3 className="text-sm font-medium text-content">Suggested rules</h3>
      {message && (
        <p role="status" className="mt-2 text-xs text-accent">
          {message}
        </p>
      )}
      {error && (
        <p role="alert" className="text-xs text-error">
          {error}{" "}
          <button className={action} onClick={load}>
            Retry
          </button>
        </p>
      )}
      {data && (
        <>
          {!data.proposals.length && (
            <p className="mt-1 text-xs leading-relaxed text-content-muted">
              After three similar category moves or snoozes from one sender, you
              can preview a rule here. Nothing runs until you enable it.
            </p>
          )}
          {data.proposals.map((proposal) => (
            <Suggestion
              key={JSON.stringify(proposal.pattern)}
              proposal={proposal}
              reload={reload}
            />
          ))}
          {data.history.length > 0 && (
            <details className="mt-2">
              <summary className="cursor-pointer text-xs text-accent">
                Personal rule history · {data.history.length}
              </summary>
              {data.history.map((rule) => (
                <div
                  className="mt-2 flex items-center gap-2 border-t border-border-subtle pt-2"
                  key={rule.id}
                >
                  <div className="min-w-0 flex-1">
                    <p className="break-words text-sm text-content">
                      {describe(rule.pattern)}
                    </p>
                    <p className="text-xs text-content-muted">
                      {rule.account} ·{" "}
                      {rule.state === "active" ? "Enabled" : "Undone"} ·{" "}
                      {rule.changes} changes
                    </p>
                    {(rule.skip_starred || rule.skip_files) && (
                      <p className="text-xs text-content-muted">
                        {[
                          rule.skip_starred ? "Excludes stars" : null,
                          rule.skip_files ? "Excludes attachments" : null,
                        ]
                          .filter(Boolean)
                          .join(" · ")}
                      </p>
                    )}
                  </div>
                  {rule.state === "active" && (
                    <button
                      disabled={undoing}
                      className={action}
                      onClick={async () => {
                        if (undoing) return;
                        setUndoing(true);
                        try {
                          const changes = await api.rules.undoPersonal(rule.id);
                          reload(
                            `Rule disabled. Restored ${changes} ${changes === 1 ? "message" : "messages"}. Later edits were preserved.`,
                          );
                        } catch (e) {
                          setError(String(e));
                        } finally {
                          setUndoing(false);
                        }
                      }}
                    >
                      Disable &amp; undo
                    </button>
                  )}
                </div>
              ))}
            </details>
          )}
        </>
      )}
    </section>
  );
}
