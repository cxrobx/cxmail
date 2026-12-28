import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { ChevronRight, ExternalLink } from "lucide-react";
import { api } from "@/lib/tauri";
import {
  capital,
  checkSentence,
  checkStops,
  fillParts,
  isActive,
  isFinished,
  firstSendDay,
  marked,
  names,
  plainError,
  why,
} from "@/lib/campaigns";
import type {
  CampaignDetail,
  CampaignEmail,
  CampaignPlan,
  CampaignRecipient,
  CheckedEmail,
} from "@/types/campaigns";
import { Outcome } from "./Results";
import { cn } from "@/lib/utils";
import { useEmailDrafts } from "./emailDrafts";
import { Confirm, Problem, Question, link, primary, quiet } from "./Question";

type Parts = Record<string, string>;
/** What a decision is about, and the one question when there's no choice to offer. */
type Decision = {
  email: CampaignEmail;
  release: CheckedEmail | null;
  /** The words on screen are a waiting plan's, not the ones the campaign has now. */
  planned: boolean;
  only?: "leave" | "send";
};
type Shown = { title: string; subject: string; body: string };

function stepLabel(email: CampaignEmail, index: number): string {
  if (index === 0) return "First email";
  return email.steps.length > 2 ? `Follow-up ${index}` : "Follow-up";
}

/** "subject_line" reads as "Subject line". A part that is a whole email says which. */
export function partLabel(email: CampaignEmail, name: string): string {
  const whole = email.steps.findIndex((s) => s.body.trim() === `{{${name}}}`);
  return whole < 0
    ? capital(name.replace(/_/g, " ").replace(/\burl\b/, "link"))
    : stepLabel(email, whole);
}

const later = (days: number | undefined) => (days ? `, ${days} day${days === 1 ? "" : "s"} later` : "");

function written(email: CampaignEmail, parts: Parts, detail: CampaignDetail): Shown[] {
  const first = fillParts(email.steps[0]?.subject ?? "", parts);
  const reply = /^re:/i.test(first) ? first : `Re: ${first}`;
  return email.steps.map((s, i) => ({
    title: stepLabel(email, i) + later(i ? detail.steps.find((d) => d.step_order === s.step_order)?.delay_days : 0),
    subject: s.subject ? fillParts(s.subject, parts) : reply,
    body: fillParts(s.body, parts),
  }));
}

/** The finished emails, as they arrive. With `since`, the words that are new are marked. */
function Letters({ shown, since, ending }: { shown: Shown[]; since?: Shown[]; ending?: string }) {
  const words = (now: string, old?: string): ReactNode =>
    old === undefined
      ? now
      : marked(now, old).map((piece, i) =>
          piece.isNew ? (
            <mark key={i} className="rounded-[3px] bg-accent/30 text-inherit">
              {piece.text}
            </mark>
          ) : (
            piece.text
          ),
        );
  return (
    <div className="space-y-4">
      {shown.map((email, i) => (
        <article key={i} aria-label={email.title}>
          {i > 0 && <h4 className="mb-1.5 text-xs font-semibold text-content-muted">{email.title}</h4>}
          <div className="select-text rounded-lg border border-border-subtle bg-surface-solid px-4 py-3.5 text-[13px] leading-relaxed text-content">
            <h4 className="border-b border-border pb-2.5 font-semibold">{words(email.subject, since?.[i]?.subject)}</h4>
            <div className="whitespace-pre-wrap break-words pt-2.5">{words(email.body, since?.[i]?.body)}</div>
            {ending && <div className="mt-3 whitespace-pre-wrap break-words text-xs text-content-muted">{ending}</div>}
          </div>
        </article>
      ))}
      {!ending && (
        <p className="text-xs text-content-muted">The “no thanks” line and any address are added when it sends.</p>
      )}
    </div>
  );
}

