import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import * as DropdownMenu from "@radix-ui/react-dropdown-menu";
import { AlertTriangle, ArrowLeft, Megaphone, MoreHorizontal, Pause, RefreshCw, Settings, Square, Trash2 } from "lucide-react";
import { useCampaignHost } from "@/hooks/useCampaignHost";
import { CAMPAIGN_FOCUS_EVENT, takeCampaignFocus } from "@/lib/campaignLink";
import {
  approvalKey,
  approveAmount,
  approveQuestion,
  canDelete,
  covers,
  everyone,
  headline,
  isActive,
  isFinished,
  listed,
  nameOf,
  plainError,
  releasable,
  reviewMode,
  scheduleKey,
  type Headline,
} from "@/lib/campaigns";
import { api } from "@/lib/tauri";
import { cn } from "@/lib/utils";
import { useMailStore } from "@/stores/mailStore";
import { useUIStore } from "@/stores/uiStore";
import type { CampaignDetail, CampaignPlan, CampaignPreview, CampaignRecipient, CampaignSummary } from "@/types/campaigns";
import CampaignDetails from "./CampaignDetails";
import CampaignList from "./CampaignList";
import CampaignPeople from "./CampaignPeople";
import EmailReader from "./EmailReader";
import { useEmailDrafts } from "./emailDrafts";
import { Confirm, Problem, Question, link, primary, quiet } from "./Question";

/** What an approval would cover: prepared wording when some waits, else the campaign as it is. */
type Review = { id: string; preview: CampaignPreview; plan: CampaignPlan | null };

const TONES: Record<Headline["tone"], string> = {
  good: "text-success",
  warn: "text-warning",
  bad: "text-error",
  quiet: "text-content-muted",
};