type Props = {
  detail: CampaignDetail;
  recipient: CampaignRecipient;
  name: string;
  /** Prepared wording that waits for approval, when it writes this person's email. */
  plan: CampaignPlan | null;
  /** How every email ends, when a plan's preview shows it. */
  planEnding?: string;
  /** Stopped by the check, and a person may send it anyway: the words shown first,
   * and the ones the campaign has now when a plan is about to replace them. */
  release: CheckedEmail | null;
  releaseNow?: CheckedEmail | null;
  /** Campaigns run on another Mac, which keeps replies and outcomes. */
  remote: boolean;
  /** Counts the times the campaign was read again, since a new mailing address changes
   * how an email ends without changing anything in the campaign. */
  reads?: number;
  /** Where this email comes in a draft being read. */
  position: { index: number; total: number } | null;
  onNext: () => void;
  /** Whether the email on screen is the campaign's latest. Approving waits for that. */
  onCurrent: (current: boolean) => void;
  /** Something changed, so the campaign around this reads again. */
  onChanged: () => void;
  /** This person is out of the campaign. */
  onLeft: () => void;
  onOpenReply: (r: CampaignRecipient) => void;
};

/** One person's finished email, and the decision it waits for. */
export default function EmailReader(props: Props) {
  const { detail, recipient, name, plan, position, onCurrent } = props;
  const campaign = detail.summary.id;
  // Wording already applied is what this person's email says, so it opens like any other.
  const assignment = (!plan?.staged && plan?.assignments.find((a) => a.id === recipient.id)) || null;
  const finished = isFinished(detail.summary);

  const [email, setEmail] = useState<CampaignEmail | null>(null);
  const [editing, setEditing] = useState(false);
  const [showsOld, setShowsOld] = useState(false);
  const [showsNow, setShowsNow] = useState(false);
  /** Held as it was when the question opened, so an update behind it can't be decided on unseen. */
  const [choosing, setChoosing] = useState<Decision | null>(null);
  /** Which version of the campaign `email` was read for. */
  const [readFor, setReadFor] = useState("");
  const [stoppingFollowUps, setStopping] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  /** Why the email couldn't be read. Reading it later says nothing about `error`. */
  const [unread, setUnread] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const open = useRef(true);
  const request = useRef(0);
  const shown = useRef<string | null>(null);

  const draft = useEmailDrafts((s) => s.drafts.find((d) => d.campaign === campaign && d.recipient === recipient.id));
  /** Text being typed or saved stays put until it's settled. */
  const idle = !draft && !busy;
  // Somebody typing sees their own words, whatever else is waiting.
  const planned = showsNow || editing ? null : assignment;
  const release = planned ? props.release : assignment ? (props.releaseNow ?? null) : props.release;

  const s = detail.summary;
  const suggested = detail.edits?.find((e) => e.recipient_id === recipient.id)?.created_at;
  // When this changes, the words on screen may be old.
  const words = [detail.steps_sha256, JSON.stringify(recipient.slots), s.show_postal_address, suggested].join("|");
  const latestWords = useRef(words);
  latestWords.current = words;

  const load = useCallback(async () => {
    const mine = ++request.current;
    const reading = latestWords.current;
    const typed = () => useEmailDrafts.getState().drafts.find((d) => d.campaign === campaign && d.recipient === recipient.id);
    const before = typed();
    try {
      const next = await api.campaigns.openEmail(campaign, recipient.id);
      if (!open.current || mine !== request.current) return;
      const kept = typed();
      // Typing started while this was read. The text stays, and saving it over words
      // that changed is refused.
      if (kept && !before && shown.current && kept.seen !== next.revision) return;
      if (kept && kept.seen !== next.revision) {
        useEmailDrafts.getState().drop(campaign, recipient.id);
        setNote("This email changed, so what you had typed was cleared.");
        setEditing(false);
      } else if (kept) {
        setEditing(true);
      } else if (shown.current && shown.current !== next.revision) {
        setNote("This email changed just now. Read it again before you decide.");
        setShowsOld(false);
      }
      shown.current = next.revision;
      setEmail(next);
      setReadFor(reading);
      setUnread(null);
    } catch (err) {
      if (open.current && mine === request.current) setUnread(plainError(err));
    }
  }, [campaign, recipient.id]);

  useEffect(() => {
    open.current = true;
    return () => {
      open.current = false;
    };
  }, []);

  // The campaign read again: this person's words, check or footer may be different.
  // Text being typed stays, and a save of words that changed underneath is refused.
  // A change skipped meanwhile is read once that's settled.
  const version = [
    words,
    recipient.status,
    recipient.steps_sent,
    recipient.approved_at,
    s.status,
    s.needs_reapproval,
    detail.email_check?.checked_at,
    props.reads,
  ].join("|");
  useEffect(() => {
    if (idle || !shown.current) void load();
  }, [load, version, idle]);
  // An earlier save finished after this opened: what is typed now goes on top of it.
  const behind = Boolean(draft && email && draft.seen !== email.revision);
  useEffect(() => {
    if (behind) void load();
  }, [behind, load]);

  const current = email !== null && readFor === words;
  useEffect(() => onCurrent(current), [current, onCurrent]);

  const now: Parts = Object.fromEntries((email?.parts ?? []).map((p) => [p.name, p.value]));
  const suggestion = email && !email.blocked && !email.suggestion?.stale ? (email.suggestion ?? null) : null;
  const text = draft?.text ?? now;
  const changed = Boolean(email?.parts.some((p) => text[p.name]?.trim() !== p.value));
  const waits =
    !finished && email !== null && (release?.state === "held" || (!planned && (Boolean(email.suggestion) || (!email.blocked && email.check?.state === "held"))));

  function type(next: Parts) {
    if (!email) return;
    setNote(null);
    const drafts = useEmailDrafts.getState();
    // Compared as typed: dropping it over a space would take the space away again.
    if (email.parts.some((p) => next[p.name] !== p.value))
      drafts.keep({ campaign, recipient: recipient.id, seen: draft?.seen ?? email.revision, text: next });
    else drafts.drop(campaign, recipient.id);
  }
  function edit(from?: Parts) {
    setChoosing(null);
    setNote(null);
    setError(null);
    setEditing(true);
    if (from) type({ ...now, ...from });
  }
  const decide = (only?: Decision["only"]) => {
    setNote(null);
    setError(null);
    if (email) setChoosing({ email, release, planned: Boolean(planned), only });
  };
  function stopEditing() {
    useEmailDrafts.getState().drop(campaign, recipient.id);
    setEditing(false);
    setError(null);
    void load();
  }

  /** `parts` are the words on screen, and the revision binds the save to them. */
  async function save(parts: Parts, done: string) {
    if (!email || busy) return;
    setBusy(true);
    setError(null);
    setNote(null);
    try {
      const out = await api.campaigns.saveEmail({
        campaign_id: campaign,
        recipient_id: recipient.id,
        revision: email.revision,
        parts,
      });
      useEmailDrafts.getState().saved(campaign, recipient.id, parts, out.revision);
      props.onChanged();
      if (!open.current) return;
      shown.current = out.revision;
      setEmail(out);
      setEditing(false);
      setNote([done, checkSentence(out.check)].filter(Boolean).join(" "));
    } catch (err) {
      if (open.current) setError(plainError(err));
    } finally {
      if (open.current) setBusy(false);
    }
  }

  const old = email ? written(email, now, detail) : [];
  const fresh = email && suggestion ? written(email, suggestion.parts, detail) : null;
  const letters: Shown[] = planned
    ? [
        { title: "First email", subject: planned.subject, body: planned.opener },
        { title: `Follow-up${later(plan?.delay_days)}, if there’s no reply`, subject: planned.followup_subject, body: planned.followup },
      ]
    : editing && email
      ? written(email, text, detail)
      : fresh && !showsOld
        ? fresh
        : old;
  const performance = detail.performance;
  // A waiting plan would undo an edit, and taking somebody out would stop its approval.
  const hasPlan = Boolean(plan && !plan.staged);
  const canEdit = email !== null && !email.blocked && !hasPlan && !waits && !finished;
  const changes = email && suggestion ? email.parts.filter((p) => suggestion.parts[p.name] !== p.value) : [];

  return (
    <section aria-label={`Email to ${name}`} className="flex min-w-0 flex-1 flex-col">
      <div className="flex-1 space-y-3 overflow-y-auto px-5 py-4">
        <header className="flex items-start gap-3">
          <div className="min-w-0 flex-1">
            <h3 className="break-words text-[15px] font-semibold leading-snug text-content">{name}</h3>
            <p className="select-text break-words text-xs text-content-muted">
              {[name !== recipient.email && recipient.email, planned && variants(plan) > 1 && `Version: ${planned.variant}`]
                .filter(Boolean)
                .join(" · ")}
            </p>
          </div>
          {canEdit && !editing && (
            <div className="flex shrink-0 gap-4">
              <button type="button" className={link} disabled={!current} onClick={() => decide("leave")}>
                Leave out
              </button>
              <button type="button" className={link} disabled={!current} onClick={() => edit()}>
                Edit
              </button>
            </div>
          )}
          {email && assignment && !editing && (
            <button type="button" className={cn(link, "shrink-0")} onClick={() => setShowsNow(!showsNow)}>
              {showsNow ? "Show the new wording" : isActive(s) ? "Show what sends now" : "Show the old wording"}
            </button>
          )}
          {fresh && !planned && !editing && (
            <button type="button" className={cn(link, "shrink-0")} onClick={() => setShowsOld(!showsOld)}>
              {showsOld ? "Show the suggested email" : "Show the old email"}
            </button>
          )}
        </header>

        <Problem text={error} />
        <Problem text={unread} />
        {unread && (
          <button type="button" className={quiet} onClick={() => void load()}>
            Try again
          </button>
        )}
        {note && (
          <p role="status" className="text-[13px] text-content-secondary">
            {note}
          </p>
        )}
        {!email && !unread && <p className="text-[13px] text-content-muted">Opening the email…</p>}

        {email && !editing && (
          <>
            {suggestion && !planned && !showsOld && (
              <div role="note" className="rounded-lg border border-border-subtle bg-surface-solid px-3.5 py-2.5 text-[13px]">
                <div className="font-semibold text-content">{suggestion.reason ? "Why it changed" : "What changed"}</div>
                <p className="text-content-secondary">
                  {suggestion.reason ||
                    (changes.length
                      ? `The ${names(changes.map((p) => partLabel(email, p.name).toLowerCase()))}.`
                      : "Nothing in the text.")}
                </p>
                {suggestion.check && (
                  <p className={checkStops(suggestion.check) ? "text-warning" : "text-content-secondary"}>
                    {checkSentence(suggestion.check)}
                  </p>
                )}
              </div>
            )}
            {!note && !(suggestion && !planned && !showsOld) && <Standing email={email} planned={Boolean(planned)} release={release} />}
            {release?.state === "unchecked" && !waits && (
              <button type="button" className={link} disabled={!current} onClick={() => decide("send")}>
                Send it without the check
              </button>
            )}
            {performance && (recipient.steps_sent ?? 0) > 0 && (
              <div className="space-y-2 text-[13px] text-content-secondary">
                <Outcome detail={detail} recipient={recipient} readOnly={props.remote} reload={props.onChanged} />
                <div className="flex flex-wrap gap-4">
                  {/* A reply's place in the mailbox is only known to the Mac that runs campaigns. */}
                  {!props.remote && recipient.reply_account_id && recipient.reply_folder_name && recipient.reply_message_uid && (
                    <button type="button" className={`${link} inline-flex items-center gap-1`} onClick={() => props.onOpenReply(recipient)}>
                      <ExternalLink className="h-3.5 w-3.5" />
                      Open their reply
                    </button>
                  )}
                  {!props.remote && !finished && recipient.status === "active" && (
                    <button type="button" className={link} onClick={() => setStopping(true)}>
                      Stop their follow-ups
                    </button>
                  )}
                </div>
              </div>
            )}
          </>
        )}

        {email && editing && (
          <div className="space-y-3">
            {email.parts.map((p) => {
              const field = {
                value: text[p.name] ?? "",
                disabled: busy,
                onChange: (e: { target: { value: string } }) => type({ ...text, [p.name]: e.target.value }),
                className:
                  "mt-1 w-full resize-none rounded-md border border-border bg-input px-2.5 py-1.5 text-[13px] font-normal leading-relaxed text-content outline-none focus:border-accent [field-sizing:content]",
              };
              return (
                <label key={p.name} className="block text-xs font-semibold text-content-secondary">
                  {partLabel(email, p.name)}
                  {p.single_line ? (
                    <input type="text" maxLength={250} {...field} />
                  ) : (
                    <textarea rows={Math.min(12, (text[p.name] ?? "").split("\n").length + 1)} {...field} />
                  )}
                </label>
              );
            })}
            <h4 className="pt-1 text-xs font-semibold text-content-muted">How it reads</h4>
          </div>
        )}
        {email && (
          <Letters
            shown={letters}
            since={fresh && !showsOld && !editing && !planned ? old : undefined}
            ending={planned ? props.planEnding : email.ending}
          />
        )}
      </div>

      {email && editing ? (
        <Bar hint={`Only ${name}’s email changes.${email.approved ? " Saving approves the new words." : ""}`}>
          <button type="button" className={primary} disabled={busy || !changed || behind} onClick={() => void save(text, "Saved.")}>
            {busy ? "Saving…" : "Save"}
          </button>
          <button type="button" className={quiet} disabled={busy} onClick={stopEditing}>
            Cancel
          </button>
        </Bar>
      ) : waits && suggestion && !planned ? (
        // Only the words on screen can be accepted.
        !showsOld && (
          <Bar hint={email!.approved ? "Using it approves this email. Nothing sends early." : "Using it sends nothing today."}>
            <button
              type="button"
              className={primary}
              disabled={busy || !current}
              onClick={() => void save(suggestion.parts, "Done. This is the email that goes out.")}
            >
              {busy ? "Saving…" : "Use this"}
            </button>
            <button type="button" className={quiet} disabled={busy || !current} onClick={() => decide()}>
              Don’t use it
            </button>
          </Bar>
        )
      ) : waits ? (
        <Bar
          hint={
            planned && isActive(s)
              ? "The new wording waits until you choose. The earlier email can still go out."
              : `${name} gets nothing until you choose.`
          }
        >
          <button type="button" className={primary} disabled={!current} onClick={() => decide()}>
            Choose what to do
          </button>
        </Bar>
      ) : (
        position && (
          <Bar hint={`Email ${position.index + 1} of ${position.total}`} hintFirst>
            {position.index + 1 < position.total && (
              <button type="button" className={quiet} onClick={props.onNext}>
                Next email
              </button>
            )}
          </Bar>
        )
      )}

      {choosing && (
        <Choices
          {...props}
          {...choosing}
          hasPlan={hasPlan}
          onWrite={() => {
            // The words may have moved on behind the question. Then they're read first.
            if (email?.revision === choosing.email.revision) edit(suggestion?.parts);
            else setChoosing(null);
          }}
          onClose={() => setChoosing(null)}
          onFailed={(why) => {
            setChoosing(null);
            setError(why);
          }}
          onLeft={() => {
            setChoosing(null);
            props.onLeft();
          }}
          onDone={(done) => {
            setChoosing(null);
            setNote(done);
            shown.current = null;
            void load();
            props.onChanged();
          }}
        />
      )}
      {stoppingFollowUps && (
        <StopFollowUps {...props} onClose={() => setStopping(false)} />
      )}
    </section>
  );
}

const variants = (plan: CampaignPlan | null) => new Set(plan?.assignments.map((a) => a.variant)).size;

/** Why this email stands where it does, when that isn't simply "it goes out". */
function Standing({ email, planned, release }: { email: CampaignEmail; planned: boolean; release: CheckedEmail | null }) {
  const lines = planned
    ? [release?.state === "held" && `Held by the email check, so it won’t send. ${why(release.reasons)}.`]
    : [
        release?.state === "held" && email.blocked && `Held by the email check, so it won’t send. ${why(release.reasons)}.`,
        email.blocked,
        !email.blocked && email.suggestion?.stale && "New wording was suggested, but this email has changed since, so it can’t be used.",
        !email.blocked && email.check && email.check.state !== "passed" && checkSentence(email.check),
      ];
  const text = lines.filter(Boolean).join(" ");
  if (!text) return null;
  const warn = release || email.suggestion?.stale || checkStops(email.check);
  return <p className={`text-[13px] ${warn ? "text-warning" : "text-content-secondary"}`}>{text}</p>;
}

function Bar({ hint, hintFirst = false, children }: { hint: string; hintFirst?: boolean; children: ReactNode }) {
  const said = <span className="min-w-0 flex-1 text-xs leading-snug text-content-muted">{hint}</span>;
  return (
    <div className="flex flex-wrap items-center gap-2 border-t border-border-subtle px-5 py-3">
      {hintFirst && said}
      {children}
      {!hintFirst && said}
    </div>
  );
}