export default function CampaignsView() {
  const listWidth = useUIStore((s) => s.messageListWidth);
  const setSettingsOpen = useUIStore((s) => s.setSettingsOpen);
  const openCalendarMessage = useMailStore((s) => s.openCalendarMessage);
  const host = useCampaignHost();

  const [campaigns, setCampaigns] = useState<CampaignSummary[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [loaded, setDetail] = useState<CampaignDetail | null>(null);
  const [loadingList, setLoadingList] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [person, setPerson] = useState<number | null>(null);
  const [showsDetails, setShowsDetails] = useState(false);
  const [confirming, setConfirming] = useState<"stop" | "delete" | null>(null);
  const [found, setReview] = useState<Review | null>(null);
  const [reviewError, setReviewError] = useState<string | null>(null);
  const [reloads, setReloads] = useState(0);
  /** The email on screen is the campaign's latest. */
  const [current, setCurrent] = useState(false);
  /** The exact version the open question is about. */
  const [asking, setAsking] = useState<Review | null>(null);
  const drafts = useEmailDrafts((s) => s.drafts);

  // Only the newest request may fill the screen. An older, slower answer could
  // otherwise put one campaign's emails under another campaign's name.
  const detailRequest = useRef(0);
  const reviewRequest = useRef(0);
  const listRequest = useRef(0);
  const linkRequest = useRef(0);
  const selected = useRef<string | null>(null);
  selected.current = selectedId;

  /** Undefined when a newer read overtook this one. */
  const loadList = useCallback(async () => {
    const mine = ++listRequest.current;
    try {
      const rows = await api.campaigns.list();
      if (mine !== listRequest.current) return undefined;
      setCampaigns(rows);
      setSelectedId((was) => (was && rows.some((r) => r.id === was) ? was : (listed(rows)[0]?.id ?? null)));
      return rows;
    } catch (err) {
      setError(plainError(err));
      return null;
    } finally {
      setLoadingList(false);
    }
  }, []);

  const loadDetail = useCallback(async (id: string) => {
    if (id !== selected.current) return;
    const mine = ++detailRequest.current;
    try {
      const d = await api.campaigns.detail(id);
      if (mine === detailRequest.current) setDetail(d);
    } catch (err) {
      if (mine === detailRequest.current) setError(plainError(err));
    }
  }, []);

  const reload = useCallback(() => {
    void loadList();
    if (selected.current) void loadDetail(selected.current);
  }, [loadList, loadDetail]);

  // While another campaign loads, `loaded` still holds the last one.
  const detail = loaded?.summary.id === selectedId ? loaded : null;
  const summary = detail?.summary ?? campaigns.find((c) => c.id === selectedId) ?? null;
  const review = found?.id === selectedId ? found : null;
  const plan = review?.plan ?? null;
  const mode = plan ? "approve" : summary && reviewMode(summary);

  // Look for prepared wording first: it is what an approval should send. If it can't
  // be read, the ordinary preview still loads for its blockers, but can't be approved.
  const loadReview = useCallback(async (d: CampaignDetail) => {
    const id = d.summary.id;
    const mine = ++reviewRequest.current;
    const current = () => mine === reviewRequest.current && selected.current === id;
    const offered = reviewMode(d.summary) !== null;
    if (isFinished(d.summary)) {
      setReview(null);
      setReviewError(null);
      return;
    }
    let problem: unknown = null;
    try {
      const change = await Promise.resolve(api.campaigns.change(id)).catch((err) => {
        problem = err;
        return null;
      });
      const preview = change?.preview ?? (offered ? await api.campaigns.preview(id, 1) : null);
      if (!current()) return;
      setReview(preview && { id, preview, plan: change?.plan ?? null });
      // It changed since this screen loaded: show that version, which asks again.
      if (preview && !covers(preview, d, change?.plan)) void loadDetail(id);
    } catch (err) {
      problem = err;
      if (current()) setReview(null);
    }
    if (current()) setReviewError(problem && offered ? plainError(problem) : null);
  }, [loadDetail]);

  const latest = useRef(detail);
  latest.current = detail;
  const reviewed =
    detail &&
    [
      selectedId,
      detail.steps_sha256,
      detail.list_sha256,
      detail.summary.status,
      detail.summary.needs_reapproval,
      scheduleKey(detail.summary),
    ].join("|");
  useEffect(() => {
    if (reviewed && latest.current) void loadReview(latest.current);
  }, [reviewed, reloads, loadReview]);

  /** Show the campaign a link names, never a different one. */
  const openFromLink = useCallback(async (id: string) => {
    const mine = ++linkRequest.current;
    setError(null);
    try {
      const rows = await api.campaigns.list();
      if (mine !== linkRequest.current) return;
      listRequest.current++;
      setCampaigns(rows);
      if (rows.some((r) => r.id === id)) {
        // Already open: what the link is about may be newer than what's here.
        if (selected.current === id) {
          void loadDetail(id);
          setReloads((n) => n + 1);
        }
        return setSelectedId(id);
      }
      useUIStore.getState().addToast({
        message: "That campaign isn't here any more. It may have been deleted.",
        type: "error",
        duration: 6000,
      });
    } catch (err) {
      if (mine === linkRequest.current) setError(plainError(err));
    } finally {
      setLoadingList(false);
    }
  }, [loadDetail]);

  useEffect(() => {
    const open = () => {
      const id = takeCampaignFocus();
      if (id) void openFromLink(id);
    };
    open();
    window.addEventListener(CAMPAIGN_FOCUS_EVENT, open);
    return () => window.removeEventListener(CAMPAIGN_FOCUS_EVENT, open);
  }, [openFromLink]);

  useEffect(() => {
    void loadList();
  }, [loadList]);

  useEffect(() => {
    setPerson(null);
    setShowsDetails(false);
    setConfirming(null);
    setAsking(null);
    setReviewError(null);
    setError(null);
    if (selectedId) void loadDetail(selectedId);
  }, [selectedId, loadDetail]);

  useEffect(() => {
    let active = true;
    const stops: (() => void)[] = [];
    const on = (event: string, run: () => void) =>
      Promise.resolve(listen(event, () => active && run()))
        .then((stop) => (active ? stops.push(stop) : stop()))
        .catch(() => {});
    const again = () => {
      reload();
      setReloads((n) => n + 1);
    };
    void on("campaigns-changed", again);
    void on("mcp-activity", reload);
    // The other Mac can't push its changes here, so look again on return.
    if (host.remote) window.addEventListener("focus", again);
    return () => {
      active = false;
      stops.forEach((stop) => stop());
      window.removeEventListener("focus", again);
    };
  }, [host.remote, reload]);

  // A plan already applied is what the campaign says, and its own check read it.
  const unapplied = plan && !plan.staged ? plan : null;
  const check = unapplied ? review?.preview.email_check : detail?.email_check;
  const rows = useMemo(() => detail && everyone(detail, unapplied, check), [detail, unapplied, check]);
  const order = useMemo(() => (rows ? [...rows.needs, ...rows.emails].map((r) => r.id) : []), [rows]);
  const first = order[0] ?? null;
  const reading = person !== null && order.includes(person) ? person : first;
  // Held still, so deciding on one email doesn't move the screen to another.
  useEffect(() => {
    if (reading !== null && reading !== person) setPerson(reading);
  }, [reading, person]);
  const recipient = detail?.recipients.find((r) => r.id === reading) ?? null;

  const unsaved = drafts.find((d) => d.campaign === selectedId && order.includes(d.recipient));
  // While it's on screen the open fields already say so, and a notice would push them down.
  const elsewhere =
    (mode && unsaved && (unsaved.recipient !== reading || showsDetails) && detail?.recipients.find((r) => r.id === unsaved.recipient)) || null;

  async function act(name: string, run: () => Promise<CampaignDetail | void>) {
    if (busy) return;
    setBusy(name);
    setError(null);
    try {
      const updated = await run();
      // Another campaign may have been opened meanwhile.
      if (updated && updated.summary.id === selected.current) {
        detailRequest.current++;
        setDetail(updated);
      }
      setConfirming(null);
      void loadList();
    } catch (err) {
      setError(plainError(err));
      setConfirming(null);
    } finally {
      setBusy(null);
    }
  }

  const pick = (id: string) => {
    linkRequest.current++;
    setSelectedId(id);
  };
  const openSettings = () => {
    setSettingsOpen(true);
    setTimeout(() => document.getElementById("settings-campaigns-section")?.scrollIntoView?.({ behavior: "smooth", block: "start" }), 80);
  };
  const openReply = (r: CampaignRecipient) => {
    if (!r.reply_account_id || !r.reply_folder_name || !r.reply_message_uid) return;
    useMailStore.getState().setSpecialView(null);
    openCalendarMessage(r.reply_message_uid, r.reply_account_id, r.reply_folder_name);
  };

  const blockers = review?.preview.blockers ?? [];
  const draftOrder = mode === "approve" && rows ? rows.emails.map((r) => r.id) : [];
  const at = reading === null ? -1 : draftOrder.indexOf(reading);
  const card = summary && headline(summary, detail, plan, check);
  const canApprove =
    review !== null &&
    !reviewError &&
    !busy &&
    !blockers.length &&
    !unsaved &&
    covers(review.preview, detail, plan) &&
    (showsDetails || !recipient || current);

  return (
    <div className="flex min-w-0 flex-1 overflow-hidden bg-base">
      <div className="flex max-w-[30%] shrink-0 flex-col border-r border-border-subtle bg-base" style={{ width: Math.min(listWidth, 300) }}>
        <div className="flex items-center gap-2 px-4 pb-1 pt-3">
          <h1 className="text-[15px] font-semibold text-content">Campaigns</h1>
          <span className="text-xs tabular-nums text-content-muted">{campaigns.length || ""}</span>
          {host.remote && <span className="min-w-0 truncate text-xs text-content-muted">on {host.name}</span>}
          <span className="flex-1" />
          <IconButton label="Campaign settings" onClick={openSettings} icon={Settings} />
          <IconButton
            label="Refresh campaigns"
            icon={RefreshCw}
            onClick={() => {
              setError(null);
              reload();
              setReloads((n) => n + 1);
            }}
          />
        </div>
        {campaigns.length > 0 ? (
          <CampaignList campaigns={campaigns} selected={selectedId} onSelect={pick} />
        ) : loadingList ? (
          <p className="p-4 text-[13px] text-content-muted">Loading campaigns…</p>
        ) : (
          <div className="p-5 text-center">
            <Megaphone aria-hidden className="mx-auto mb-2 h-7 w-7 text-content-faint" />
            <p className="text-[13px] font-semibold text-content">No campaigns yet</p>
            <p className="mt-1 text-xs leading-relaxed text-content-muted">
              {host.remote
                ? `Campaigns on ${host.name} show here for you to read and approve.`
                : "Choose a sending account and add your mailing address in Settings. Then ask Chat to draft a campaign, and approve it here."}
            </p>
            {!host.remote && (
              <button type="button" onClick={openSettings} className={cn(quiet, "mt-3")}>
                Campaign settings
              </button>
            )}
          </div>
        )}
      </div>

      <div className="flex min-w-0 flex-1 flex-col overflow-hidden bg-base">
        {error && (
          <div role="alert" className="flex items-center gap-2 border-b border-error/30 bg-error/10 px-5 py-2 text-[13px] text-error">
            <AlertTriangle aria-hidden className="h-4 w-4 shrink-0" />
            <span className="flex-1">{error}</span>
            <button type="button" onClick={() => setError(null)} className="underline">
              Dismiss
            </button>
          </div>
        )}
        {!summary || !card ? (
          <div className="flex flex-1 flex-col items-center justify-center gap-2 p-8 text-center text-[13px] text-content-muted">
            <Megaphone aria-hidden className="h-8 w-8 text-content-faint" />
            {loadingList ? "Loading campaigns…" : "Your campaigns show here."}
          </div>
        ) : (
          <>
            <header className="flex items-start gap-4 border-b border-border-subtle px-5 py-4">
              <div className="min-w-0 flex-1">
                <h2 className="break-words text-lg font-semibold leading-snug text-content">{summary.name}</h2>
                <p className="select-text text-xs text-content-muted">From {summary.sender_email}</p>
                <div data-testid="campaign-headline" className="mt-3">
                  <p className={cn("flex items-center gap-1.5 text-xs font-semibold", TONES[card.tone])}>
                    <span aria-hidden className="h-2 w-2 shrink-0 rounded-full bg-current" />
                    {card.state}
                  </p>
                  <p className="mt-0.5 text-base font-semibold leading-snug text-content">{card.big}</p>
                  {card.note && <p className="text-[13px] text-content-secondary">{card.note}</p>}
                </div>
              </div>
              <div className="flex shrink-0 items-center gap-2">
                {mode && (
                  <button
                    type="button"
                    className={primary}
                    disabled={!canApprove}
                    title={unsaved ? "Save or cancel your edit first" : undefined}
                    onClick={() => setAsking(review)}>
                    {plan
                      ? "Approve new wording"
                      : mode === "resume"
                        ? "Resume sending"
                        : `Approve ${approveAmount(summary, review?.preview ?? null)}`}
                  </button>
                )}
                <Actions
                  campaign={summary}
                  busy={busy !== null}
                  onPause={() => void act("pause", () => api.campaigns.pause(summary.id, "desktop_pause"))}
                  onStop={() => setConfirming("stop")}
                  onDelete={() => setConfirming("delete")}
                />
              </div>
            </header>

            <Notices>
              {reviewError && (
                <>
                  {reviewError}{" "}
                  <button type="button" className={link} onClick={() => setReloads((n) => n + 1)}>
                    Try again
                  </button>
                </>
              )}
              {mode && blockers.length > 0 && (
                <>
                  <strong className="font-semibold text-content">Can’t {mode} yet.</strong> {blockers.join(" ")}{" "}
                  {!host.remote && blockers.some((b) => /postal|campaign account/i.test(b)) && (
                    <button type="button" className={link} onClick={openSettings}>
                      Campaign settings
                    </button>
                  )}
                </>
              )}
              {elsewhere && (
                <>
                  Save or cancel your edit to {nameOf(elsewhere)} before you {mode}.{" "}
                  <button
                    type="button"
                    className={link}
                    onClick={() => {
                      setShowsDetails(false);
                      setPerson(elsewhere.id);
                    }}
                  >
                    Show it
                  </button>
                </>
              )}
              {summary.counts.sends_unknown > 0 &&
                `${summary.counts.sends_unknown === 1 ? "1 email" : `${summary.counts.sends_unknown.toLocaleString()} emails`} may or may not have gone out. Check Sent. CXMail won’t try ${summary.counts.sends_unknown === 1 ? "it" : "them"} again.`}
            </Notices>

            {!detail || !rows ? (
              <p className="p-5 text-[13px] text-content-muted">Loading campaign…</p>
            ) : showsDetails ? (
              <>
                <div className="px-5 pt-3">
                  <button type="button" className={cn(link, "inline-flex items-center gap-1")} onClick={() => setShowsDetails(false)}>
                    <ArrowLeft aria-hidden className="h-3.5 w-3.5" />
                    Back to emails
                  </button>
                </div>
                <CampaignDetails
                  detail={detail}
                  remote={host.remote}
                  busy={busy}
                  onChanged={reload}
                  onStartDate={(day) => void act("start-date", () => api.campaigns.setStartDate(detail.summary.id, day))}
                  onShowAddress={(show) => void act("mailing-address", () => api.campaigns.setShowPostalAddress(detail.summary.id, show))}
                />
              </>
            ) : (
              <div className="flex min-h-0 flex-1">
                <CampaignPeople
                  key={detail.summary.id}
                  everyone={rows}
                  selected={reading}
                  onSelect={setPerson}
                  onDetails={() => setShowsDetails(true)}
                />
                {recipient ? (
                  <EmailReader
                    key={`${detail.summary.id}:${recipient.id}`}
                    detail={detail}
                    recipient={recipient}
                    name={nameOf(recipient)}
                    plan={plan}
                    planEnding={planEnding(review)}
                    release={releasable(detail, check, recipient.id)}
                    releaseNow={releasable(detail, detail.email_check, recipient.id)}
                    remote={host.remote}
                    reads={reloads}
                    position={at < 0 ? null : { index: at, total: draftOrder.length }}
                    onCurrent={setCurrent}
                    onNext={() => setPerson(draftOrder[at + 1])}
                    onChanged={reload}
                    onLeft={() => {
                      const gone = recipient.id;
                      setReview(null);
                      setDetail((d) => (d?.summary.id === detail.summary.id ? { ...d, ...leftOut(d, gone) } : d));
                      setPerson(null);
                      reload();
                    }}
                    onOpenReply={openReply}
                  />
                ) : (
                  <p className="flex-1 p-5 text-[13px] text-content-muted">Their emails show here once somebody is added.</p>
                )}
              </div>
            )}
          </>
        )}
      </div>

      {asking && summary && (
        <Approve
          review={asking}
          campaign={summary}
          detail={detail}
          onClose={() => setAsking(null)}
          onDone={() => {
            // Nothing more to approve until the campaign has been read again.
            setReview(null);
            setAsking(null);
            reload();
          }}
          onCheck={async () => {
            for (let tries = 0; tries < 3; tries++) {
              const rows = await loadList();
              if (rows !== undefined) return rows?.find((c) => c.id === asking.id) ?? null;
            }
            return null;
          }}
          onLookAgain={() => {
            setAsking(null);
            reload();
            setReloads((n) => n + 1);
          }}
        />
      )}
      {confirming === "stop" && summary && (
        <Confirm
          title="Stop this campaign?"
          message={`Nothing more will be sent from ${summary.name}. Stopping can’t be undone.`}
          action="Stop campaign"
          keep="Keep campaign"
          destructive
          busy={busy === "stop"}
          onClose={() => setConfirming(null)}
          onConfirm={() => void act("stop", () => api.campaigns.stop(summary.id))}
        />
      )}
      {confirming === "delete" && summary && (
        <Confirm
          title="Delete this campaign?"
          message="It never sent anything, so nothing is lost but the draft."
          action="Delete campaign"
          keep="Keep campaign"
          destructive
          busy={busy === "delete"}
          onClose={() => setConfirming(null)}
          onConfirm={() =>
            void act("delete", async () => {
              await api.campaigns.delete(summary.id);
            })
          }
        />
      )}
    </div>
  );
}

/** The campaign with one person out of it, until it has been read again. */
const leftOut = (d: CampaignDetail, id: number): Partial<CampaignDetail> => ({
  recipients: d.recipients.map((r) => (r.id === id ? { ...r, status: "excluded", exclude_reason: "removed" } : r)),
  edits: d.edits?.filter((e) => e.recipient_id !== id),
});

/** A plan's preview shows a finished email, so what follows the plan's words is the ending. */
function planEnding(review: Review | null): string | undefined {
  const sample = review?.preview.samples[0];
  const opener = review?.plan?.assignments.find((a) => a.email === sample?.email)?.opener.trim();
  const body = sample?.steps[0]?.body_plain.trim();
  return opener && body?.startsWith(opener) ? body.slice(opener.length).trim() || undefined : undefined;
}

function IconButton({ label, icon: Icon, onClick }: { label: string; icon: typeof Settings; onClick: () => void }) {
  return (
    <button
      type="button"
      onClick={onClick}
      title={label}
      aria-label={label}
      className="rounded-md p-1.5 text-content-secondary outline-none hover:bg-surface hover:text-content focus-visible:ring-2 focus-visible:ring-accent"
    >
      <Icon className="h-3.5 w-3.5" />
    </button>
  );
}

function Notices({ children }: { children: React.ReactNode[] }) {
  const shown = children.filter(Boolean);
  if (!shown.length) return null;
  return (
    <div className="space-y-1 border-b border-border-subtle bg-warning/10 px-5 py-2.5 text-[13px] text-content-secondary">
      {shown.map((notice, i) => (
        <p key={i}>{notice}</p>
      ))}
    </div>
  );
}

function Actions({
  campaign,
  busy,
  onPause,
  onStop,
  onDelete,
}: {
  campaign: CampaignSummary;
  busy: boolean;
  onPause: () => void;
  onStop: () => void;
  onDelete: () => void;
}) {
  const item = "flex cursor-default items-center gap-2 rounded-md px-2.5 py-1.5 text-[13px] outline-none data-[highlighted]:bg-elevated";
  if (isFinished(campaign) && !canDelete(campaign)) return null;
  return (
    <DropdownMenu.Root>
      <DropdownMenu.Trigger asChild>
        <button type="button" aria-label="Campaign actions" title="Campaign actions" disabled={busy} className={cn(quiet, "px-2")}>
          <MoreHorizontal className="h-4 w-4" />
        </button>
      </DropdownMenu.Trigger>
      <DropdownMenu.Portal>
        <DropdownMenu.Content align="end" sideOffset={4} className="z-50 min-w-48 rounded-lg border border-border bg-surface-solid p-1 text-content shadow-macos-lg">
          {isActive(campaign) && (
            <DropdownMenu.Item className={item} onSelect={onPause}>
              <Pause className="h-3.5 w-3.5" />
              Pause sending
            </DropdownMenu.Item>
          )}
          {!isFinished(campaign) && (
            <DropdownMenu.Item className={cn(item, "text-error")} onSelect={onStop}>
              <Square className="h-3.5 w-3.5" />
              Stop campaign…
            </DropdownMenu.Item>
          )}
          {canDelete(campaign) && (
            <DropdownMenu.Item className={cn(item, "text-error")} onSelect={onDelete}>
              <Trash2 className="h-3.5 w-3.5" />
              Delete campaign…
            </DropdownMenu.Item>
          )}
        </DropdownMenu.Content>
      </DropdownMenu.Portal>
    </DropdownMenu.Root>
  );
}

/** Who gets it, when, and from which address. It approves exactly the version `review`
 * names; the backend refuses if anything changed since. */
function Approve({
  review: { id, preview, plan },
  campaign,
  detail,
  onClose,
  onDone,
  onCheck,
  onLookAgain,
}: {
  review: Review;
  campaign: CampaignSummary;
  detail: CampaignDetail | null;
  onClose: () => void;
  onDone: () => void;
  /** Where the campaign stands now, after an answer that got lost. */
  onCheck: () => Promise<CampaignSummary | null>;
  onLookAgain: () => void;
}) {
  // Worded once, so an update behind the question can't change what it says.
  const [ask] = useState(() => approveQuestion(campaign, detail, preview, plan));
  const [mode] = useState(() => (plan ? "approve" : reviewMode(campaign)));
  const [wasActive] = useState(() => isActive(campaign));
  const [stood] = useState(() => approvalKey(campaign));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function submit() {
    if (busy) return;
    setBusy(true);
    const live = await onCheck();
    const done = (c: CampaignSummary | null) => c !== null && !wasActive && isActive(c) && !c.needs_reapproval;
    // Approved on another device meanwhile, or by an answer that got lost.
    if (done(live)) return onDone();
    const moved = live && (scheduleKey(live) !== scheduleKey(preview) ? "The schedule or sender" : approvalKey(live) !== stood && "The campaign");
    if (!live || moved) {
      setError(moved ? `${moved} changed since you opened this, so nothing was approved.` : "Couldn’t check the campaign, so nothing was approved.");
      setBusy(false);
      return;
    }
    try {
      if (mode === "resume") await api.campaigns.resume(id, preview.steps_sha256, preview.list_sha256);
      else if (plan && !plan.staged)
        await api.campaigns.approveChange(id, plan.review_sha256, preview.steps_sha256, preview.list_sha256);
      else
        await api.campaigns.approve(
          id,
          preview.steps_sha256,
          preview.list_sha256,
          ...(preview.review_sha256 ? [preview.review_sha256] : []),
        );
      onDone();
    } catch (err) {
      // A lost answer may still have gone through. Never offer to send it twice: what
      // the campaign says now has to be on screen first.
      if (done(await onCheck())) return onDone();
      setError(plainError(err));
      setBusy(false);
    }
  }

  return (
    <Question title={ask.title} busy={busy} onClose={error ? onLookAgain : onClose}>
      <p className="text-content-secondary">{ask.who}</p>
      <dl className="divide-y divide-border border-y border-border">
        {ask.facts.map(([title, value]) => (
          <div key={title} className="flex justify-between gap-4 py-2">
            <dt className="font-semibold">{title}</dt>
            <dd className="min-w-0 break-words text-right text-content-secondary">{value}</dd>
          </div>
        ))}
      </dl>
      <p className="text-content-secondary">{ask.later}</p>
      <Problem text={error} />
      <div className="flex justify-end gap-2 pt-1">
        {error ? (
          <button type="button" className={quiet} onClick={onLookAgain}>
            Look at the campaign again
          </button>
        ) : (
          <>
            <button type="button" className={quiet} disabled={busy} onClick={onClose}>
              Not yet
            </button>
            <button type="button" className={primary} disabled={busy} onClick={() => void submit()}>
              {mode === "resume" ? (busy ? "Resuming…" : "Resume") : busy ? "Approving…" : "Approve"}
            </button>
          </>
        )}
      </div>
    </Question>
  );
}