/** "Don't use it" asks what happens instead, so nobody is left in between. */
function Choices({
  detail,
  recipient,
  name,
  release,
  email,
  planned,
  onWrite,
  onClose,
  onDone,
  onLeft,
  onChanged,
  only,
  hasPlan,
  onFailed,
}: Omit<Props, "release"> &
  Decision & {
    /** Wording waits for the whole campaign, so nobody can be taken out from under it. */
    hasPlan: boolean;
    onWrite: () => void;
    onClose: () => void;
    onFailed: (why: string) => void;
    onDone: (note: string) => void;
  }) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [sure, setSure] = useState(only ?? null);
  const back = () => (only ? onClose() : setSure(null));
  const campaign = detail.summary.id;
  const usable = email.suggestion?.stale === false && !email.blocked;
  const stopped = checkStops(email.check);
  // Their first email is out, so the words and the person stay.
  const out = email.blocked !== null;
  const suggestion = planned ? null : email.suggestion;

  async function run(action: () => Promise<unknown>, after: () => void) {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      await action();
      after();
    } catch (err) {
      onChanged();
      if (only) return onFailed(plainError(err));
      setError(plainError(err));
      setSure(null);
      setBusy(false);
    }
  }

  if (sure === "leave")
    return (
      <Confirm
        title={`Leave ${name} out?`}
        message="They get nothing from this campaign. You can’t add them back to it."
        action="Leave out"
        destructive
        busy={busy}
        onClose={back}
        onConfirm={() => void run(() => api.campaigns.leaveOut(campaign, recipient.id, email.revision), onLeft)}
      />
    );
  if (sure === "send" && release)
    return (
      <Confirm
        title="Send this email anyway?"
        message={`${only ? "It hasn’t been checked. " : ""}It goes out as it is, with the rest of this campaign.`}
        action="Send anyway"
        keep="Keep holding"
        busy={busy}
        onClose={back}
        onConfirm={() =>
          void run(
            () => api.campaigns.sendAnyway(campaign, recipient.id, release.content_sha256),
            () => onDone("Done. It goes out as it is."),
          )
        }
      />
    );

  const reasons = why(email.check?.reasons ?? []);
  const because = reasons && ` ${reasons}.`;
  const intro =
    release && (out || planned)
      ? `The email check held ${planned ? "the new wording" : "it"}, so it won’t go out. ${why(release.reasons)}.`
      : !suggestion
        ? `The email check held this one, so it won’t go out.${because}`
        : email.check?.state === "held"
          ? `The old email can’t go out.${because}`
          : stopped
            ? "The old email hasn’t been checked, so it can’t go out yet."
            : "Nothing goes to them until you choose.";
  const left = Math.max(0, detail.summary.counts.pending - 1);
  const day = isActive(detail.summary) ? firstSendDay(detail.summary) : null;
  const rest = !left
    ? "Nobody else is waiting"
    : day && day > new Date()
      ? `The other ${left === 1 ? "one still goes" : `${left.toLocaleString()} still go`} out ${day.toLocaleDateString(undefined, { weekday: "long" })}`
      : `The other ${left === 1 ? "one isn’t" : `${left.toLocaleString()} aren’t`} affected`;

  return (
    <Question title={`What should happen with ${name}?`} busy={busy} onClose={onClose}>
      <p className="text-content-secondary">{intro}</p>
      <div className="divide-y divide-border overflow-hidden rounded-lg bg-elevated">
        {!out && !planned && !hasPlan && (
          <Choice title="Write my own" line={usable ? "Start from the new wording and change it" : "Change the words yourself"} disabled={busy} onClick={onWrite} />
        )}
        {suggestion && (!stopped || out) && (
          <Choice
            title={out ? "Drop the suggestion" : "Keep the old email"}
            line={email.approved && !out ? "It goes out as you approved it" : "Nothing else changes"}
            disabled={busy}
            onClick={() =>
              void run(
                () => api.campaigns.discardEdit(campaign, recipient.id, email.revision),
                () => onDone(out ? "Done. The suggestion is gone." : "Done. The old email stays."),
              )
            }
          />
        )}
        {release && <Choice title="Send it anyway" line="It goes out as it is" disabled={busy} onClick={() => setSure("send")} />}
        {!out && !hasPlan && <Choice title={`Leave ${name} out`} line={rest} disabled={busy} onClick={() => setSure("leave")} />}
        <Choice title="Decide later" line={planned && isActive(detail.summary) ? "The new wording stays on hold" : `${name} stays on hold`} disabled={busy} onClick={onClose} />
      </div>
      <Problem text={error} />
    </Question>
  );
}

function Choice({ title, line, disabled, onClick }: { title: string; line: string; disabled: boolean; onClick: () => void }) {
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onClick}
      className="flex w-full items-center gap-3 px-3.5 py-2.5 text-left outline-none hover:bg-border focus-visible:bg-border disabled:opacity-50"
    >
      <span className="min-w-0 flex-1">
        <span className="block font-semibold text-content">{title}</span>
        <span className="block text-xs text-content-secondary">{line}</span>
      </span>
      <ChevronRight aria-hidden className="h-4 w-4 shrink-0 text-content-muted" />
    </button>
  );
}

function StopFollowUps({ detail, recipient, name, onClose, onChanged }: Props & { onClose: () => void }) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  return (
    <Confirm
      title={`Stop follow-ups to ${name}?`}
      message="They get nothing more from this campaign. This can’t be undone."
      action="Stop follow-ups"
      destructive
      busy={busy}
      error={error}
      onClose={onClose}
      onConfirm={() => {
        setBusy(true);
        api.campaigns
          .removeRecipients(detail.summary.id, [recipient.email])
          .then(() => {
            onClose();
            onChanged();
          })
          .catch((err) => {
            setError(plainError(err));
            setBusy(false);
          });
      }}
    />
  );
}
