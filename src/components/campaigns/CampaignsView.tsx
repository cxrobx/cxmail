import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  AlertTriangle,
  ChartNoAxesColumn,
  ArrowLeft,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Clock,
  CalendarClock,
  Copy,
  ExternalLink,
  Mail,
  MapPin,
  Megaphone,
  Pause,
  Play,
  RefreshCw,
  Send,
  Settings,
  ShieldAlert,
  Square,
  Trash2,
  Users,
} from "lucide-react";
import { Forecast, Results, Outcome } from "./Results";
import EmailCheck from "./EmailCheck";
import EmailEditor, { SuggestedEdits } from "./EmailEditor";
import PlannedWording from "./PlannedWording";
import { useCampaignHost } from "@/hooks/useCampaignHost";
import { CAMPAIGN_FOCUS_EVENT, takeCampaignFocus } from "@/lib/campaignLink";
import { api } from "@/lib/tauri";
import { useMailStore } from "@/stores/mailStore";
import { useUIStore } from "@/stores/uiStore";
import { cn } from "@/lib/utils";
import type {
  CampaignDetail,
  CampaignPlan,
  CampaignPreview,
  CampaignRecipient,
  CampaignSummary,
} from "@/types/campaigns";

type FilterKey = "all" | "needs_approval" | "sending" | "paused" | "stopped" | "completed";
type DetailTab = "results" | "steps" | "recipients" | "activity";

const STOP_RULE_REASONS = new Set([
  "bounce_threshold",
  "unsubscribe_threshold",
  "fingerprint_mismatch",
  "approval_expired",
  "sender_disabled",
]);

/** Zero send rows in any status: nothing was ever handed to SMTP. */
function neverSent(c: Pick<CampaignSummary, "counts">): boolean {
  return (c.counts?.sends_total ?? -1) === 0;
}

/** A person may delete any campaign that never sent anything, unless it is mid-send. */
function canDeleteCampaign(c: Pick<CampaignSummary, "status" | "counts">): boolean {
  return neverSent(c) && c.status !== "sending";
}

/** A start date is a local calendar day; build it in local time so it never
 * shifts a day the way `new Date("2026-12-14")` (UTC midnight) can. */
function parseStartDate(ymd: string | null | undefined): Date | null {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(ymd ?? "");
  return m ? new Date(Number(m[1]), Number(m[2]) - 1, Number(m[3])) : null;
}

function formatStartDate(ymd: string | null | undefined, short = false): string {
  const d = parseStartDate(ymd);
  if (!d) return ymd ?? "";
  return d.toLocaleDateString(
    undefined,
    short
      ? { month: "short", day: "numeric" }
      : { weekday: "short", month: "short", day: "numeric" },
  );
}

function todayYmd(): string {
  const d = new Date();
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

/** The start date can change until anything is sent; the backend enforces the same rule. */
function canEditStartDate(c: Pick<CampaignSummary, "status" | "counts">): boolean {
  return c.status !== "completed" && c.status !== "stopped" && neverSent(c);
}

/** Someone has to approve this before it sends (again). */
function needsApproval(
  c: Pick<CampaignSummary, "status" | "needs_reapproval" | "pause_reason">,
): boolean {
  return c.status === "draft" || c.needs_reapproval || c.pause_reason === "approval_expired";
}

function statusPill(
  c: Pick<
    CampaignSummary,
    "status" | "needs_reapproval" | "pause_reason" | "counts" | "scheduled" | "start_date"
  >,
) {
  if (c.needs_reapproval) {
    return {
      label: "Needs re-approval",
      cls: "bg-warning/20 text-warning",
    };
  }
  // Approved but waiting for its start date: a label on the status, not a status.
  if (c.scheduled && c.start_date) {
    return {
      label: `Scheduled · ${formatStartDate(c.start_date, true)}`,
      cls: "bg-accent/20 text-accent",
    };
  }
  switch (c.status) {
    case "draft":
      return { label: "Draft", cls: "bg-elevated text-content-secondary" };
    case "approved":
      return { label: "Approved", cls: "bg-accent/20 text-accent" };
    case "sending":
      return { label: "Sending", cls: "bg-success/20 text-success" };
    case "paused":
      if (c.pause_reason && STOP_RULE_REASONS.has(c.pause_reason)) {
        return { label: "Paused (rule)", cls: "bg-error/20 text-error" };
      }
      return { label: "Paused", cls: "bg-warning/20 text-warning" };
    case "completed":
      return { label: "Completed", cls: "bg-success/15 text-success" };
    case "stopped":
      return {
        label: neverSent(c) ? "Stopped · never sent" : "Stopped",
        cls: "bg-elevated text-content-muted",
      };
    default:
      return { label: c.status, cls: "bg-elevated text-content-secondary" };
  }
}

function recipientStatusClass(status: string): string {
  switch (status) {
    case "replied":
      return "bg-accent/20 text-accent";
    case "done":
      return "bg-success/20 text-success";
    case "active":
      return "bg-success/15 text-success";
    case "bounced":
    case "unsubscribed":
      return "bg-error/15 text-error";
    case "excluded":
      return "bg-elevated text-content-muted";
    default:
      return "bg-surface text-content-secondary";
  }
}

function shortHash(sha: string): string {
  if (sha.length <= 12) return sha;
  return `${sha.slice(0, 6)}…${sha.slice(-4)}`;
}

function formatDateTime(iso: string | null | undefined): string {
  if (!iso) return "—";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString(undefined, {
    month: "short",
    day: "numeric",
    hour: "numeric",
    minute: "2-digit",
  });
}

function formatPauseReason(reason: string | null): string {
  switch (reason) {
    case "bounce_threshold":
      return "Auto-paused: bounce rate exceeded safety threshold (>5% after 20 sends or 3 in a row).";
    case "unsubscribe_threshold":
      return "Auto-paused: unsubscribe rate exceeded safety threshold (>3% after 20 sends).";
    case "fingerprint_mismatch":
      return "Auto-paused: campaign steps or recipients no longer match the approved fingerprints.";
    case "approval_expired":
      return "Auto-paused: campaign approval expired. Re-review and approve to continue.";
    case "sender_disabled":
      return "Auto-paused: sender account is no longer marked as a campaign sender.";
    case "content_edited":
      return "Paused because campaign steps or settings were edited after approval.";
    case "recipients_added":
      return "Paused for delta review of newly added recipients.";
    default:
      return reason ? `Paused (${reason}).` : "Campaign is paused.";
  }
}

function matchesFilter(c: CampaignSummary, filter: FilterKey): boolean {
  switch (filter) {
    case "all":
      return true;
    case "needs_approval":
      return needsApproval(c) || (c.edits_waiting ?? 0) > 0;
    case "sending":
      return c.status === "sending" || c.status === "approved";
    case "paused":
      return c.status === "paused";
    case "stopped":
      return c.status === "stopped";
    case "completed":
      return c.status === "completed";
  }
}

export default function CampaignsView() {
  const messageListWidth = useUIStore((s) => s.messageListWidth);
  const setSettingsOpen = useUIStore((s) => s.setSettingsOpen);
  const openCalendarMessage = useMailStore((s) => s.openCalendarMessage);
  const host = useCampaignHost();

  const [campaigns, setCampaigns] = useState<CampaignSummary[]>([]);
  const [filter, setFilter] = useState<FilterKey>("all");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [detail, setDetail] = useState<CampaignDetail | null>(null);
  const [tab, setTab] = useState<DetailTab>("steps");
  const [loadingList, setLoadingList] = useState(true);
  const [loadingDetail, setLoadingDetail] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [actionBusy, setActionBusy] = useState<string | null>(null);
  const [confirmStop, setConfirmStop] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [recipientQuery, setRecipientQuery] = useState("");
  const [recipientStatusFilter, setRecipientStatusFilter] = useState<string>("all");

  // One person's email, opened over the campaign or its review
  const [editing, setEditing] = useState<number | null>(null);

  // Approval screen inline takeover state
  const [reviewing, setReviewing] = useState(false);
  const [preview, setPreview] = useState<CampaignPreview | null>(null);
  // Prepared wording this review would apply. Null for an ordinary approval.
  const [plan, setPlan] = useState<CampaignPlan | null>(null);
  const [loadingPreview, setLoadingPreview] = useState(false);
  const [sampleIdx, setSampleIdx] = useState(0);
  const [stepIdx, setStepIdx] = useState(0);
  const [expandedExclusion, setExpandedExclusion] = useState<string | null>(null);
  const [copiedHash, setCopiedHash] = useState<"steps" | "list" | null>(null);
  const [approveArmed, setApproveArmed] = useState(false);
  const armTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  // Only the newest request may fill the screen. An older, slower answer could
  // otherwise put one campaign's emails under another campaign's name.
  const detailRequest = useRef(0);
  const previewRequest = useRef(0);
  const linkRequest = useRef(0);
  const selected = useRef<string | null>(null);
  selected.current = selectedId;

  const loadList = useCallback(async () => {
    try {
      const rows = await api.campaigns.list();
      setCampaigns(rows);
      const kept = rows.some((r) => r.id === selected.current);
      // The campaign under review is gone. The next one opens as details, never
      // as a review nobody asked for.
      if (selected.current && !kept) setReviewing(false);
      setSelectedId((prev) => {
        if (prev && rows.some((r) => r.id === prev)) return prev;
        return rows[0]?.id ?? null;
      });
      return rows;
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
      return null;
    } finally {
      setLoadingList(false);
    }
  }, []);

  const loadDetail = useCallback(async (id: string) => {
    const request = ++detailRequest.current;
    const current = () => request === detailRequest.current;
    setLoadingDetail(true);
    setError(null);
    try {
      const d = await api.campaigns.detail(id);
      if (current()) setDetail(d);
    } catch (err) {
      if (current()) setError(err instanceof Error ? err.message : String(err));
    } finally {
      if (current()) setLoadingDetail(false);
    }
  }, []);

  const loadPreview = useCallback(async (id: string) => {
    const request = ++previewRequest.current;
    const current = () => request === previewRequest.current;
    setLoadingPreview(true);
    setPreview(null);
    setPlan(null);
    setError(null);
    setApproveArmed(false);
    setSampleIdx(0);
    setStepIdx(0);
    let problem: unknown = null;
    try {
      // Prepared wording comes first: it is what a draft's approval should send.
      // If it can't be read, the ordinary preview still loads, and the backend
      // blocks its approval for as long as a draft has wording waiting.
      const change = await Promise.resolve(api.campaigns.change(id)).catch((err) => {
        problem = err;
        return null;
      });
      const p = change?.preview ?? (await api.campaigns.preview(id, 3));
      if (!current()) return;
      if (!change && (p.status === "approved" || p.status === "sending")) {
        // Opened for a change that is gone. There is nothing to approve here.
        setReviewing(false);
      }
      setPlan(change?.plan ?? null);
      setPreview(p);
    } catch (err) {
      problem = err;
    } finally {
      if (current()) {
        if (problem) setError(problem instanceof Error ? problem.message : String(problem));
        setLoadingPreview(false);
      }
    }
  }, []);

  /** Show the campaign a link names, never a different one. */
  const openFromLink = useCallback(async (id: string) => {
    const request = ++linkRequest.current;
    const current = () => request === linkRequest.current;
    setFilter("all");
    setReviewing(false);
    setEditing(null);
    setError(null);
    try {
      const rows = await api.campaigns.list();
      if (!current()) return;
      setCampaigns(rows);
      const row = rows.find((r) => r.id === id);
      if (!row) {
        useUIStore.getState().addToast({
          message: "That campaign isn't here any more. It may have been deleted.",
          type: "error",
          duration: 6000,
        });
        return;
      }
      setSelectedId(id);
      selected.current = id;
      // A running campaign can have new wording waiting for the people it hasn't reached.
      const review = needsApproval(row)
        ? row.counts.eligible > 0 && row.status !== "stopped" && row.status !== "completed"
        : Boolean(await Promise.resolve(api.campaigns.change(id)).catch(() => null));
      // Someone may have picked another campaign while that was checked.
      if (review && current() && selected.current === id) setReviewing(true);
    } catch (err) {
      if (current()) setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoadingList(false);
    }
  }, []);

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
    if (!selectedId) {
      setDetail(null);
      return;
    }
    setConfirmStop(false);
    setConfirmDelete(false);
    setEditing(null);
    void loadDetail(selectedId);
    if (reviewing) {
      void loadPreview(selectedId);
    }
  }, [selectedId, loadDetail, loadPreview, reviewing]);

  useEffect(() => {
    let active = true;
    const unlisteners: (() => void)[] = [];
    const refresh = () => {
      if (!active) return;
      void loadList();
      if (selectedId) {
        void loadDetail(selectedId);
        if (reviewing) void loadPreview(selectedId);
      }
    };
    Promise.resolve(listen("campaigns-changed", refresh))
      .then((u) => {
        if (active) unlisteners.push(u);
        else u();
      })
      .catch(() => {});
    Promise.resolve(listen("mcp-activity", refresh))
      .then((u) => {
        if (active) unlisteners.push(u);
        else u();
      })
      .catch(() => {});
    return () => {
      active = false;
      unlisteners.forEach((u) => u());
      if (armTimerRef.current) clearTimeout(armTimerRef.current);
    };
  }, [loadList, loadDetail, loadPreview, selectedId, reviewing]);

  // The other Mac can't push its changes here, so look again on return. A review
  // in progress is left alone: approval is refused there if anything changed.
  useEffect(() => {
    if (!host.remote) return;
    const refresh = () => {
      void loadList();
      if (selectedId && !reviewing) void loadDetail(selectedId);
    };
    window.addEventListener("focus", refresh);
    return () => window.removeEventListener("focus", refresh);
  }, [host.remote, loadList, loadDetail, selectedId, reviewing]);

  const filteredCampaigns = useMemo(
    () => campaigns.filter((c) => matchesFilter(c, filter)),
    [campaigns, filter],
  );

  const filteredRecipients = useMemo(() => {
    if (!detail) return [];
    const q = recipientQuery.trim().toLowerCase();
    return detail.recipients.filter((r) => {
      if (recipientStatusFilter !== "all" && r.status !== recipientStatusFilter) {
        return false;
      }
      if (q) {
        return (
          r.email.toLowerCase().includes(q) ||
          (r.exclude_reason ?? "").toLowerCase().includes(q)
        );
      }
      return true;
    });
  }, [detail, recipientQuery, recipientStatusFilter]);

  const openSettingsCampaigns = () => {
    setSettingsOpen(true);
    setTimeout(() => {
      const el = document.getElementById("settings-campaigns-section");
      if (el && typeof el.scrollIntoView === "function") {
        el.scrollIntoView({ behavior: "smooth", block: "start" });
      }
    }, 80);
  };

  const handleOpenReview = () => {
    if (selectedId) setReviewing(true); // the effect above loads the preview
  };

  const handlePause = async () => {
    if (!detail) return;
    setActionBusy("pause");
    setError(null);
    try {
      const updated = await api.campaigns.pause(detail.summary.id, "desktop_pause");
      setDetail(updated);
      void loadList();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setActionBusy(null);
    }
  };

  const handleResume = async () => {
    if (!detail) return;
    setActionBusy("resume");
    setError(null);
    try {
      const updated = await api.campaigns.resume(
        detail.summary.id,
        detail.steps_sha256,
        detail.list_sha256,
      );
      setDetail(updated);
      void loadList();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setActionBusy(null);
    }
  };

  const handleSetStartDate = async (startDate: string | null) => {
    if (!detail) return;
    setActionBusy("start-date");
    setError(null);
    try {
      const updated = await api.campaigns.setStartDate(detail.summary.id, startDate);
      setDetail(updated);
      void loadList();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setActionBusy(null);
    }
  };

  const handleShowAddress = async (show: boolean) => {
    if (!detail) return;
    setActionBusy("mailing-address");
    setError(null);
    try {
      setDetail(await api.campaigns.setShowPostalAddress(detail.summary.id, show));
      void loadList();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setActionBusy(null);
    }
  };

  const handleStop = async () => {
    if (!detail) return;
    setActionBusy("stop");
    setError(null);
    try {
      const updated = await api.campaigns.stop(detail.summary.id);
      setDetail(updated);
      setConfirmStop(false);
      void loadList();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setActionBusy(null);
    }
  };

  const handleDelete = async () => {
    if (!detail) return;
    const id = detail.summary.id;
    setActionBusy("delete");
    setError(null);
    try {
      await api.campaigns.delete(id);
      setConfirmDelete(false);
      setReviewing(false);
      setDetail(null);
      setCampaigns((rows) => rows.filter((r) => r.id !== id));
      setSelectedId(null);
      void loadList();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
      setConfirmDelete(false);
    } finally {
      setActionBusy(null);
    }
  };

  const handleRemoveRecipient = async (email: string) => {
    if (!detail) return;
    setError(null);
    try {
      await api.campaigns.removeRecipients(detail.summary.id, [email]);
      await loadDetail(detail.summary.id);
      void loadList();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleOpenReplyThread = (r: CampaignRecipient) => {
    if (r.reply_account_id && r.reply_folder_name && r.reply_message_uid) {
      useMailStore.getState().setSpecialView(null);
      openCalendarMessage(r.reply_message_uid, r.reply_account_id, r.reply_folder_name);
    }
  };

  const handleApproveClick = async () => {
    if (!preview || preview.blockers.length > 0) return;
    if (!approveArmed) {
      setApproveArmed(true);
      if (armTimerRef.current) clearTimeout(armTimerRef.current);
      armTimerRef.current = setTimeout(() => setApproveArmed(false), 4500);
      return;
    }
    if (armTimerRef.current) clearTimeout(armTimerRef.current);
    setActionBusy("approve");
    setError(null);
    try {
      if (plan && !plan.staged) {
        await api.campaigns.approveChange(
          plan.campaign_id,
          plan.review_sha256,
          preview.steps_sha256,
          preview.list_sha256,
        );
      } else {
        await api.campaigns.approve(
          preview.campaign_id,
          preview.steps_sha256,
          preview.list_sha256,
          ...(preview.review_sha256 ? [preview.review_sha256] : []),
        );
      }
      setApproveArmed(false);
      setReviewing(false);
      await loadDetail(preview.campaign_id);
      await loadList();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
      setApproveArmed(false);
      // A lost answer may still have been approved. If so, show that instead of
      // a review that would approve it a second time.
      const id = preview.campaign_id;
      const before = campaigns.find((c) => c.id === id);
      const after = (await loadList())?.find((c) => c.id === id);
      if (before && after && needsApproval(before) && !needsApproval(after)) setReviewing(false);
    } finally {
      setActionBusy(null);
    }
  };

  const handleCopyHash = async (which: "steps" | "list", value: string) => {
    try {
      await navigator.clipboard.writeText(value);
      setCopiedHash(which);
      setTimeout(() => setCopiedHash((cur) => (cur === which ? null : cur)), 1500);
    } catch {
      // Clipboard may be unavailable in headless preview
    }
  };

  // While another campaign loads, `detail` still holds the last one.
  const summary = detail && detail.summary.id === selectedId ? detail.summary : null;
  const needsApprovalAction = summary !== null && needsApproval(summary);
  const canPause =
    summary !== null && (summary.status === "approved" || summary.status === "sending");
  const canResumeDirectly =
    summary !== null &&
    summary.status === "paused" &&
    !summary.needs_reapproval &&
    summary.pause_reason !== "approval_expired" &&
    summary.pause_reason !== "fingerprint_mismatch" &&
    summary.sender_is_campaign_account;
  const canStop =
    summary !== null &&
    summary.status !== "stopped" &&
    summary.status !== "completed";
  const canDelete = summary !== null && canDeleteCampaign(summary);

  return (
    <div className="flex min-w-0 flex-1 overflow-hidden bg-base">
      {/* Left list column */}
      <div
        className="flex shrink-0 flex-col border-r border-border-subtle bg-base"
        style={{ width: messageListWidth }}
      >
        <div className="flex items-center justify-between border-b border-border-subtle px-3 py-2.5">
          <div className="flex items-center gap-2">
            <Megaphone className="h-4 w-4 text-accent" />
            <h1 className="text-sm font-semibold text-content">Campaigns</h1>
            <span className="tabular-nums text-xs text-content-muted">
              {campaigns.length}
            </span>
            {host.remote && (
              <span className="truncate text-[11px] text-content-muted">on {host.name}</span>
            )}
          </div>
          <div className="flex items-center gap-1">
            <button
              type="button"
              onClick={openSettingsCampaigns}
              title="Campaign settings"
              aria-label="Campaign settings"
              className="rounded-md p-1 text-content-secondary hover:bg-surface hover:text-content"
            >
              <Settings className="h-3.5 w-3.5" />
            </button>
            <button
              type="button"
              onClick={() => {
                void loadList();
                if (selectedId) void loadDetail(selectedId);
              }}
              title="Refresh campaigns"
              aria-label="Refresh campaigns"
              className="rounded-md p-1 text-content-secondary hover:bg-surface hover:text-content"
            >
              <RefreshCw className="h-3.5 w-3.5" />
            </button>
          </div>
        </div>

        {/* Filter chips */}
        <div className="flex flex-wrap gap-1 border-b border-border-subtle px-3 py-2">
          {(
            [
              ["all", "All"],
              ["needs_approval", "Needs approval"],
              ["sending", "Sending"],
              ["paused", "Paused"],
              ["stopped", "Stopped"],
              ["completed", "Completed"],
            ] as [FilterKey, string][]
          ).map(([key, label]) => (
            <button
              key={key}
              type="button"
              onClick={() => setFilter(key)}
              className={cn(
                "rounded-full px-2 py-0.5 text-[11px] font-medium transition-colors",
                filter === key
                  ? "bg-accent/20 text-accent"
                  : "bg-surface text-content-secondary hover:text-content",
              )}
            >
              {label}
            </button>
          ))}
        </div>

        {/* Campaign list */}
        <div className="flex-1 overflow-y-auto divide-y divide-border-subtle">
          {loadingList ? (
            <div className="p-4 text-xs text-content-muted">Loading campaigns…</div>
          ) : filteredCampaigns.length === 0 ? (
            <div className="p-5 text-center">
              <Megaphone className="mx-auto mb-2 h-7 w-7 text-content-faint" />
              <p className="text-xs font-medium text-content">
                {campaigns.length === 0 ? "No campaigns yet" : "No campaigns match this filter"}
              </p>
              <p className="mt-1 text-[11px] leading-relaxed text-content-muted">
                {host.remote
                  ? `Campaigns on ${host.name} show here for review and approval.`
                  : "Enable a dedicated campaign sender account and postal address in Settings, then ask Chat to prepare a draft and approve it here."}
              </p>
              {!host.remote && (
                <button
                  type="button"
                  onClick={openSettingsCampaigns}
                  className="mt-3 rounded-md bg-elevated px-2.5 py-1 text-xs font-medium text-content hover:bg-surface"
                >
                  Open Settings → Campaigns
                </button>
              )}
            </div>
          ) : (
            filteredCampaigns.map((c) => {
              const pill = statusPill(c);
              const selected = c.id === selectedId;
              const eligible = Math.max(c.counts.eligible, 1);
              const progressed =
                c.counts.done +
                c.counts.replied +
                c.counts.bounced +
                c.counts.unsubscribed +
                c.counts.active;
              const pct = Math.min(100, Math.round((progressed / eligible) * 100));
              return (
                <button
                  key={c.id}
                  type="button"
                  onClick={() => {
                    setSelectedId(c.id);
                    setReviewing(false);
                    setEditing(null);
                  }}
                  className={cn(
                    "flex w-full flex-col gap-1.5 px-3 py-2.5 text-left transition-colors",
                    selected ? "bg-accent/12" : "hover:bg-surface/80",
                  )}
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="min-w-0 flex-1 truncate text-xs font-semibold text-content">
                      {c.name}
                    </span>
                    <span
                      className={cn(
                        "shrink-0 rounded-full px-1.5 py-0.5 text-[10px] font-medium",
                        pill.cls,
                      )}
                    >
                      {pill.label}
                    </span>
                  </div>
                  <div className="flex items-center gap-1.5 truncate text-[11px] text-content-secondary">
                    <span className="truncate">{c.sender_email}</span>
                    <span>·</span>
                    <span className="tabular-nums">
                      {c.counts.sends_sent}/{c.counts.eligible} sent
                    </span>
                    {(c.edits_waiting ?? 0) > 0 && (
                      <>
                        <span>·</span>
                        <span className="tabular-nums text-warning">
                          {c.edits_waiting} edit{c.edits_waiting === 1 ? "" : "s"} to review
                        </span>
                      </>
                    )}
                    {c.counts.replied > 0 && (
                      <>
                        <span>·</span>
                        <span className="tabular-nums text-accent">
                          {c.counts.replied} repl{c.counts.replied === 1 ? "y" : "ies"}
                        </span>
                      </>
                    )}
                    <span>·</span>
                    <span className="tabular-nums text-content-muted">
                      {c.start_date && c.counts.sends_sent === 0 && !c.scheduled
                        ? `starts ${formatStartDate(c.start_date, true)}`
                        : `${c.counts.sends_today_campaign} today`}
                    </span>
                  </div>
                  <div className="h-0.5 w-full overflow-hidden rounded-full bg-surface">
                    <div
                      className={cn(
                        "h-full transition-all",
                        c.status === "paused" && c.pause_reason && STOP_RULE_REASONS.has(c.pause_reason)
                          ? "bg-error"
                          : "bg-accent",
                      )}
                      style={{ width: `${pct}%` }}
                    />
                  </div>
                </button>
              );
            })
          )}
        </div>
      </div>

      {/* Right detail / approval column */}
      <div className="flex min-w-0 flex-1 flex-col overflow-hidden bg-base">
        {error && (
          <div className="flex items-center gap-2 border-b border-error/30 bg-error/10 px-4 py-2 text-xs text-error">
            <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
            <span className="flex-1">{error}</span>
            <button
              type="button"
              onClick={() => setError(null)}
              className="text-[11px] underline"
            >
              Dismiss
            </button>
          </div>
        )}

        {!selectedId || !detail || !summary ? (
          <div className="flex flex-1 flex-col items-center justify-center p-8 text-center text-content-muted">
            <Megaphone className="mb-2 h-8 w-8 text-content-faint" />
            <p className="text-sm font-medium text-content">
              {loadingDetail ? "Loading campaign…" : "Select a campaign"}
            </p>
            <p className="mt-1 max-w-sm text-xs">
              Review rendered samples, inspect recipient statuses and replies, and approve
              outbound sequences here.
            </p>
          </div>
        ) : editing !== null ? (
          <EmailEditor
            key={`${summary.id}:${editing}`}
            campaignId={summary.id}
            recipientId={editing}
            onClose={() => setEditing(null)}
            onSaved={() => {
              void loadList();
              // A save can finish after another campaign was opened.
              if (selected.current !== summary.id) return;
              void loadDetail(summary.id);
              if (reviewing) void loadPreview(summary.id);
            }}
          />
        ) : reviewing ? (
          /* ── Inline Approval Screen Takeover ── */
          <div className="flex flex-1 flex-col overflow-hidden">
            <div className="flex items-center justify-between border-b border-border-subtle px-5 py-3">
              <div className="flex items-center gap-3">
                <button
                  type="button"
                  onClick={() => {
                    setReviewing(false);
                    setApproveArmed(false);
                  }}
                  className="inline-flex shrink-0 items-center gap-1 whitespace-nowrap rounded-md px-2 py-1 text-xs text-content-secondary hover:bg-surface hover:text-content"
                >
                  <ArrowLeft className="h-3.5 w-3.5" />
                  Back to campaign
                </button>
                <div>
                  <h2 className="text-sm font-semibold text-content">
                    {plan
                      ? `Review new wording: ${summary.name}`
                      : preview?.reapproval_kind === "delta"
                        ? `Delta review: ${summary.name}`
                        : `Review & approve: ${summary.name}`}
                  </h2>
                  <p className="text-[11px] text-content-secondary">
                    Sending from <span className="font-mono">{summary.sender_email}</span>
                  </p>
                </div>
              </div>
              <button
                type="button"
                onClick={() => void loadPreview(summary.id)}
                className="inline-flex shrink-0 items-center gap-1 whitespace-nowrap rounded-md px-2 py-1 text-xs text-content-secondary hover:bg-surface hover:text-content"
              >
                <RefreshCw className="h-3 w-3" />
                Refresh preview
              </button>
            </div>

            {loadingPreview ? (
              <div className="p-6 text-xs text-content-muted">Rendering preview samples…</div>
            ) : !preview ? (
              <div className="p-6 text-xs text-content-muted">
                This review couldn’t load. Use Refresh preview to try again.
              </div>
            ) : (
              <div className="flex-1 overflow-y-auto px-5 py-4 space-y-5">
                {/* Blockers */}
                <Forecast data={preview.forecast} />
                {preview.blockers.length > 0 && (
                  <div className="rounded-lg border border-error/40 bg-error/10 p-3.5 space-y-2">
                    <div className="flex items-center gap-2 text-xs font-semibold text-error">
                      <ShieldAlert className="h-4 w-4 shrink-0" />
                      <span>Cannot approve yet</span>
                    </div>
                    <ul className="list-disc pl-5 space-y-1 text-xs text-content">
                      {preview.blockers.map((b, i) => (
                        <li key={i}>{b}</li>
                      ))}
                    </ul>
                    {!host.remote && (
                      <button
                        type="button"
                        onClick={openSettingsCampaigns}
                        className="rounded-md bg-elevated px-2.5 py-1 text-xs font-medium text-content hover:bg-surface"
                      >
                        Open Settings → Campaigns
                      </button>
                    )}
                  </div>
                )}

                <EmailCheck
                  key={preview.campaign_id}
                  check={preview.email_check}
                  campaignId={preview.campaign_id}
                  onChanged={setDetail}
                  onError={setError}
                  onEdit={plan ? undefined : setEditing}
                />

                {plan && (
                  <div className="rounded-lg border border-accent/40 bg-accent/10 p-3 text-xs text-content">
                    <strong className="text-accent">New wording:</strong>{" "}
                    approving sends this to {plan.assignments.length}{" "}
                    {plan.assignments.length === 1 ? "person" : "people"} not emailed yet, in place
                    of the campaign’s earlier text.
                    {plan.continuing > 0 &&
                      ` ${plan.continuing} already emailed stay${plan.continuing === 1 ? "s" : ""} on the earlier text.`}
                  </div>
                )}

                {/* Delta banner */}
                {!plan && preview.reapproval_kind === "delta" && (
                  <div className="rounded-lg border border-warning/40 bg-warning/10 p-3 text-xs text-content">
                    <strong className="text-warning">Delta approval:</strong>{" "}
                    {preview.delta_new_count} new recipient
                    {preview.delta_new_count === 1 ? "" : "s"} added alongside{" "}
                    {preview.previously_approved_count} previously approved. Samples below
                    show the new rows first.
                  </div>
                )}

                {/* Rendered samples (opaque bg-base-solid email preview card) */}
                <section className="space-y-2.5">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <h3 className="text-xs font-semibold uppercase tracking-wider text-content-muted">
                      Rendered samples ({preview.samples.length})
                    </h3>
                    <div className="flex flex-wrap items-center gap-2">
                      {/* Recipient sample picker */}
                      <div className="flex rounded-md bg-surface p-0.5">
                        {preview.samples.map((s, idx) => (
                          <button
                            key={s.email}
                            type="button"
                            onClick={() => setSampleIdx(idx)}
                            className={cn(
                              "rounded px-2 py-0.5 text-[11px] font-medium transition-colors",
                              sampleIdx === idx
                                ? "bg-elevated text-content shadow-macos"
                                : "text-content-secondary hover:text-content",
                            )}
                          >
                            {s.label}
                          </button>
                        ))}
                      </div>
                      {/* Step picker */}
                      {preview.steps.length > 1 && (
                        <div className="flex rounded-md bg-surface p-0.5">
                          {preview.steps.map((st, idx) => (
                            <button
                              key={st.step_order}
                              type="button"
                              onClick={() => setStepIdx(idx)}
                              className={cn(
                                "rounded px-2 py-0.5 text-[11px] font-medium transition-colors",
                                stepIdx === idx
                                  ? "bg-elevated text-content shadow-macos"
                                  : "text-content-secondary hover:text-content",
                              )}
                            >
                              Step {st.step_order}
                            </button>
                          ))}
                        </div>
                      )}
                    </div>
                  </div>

                  {(() => {
                    const sample = preview.samples[sampleIdx] ?? preview.samples[0];
                    const rendered = sample?.steps[stepIdx] ?? sample?.steps[0];
                    if (!sample || !rendered) {
                      return (
                        <div className="rounded-lg border border-border bg-base-solid p-4 text-xs text-content-muted">
                          No eligible recipients available to preview.
                        </div>
                      );
                    }
                    return (
                      <div className="rounded-lg border border-border bg-base-solid shadow-sm overflow-hidden">
                        <div className="space-y-1 border-b border-border-subtle px-4 py-3 text-xs">
                          <div className="flex gap-2">
                            <span className="w-28 shrink-0 whitespace-nowrap text-content-muted">From</span>
                            <span className="font-mono text-content">
                              {preview.sender_display_name
                                ? `${preview.sender_display_name} <${preview.sender_email}>`
                                : preview.sender_email}
                            </span>
                          </div>
                          <div className="flex gap-2">
                            <span className="w-28 shrink-0 whitespace-nowrap text-content-muted">To</span>
                            <span className="font-mono text-content">{sample.email}</span>
                            {sample.is_delta_new && (
                              <span className="rounded bg-warning/20 px-1.5 text-[10px] font-medium text-warning">
                                New
                              </span>
                            )}
                          </div>
                          <div className="flex gap-2">
                            <span className="w-28 shrink-0 whitespace-nowrap text-content-muted">Subject</span>
                            <span className="font-medium text-content">{rendered.subject}</span>
                          </div>
                          <div className="flex gap-2">
                            <span className="w-28 shrink-0 whitespace-nowrap text-content-muted">
                              List-Unsubscribe
                            </span>
                            <span className="truncate font-mono text-[11px] text-content-secondary">
                              {rendered.list_unsubscribe}
                            </span>
                          </div>
                          {rendered.threaded_reply && (
                            <div className="flex gap-2">
                              <span className="w-28 shrink-0 whitespace-nowrap text-content-muted">Threading</span>
                              <span className="text-[11px] text-content-secondary">
                                Replies in step 1 thread (+{rendered.delay_days}d after previous step)
                              </span>
                            </div>
                          )}
                        </div>
                        <pre className="whitespace-pre-wrap break-words px-4 py-3.5 font-sans text-xs leading-relaxed text-content">
                          {rendered.body_plain}
                        </pre>
                      </div>
                    );
                  })()}
                </section>

                {plan && <PlannedWording plan={plan} />}

                {/* Raw step templates: the text a plan replaces, so not shown with one */}
                {!plan && <section className="space-y-2">
                  <h3 className="text-xs font-semibold uppercase tracking-wider text-content-muted">
                    Raw step templates ({preview.steps.length})
                  </h3>
                  <div className="space-y-2">
                    {preview.steps.map((st) => (
                      <div
                        key={st.step_order}
                        className="rounded-lg border border-border-subtle bg-surface/60 px-3.5 py-2.5 text-xs"
                      >
                        <div className="flex items-center justify-between text-[11px] text-content-muted">
                          <span className="font-semibold text-content">
                            Step {st.step_order}
                          </span>
                          <span>
                            {st.step_order === 1
                              ? "Day 0 (initial)"
                              : `+${st.delay_days} day${st.delay_days === 1 ? "" : "s"} after step ${st.step_order - 1}`}
                          </span>
                        </div>
                        <div className="mt-1 font-medium text-content">
                          {st.subject_template ?? "(Re: step 1 subject — same thread)"}
                        </div>
                        <pre className="mt-1.5 whitespace-pre-wrap break-words font-mono text-[11px] text-content-secondary">
                          {st.body_template}
                        </pre>
                      </div>
                    ))}
                  </div>
                </section>}

                {/* Recipient counts & exclusions */}
                <section className="space-y-2">
                  <h3 className="text-xs font-semibold uppercase tracking-wider text-content-muted">
                    Recipients & exclusions
                  </h3>
                  <div className="rounded-lg border border-border-subtle bg-surface/60 p-3 text-xs space-y-2">
                    <div className="flex flex-wrap gap-4 tabular-nums">
                      <span>
                        <strong className="text-content">{preview.eligible_count}</strong>{" "}
                        <span className="text-content-secondary">eligible to send</span>
                      </span>
                      <span>
                        <strong className="text-content">{preview.excluded_total}</strong>{" "}
                        <span className="text-content-secondary">excluded</span>
                      </span>
                    </div>
                    {preview.exclusions.length > 0 && (
                      <div className="divide-y divide-border-subtle rounded-md border border-border-subtle bg-base">
                        {preview.exclusions.map((g) => {
                          const open = expandedExclusion === g.reason;
                          return (
                            <div key={g.reason}>
                              <button
                                type="button"
                                onClick={() =>
                                  setExpandedExclusion(open ? null : g.reason)
                                }
                                className="flex w-full items-center justify-between px-3 py-1.5 text-left text-xs hover:bg-surface/60"
                              >
                                <span className="flex items-center gap-1.5 font-medium text-content">
                                  {open ? (
                                    <ChevronDown className="h-3.5 w-3.5 text-content-muted" />
                                  ) : (
                                    <ChevronRight className="h-3.5 w-3.5 text-content-muted" />
                                  )}
                                  {g.reason}
                                </span>
                                <span className="tabular-nums text-content-muted">
                                  {g.count}
                                </span>
                              </button>
                              {open && (
                                <div className="border-t border-border-subtle px-3 py-2 font-mono text-[11px] text-content-secondary space-y-0.5">
                                  {g.emails.map((email) => (
                                    <div key={email}>{email}</div>
                                  ))}
                                </div>
                              )}
                            </div>
                          );
                        })}
                      </div>
                    )}
                  </div>
                </section>

                {/* Limits, expiry & cryptographic fingerprints */}
                <section className="grid grid-cols-2 gap-3 text-xs">
                  <div className="rounded-lg border border-border-subtle bg-surface/60 p-3 space-y-1">
                    <div className="text-[11px] font-semibold uppercase tracking-wider text-content-muted">
                      Limits & window
                    </div>
                    <div className="text-content">
                      Daily cap: <strong className="tabular-nums">{preview.daily_cap}</strong>/day
                      (account used {preview.sends_today_account} today)
                    </div>
                    <div className="text-content-secondary">
                      Gap: {preview.min_gap_seconds}–{preview.max_gap_seconds}s jittered
                    </div>
                    <div className="text-content-secondary">
                      Window: {preview.window_days} {preview.window_start_hour}:00–
                      {preview.window_end_hour}:00 local
                    </div>
                    <div className="text-content">
                      Starts:{" "}
                      <strong>
                        {preview.start_date
                          ? `${formatStartDate(preview.start_date)}, ${preview.window_start_hour}:00`
                          : "as soon as you approve"}
                      </strong>
                    </div>
                    <div className="text-content-secondary">
                      Approval expires: {formatDateTime(preview.estimated_expiry)} (
                      {preview.approval_ttl_days}d{preview.start_date ? " from the start date" : ""})
                    </div>
                  </div>

                  <div className="rounded-lg border border-border-subtle bg-surface/60 p-3 space-y-1.5">
                    <div className="text-[11px] font-semibold uppercase tracking-wider text-content-muted">
                      Approval binding (SHA-256)
                    </div>
                    <div className="flex items-center justify-between gap-2 font-mono text-[11px]">
                      <span className="text-content-secondary">
                        steps <strong className="text-content">{shortHash(preview.steps_sha256)}</strong>
                      </span>
                      <button
                        type="button"
                        onClick={() => void handleCopyHash("steps", preview.steps_sha256)}
                        className="inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[10px] text-content-secondary hover:bg-surface hover:text-content"
                      >
                        {copiedHash === "steps" ? (
                          <Check className="h-3 w-3 text-success" />
                        ) : (
                          <Copy className="h-3 w-3" />
                        )}
                        Copy
                      </button>
                    </div>
                    <div className="flex items-center justify-between gap-2 font-mono text-[11px]">
                      <span className="text-content-secondary">
                        list <strong className="text-content">{shortHash(preview.list_sha256)}</strong>
                      </span>
                      <button
                        type="button"
                        onClick={() => void handleCopyHash("list", preview.list_sha256)}
                        className="inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[10px] text-content-secondary hover:bg-surface hover:text-content"
                      >
                        {copiedHash === "list" ? (
                          <Check className="h-3 w-3 text-success" />
                        ) : (
                          <Copy className="h-3 w-3" />
                        )}
                        Copy
                      </button>
                    </div>
                    <p className="text-[10px] leading-snug text-content-faint">
                      Re-checked before every send. Any edit pauses the campaign until
                      re-approved.
                    </p>
                  </div>
                </section>
              </div>
            )}

            {/* Approval footer CTA */}
            {preview && (
              <div className="flex items-center justify-between border-t border-border-subtle bg-surface/50 px-5 py-3">
                <div className="text-xs text-content-secondary">
                  {preview.blockers.length > 0
                    ? "Resolve the blockers above to enable approval."
                    : approveArmed
                      ? "Click again within 4 seconds to commit this approval."
                      : `One recipient per message · no Cc/Bcc · no attachments · stops on reply.`}
                </div>
                <div className="flex items-center gap-2">
                  {approveArmed && (
                    <button
                      type="button"
                      onClick={() => setApproveArmed(false)}
                      className="rounded-md px-3 py-1.5 text-xs text-content-secondary hover:bg-surface"
                    >
                      Cancel
                    </button>
                  )}
                  <button
                    type="button"
                    disabled={preview.blockers.length > 0 || actionBusy === "approve"}
                    onClick={() => void handleApproveClick()}
                    className={cn(
                      "inline-flex items-center gap-1.5 rounded-md px-3.5 py-1.5 text-xs font-semibold transition-colors disabled:opacity-40",
                      approveArmed
                        ? "bg-warning text-black hover:opacity-95"
                        : "bg-accent text-white hover:opacity-95",
                    )}
                  >
                    <CheckCircle2 className="h-3.5 w-3.5" />
                    {actionBusy === "approve"
                      ? "Approving…"
                      : approveArmed
                        ? `Confirm: approve for ${
                            preview.reapproval_kind === "delta"
                              ? preview.delta_new_count
                              : preview.eligible_count
                          } recipient${
                            (preview.reapproval_kind === "delta"
                              ? preview.delta_new_count
                              : preview.eligible_count) === 1
                              ? ""
                              : "s"
                          }`
                        : plan
                          ? "Approve new wording"
                          : preview.reapproval_kind === "delta"
                            ? "Approve new recipients"
                            : "Approve and start"}
                  </button>
                </div>
              </div>
            )}
          </div>
        ) : (
          /* ── Standard Campaign Detail View ── */
          <div className="flex flex-1 flex-col overflow-hidden">
            {/* Header */}
            <div className="flex flex-wrap items-center justify-between gap-3 border-b border-border-subtle px-5 py-3.5">
              <div className="min-w-0">
                <div className="flex items-center gap-2">
                  <h2 className="truncate text-base font-semibold text-content">
                    {summary.name}
                  </h2>
                  <span
                    className={cn(
                      "shrink-0 rounded-full px-2 py-0.5 text-[11px] font-medium",
                      statusPill(summary).cls,
                    )}
                  >
                    {statusPill(summary).label}
                  </span>
                </div>
                <div className="mt-0.5 flex flex-wrap items-center gap-2 text-xs text-content-secondary">
                  <span className="font-mono">{summary.sender_email}</span>
                  <span>·</span>
                  <span>
                    {summary.step_count} step{summary.step_count === 1 ? "" : "s"}
                  </span>
                  <span>·</span>
                  <span className="font-mono text-[11px] text-content-muted">
                    steps {shortHash(detail.steps_sha256)} · list {shortHash(detail.list_sha256)}
                  </span>
                </div>
              </div>

              {/* Action buttons */}
              <div className="flex items-center gap-2">
                {needsApprovalAction && summary.status !== "stopped" && summary.status !== "completed" && (
                  <button
                    type="button"
                    onClick={handleOpenReview}
                    className="inline-flex items-center gap-1.5 rounded-md bg-accent px-3 py-1.5 text-xs font-semibold text-white hover:opacity-95"
                  >
                    <CheckCircle2 className="h-3.5 w-3.5" />
                    {summary.reapproval_kind === "delta"
                      ? `Review ${summary.counts.delta_new_recipients} new`
                      : "Review & approve"}
                  </button>
                )}

                {canPause && (
                  <button
                    type="button"
                    disabled={actionBusy === "pause"}
                    onClick={() => void handlePause()}
                    className="inline-flex items-center gap-1.5 rounded-md bg-elevated px-3 py-1.5 text-xs font-medium text-content hover:bg-surface disabled:opacity-40"
                  >
                    <Pause className="h-3.5 w-3.5" />
                    Pause
                  </button>
                )}

                {summary.status === "paused" && (
                  <button
                    type="button"
                    disabled={!canResumeDirectly || actionBusy === "resume"}
                    title={
                      !canResumeDirectly
                        ? "Re-review and approve required before resuming"
                        : "Resume sending with verified fingerprints"
                    }
                    onClick={() => void handleResume()}
                    className="inline-flex items-center gap-1.5 rounded-md bg-elevated px-3 py-1.5 text-xs font-medium text-content hover:bg-surface disabled:opacity-40"
                  >
                    <Play className="h-3.5 w-3.5" />
                    Resume
                  </button>
                )}

                {canStop &&
                  (!confirmStop ? (
                    <button
                      type="button"
                      onClick={() => {
                        setConfirmDelete(false);
                        setConfirmStop(true);
                      }}
                      className="inline-flex items-center gap-1.5 rounded-md px-2.5 py-1.5 text-xs font-medium text-error hover:bg-error/10"
                    >
                      <Square className="h-3 w-3" />
                      Stop
                    </button>
                  ) : (
                    <div className="flex items-center gap-1 rounded-md border border-error/40 bg-error/10 px-2 py-1">
                      <span className="text-[11px] text-error">Stop permanently?</span>
                      <button
                        type="button"
                        disabled={actionBusy === "stop"}
                        onClick={() => void handleStop()}
                        className="rounded bg-error px-2 py-0.5 text-[11px] font-medium text-white"
                      >
                        Confirm
                      </button>
                      <button
                        type="button"
                        onClick={() => setConfirmStop(false)}
                        className="rounded px-1.5 py-0.5 text-[11px] text-content-secondary hover:bg-surface"
                      >
                        Cancel
                      </button>
                    </div>
                  ))}

                {canDelete && !confirmDelete && (
                  <button
                    type="button"
                    onClick={() => {
                      setConfirmStop(false);
                      setConfirmDelete(true);
                    }}
                    title="Delete this never-sent campaign"
                    className="inline-flex items-center gap-1.5 rounded-md px-2.5 py-1.5 text-xs font-medium text-error hover:bg-error/10"
                  >
                    <Trash2 className="h-3 w-3" />
                    Delete
                  </button>
                )}
              </div>
            </div>

            {canDelete && confirmDelete && (
              <div
                role="alertdialog"
                aria-label="Delete campaign"
                className="flex items-center gap-3 border-b border-error/30 bg-error/10 px-5 py-2.5 text-xs"
              >
                <Trash2 className="h-3.5 w-3.5 shrink-0 text-error" />
                <span className="flex-1 text-content">
                  Delete this campaign? It never sent anything, so nothing is lost but the draft.
                </span>
                <button
                  type="button"
                  disabled={actionBusy === "delete"}
                  onClick={() => void handleDelete()}
                  className="rounded bg-error px-2.5 py-1 text-[11px] font-semibold text-white disabled:opacity-50"
                >
                  Delete campaign
                </button>
                <button
                  type="button"
                  onClick={() => setConfirmDelete(false)}
                  className="rounded px-2 py-1 text-[11px] text-content-secondary hover:bg-surface"
                >
                  Cancel
                </button>
              </div>
            )}

            {/* Reapproval / Stop-rule banners */}
            {(summary.needs_reapproval ||
              (summary.status === "paused" && summary.pause_reason)) && (
              <div
                className={cn(
                  "flex items-center justify-between gap-3 border-b px-5 py-2.5 text-xs",
                  summary.pause_reason && STOP_RULE_REASONS.has(summary.pause_reason)
                    ? "border-error/30 bg-error/10 text-error"
                    : "border-warning/30 bg-warning/10 text-warning",
                )}
              >
                <div className="flex items-center gap-2">
                  <AlertTriangle className="h-4 w-4 shrink-0" />
                  <span>
                    {summary.needs_reapproval && summary.reapproval_kind === "delta"
                      ? `${summary.counts.delta_new_recipients} new recipient(s) added — review and approve the delta before sending resumes.`
                      : summary.needs_reapproval
                        ? "Campaign changed after approval — review and re-approve before sending resumes."
                        : formatPauseReason(summary.pause_reason)}
                  </span>
                </div>
                {needsApprovalAction && (
                  <button
                    type="button"
                    onClick={handleOpenReview}
                    className="shrink-0 rounded-md bg-base-solid px-2.5 py-1 text-[11px] font-semibold text-content shadow-sm hover:opacity-90"
                  >
                    Review changes
                  </button>
                )}
              </div>
            )}

            {/* 6-cell metrics bar + schedule sub-line */}
            <div className="border-b border-border-subtle px-5 py-3 space-y-2">
              <div className="grid grid-cols-6 gap-2">
                {[
                  { label: "Sent", value: summary.counts.sends_sent },
                  {
                    label: "Remaining",
                    value: summary.counts.pending + summary.counts.active,
                  },
                  { label: "Replied", value: summary.counts.replied, accent: true },
                  { label: "Bounced", value: summary.counts.bounced, warn: summary.counts.bounced > 0 },
                  {
                    label: "Unsubscribed",
                    value: summary.counts.unsubscribed,
                    warn: summary.counts.unsubscribed > 0,
                  },
                  {
                    label: "Today (acct)",
                    value: `${summary.counts.sends_today_account}/${summary.daily_cap}`,
                  },
                ].map((m) => (
                  <div
                    key={m.label}
                    className="rounded-lg border border-border-subtle bg-surface/50 px-2.5 py-2"
                  >
                    <div className="text-[10px] uppercase tracking-wider text-content-muted">
                      {m.label}
                    </div>
                    <div
                      className={cn(
                        "mt-0.5 text-sm font-semibold tabular-nums",
                        m.accent
                          ? "text-accent"
                          : m.warn
                            ? "text-error"
                            : "text-content",
                      )}
                    >
                      {m.value}
                    </div>
                  </div>
                ))}
              </div>
              <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-[11px] text-content-secondary">
                <span className="inline-flex items-center gap-1">
                  <Clock className="h-3 w-3 text-content-muted" />
                  Window: {summary.window_days} {summary.window_start_hour}:00–
                  {summary.window_end_hour}:00
                </span>
                <span>
                  Gap: {summary.min_gap_seconds}–{summary.max_gap_seconds}s
                </span>
                {summary.latest_approval && (
                  <span>
                    Approved ({summary.latest_approval.approver_surface}) · expires{" "}
                    {formatDateTime(summary.latest_approval.expires_at)}
                  </span>
                )}
                {summary.next_send_at && (
                  <span>Next window: {formatDateTime(detail.performance?.forecast.next ?? summary.next_send_at)}</span>
                )}
              </div>
              <Forecast data={detail.performance?.forecast} />
              <SuggestedEdits edits={detail.edits} onOpen={setEditing} />
              <EmailCheck
                key={summary.id}
                check={detail.email_check}
                campaignId={summary.id}
                onChanged={setDetail}
                onError={setError}
                onEdit={setEditing}
              />
              <StartDateControl
                key={`${summary.id}:${summary.start_date ?? ""}`}
                summary={summary}
                busy={actionBusy === "start-date"}
                onSave={(d) => void handleSetStartDate(d)}
              />
              {summary.status !== "completed" && summary.status !== "stopped" && (
                <MailingAddressSwitch
                  shown={summary.show_postal_address !== false}
                  busy={actionBusy === "mailing-address"}
                  onChange={(show) => void handleShowAddress(show)}
                />
              )}
            </div>

            {/* Segmented tabs */}
            <div className="flex items-center justify-between border-b border-border-subtle px-5 py-2">
              <div className="flex gap-1 rounded-lg bg-surface p-0.5">
                {(
                  [
                    ["steps", `Steps (${detail.steps.length})`, Send],
                    ["recipients", `Recipients (${detail.recipients.length})`, Users],
                    ["results", "Results", ChartNoAxesColumn],
                    ["activity", `Activity (${detail.events.length})`, Mail],
                  ] as [DetailTab, string, typeof Send][]
                ).map(([key, label, Icon]) => (
                  <button
                    key={key}
                    type="button"
                    onClick={() => setTab(key)}
                    className={cn(
                      "inline-flex items-center gap-1.5 rounded-md px-3 py-1 text-xs font-medium transition-colors",
                      tab === key
                        ? "bg-elevated text-content shadow-macos"
                        : "text-content-secondary hover:text-content",
                    )}
                  >
                    <Icon className="h-3.5 w-3.5" />
                    {label}
                  </button>
                ))}
              </div>
              {summary.status !== "draft" && (
                <button
                  type="button"
                  onClick={handleOpenReview}
                  className="text-xs text-accent hover:underline"
                >
                  Preview rendered samples
                </button>
              )}
            </div>

            {/* Tab content */}
            <div className="flex-1 overflow-y-auto px-5 py-4">
              {tab === "results" && <Results key={summary.id} detail={detail} readOnly={host.remote} reload={() => {void loadList(); void loadDetail(summary.id)}} />}
              {tab === "steps" && (
                <div className="space-y-3">
                  {detail.steps.map((st) => (
                    <div
                      key={st.step_order}
                      className="rounded-lg border border-border-subtle bg-surface/60 p-4 space-y-2"
                    >
                      <div className="flex items-center justify-between">
                        <span className="text-xs font-semibold text-content">
                          Step {st.step_order}
                        </span>
                        <span className="rounded-full bg-elevated px-2 py-0.5 text-[11px] text-content-secondary">
                          {st.step_order === 1
                            ? "Initial send (Day 0)"
                            : st.delay_seconds_override
                              ? `+${st.delay_seconds_override}s (test override)`
                              : `+${st.delay_days} day${st.delay_days === 1 ? "" : "s"} after step ${st.step_order - 1}`}
                        </span>
                      </div>
                      <div className="text-xs">
                        <span className="text-content-muted">Subject: </span>
                        <span className="font-medium text-content">
                          {st.subject_template ?? "(Re: step 1 subject — threaded reply)"}
                        </span>
                      </div>
                      <pre className="whitespace-pre-wrap break-words rounded-md bg-base px-3 py-2.5 font-sans text-xs leading-relaxed text-content">
                        {st.body_template}
                      </pre>
                    </div>
                  ))}
                  {summary.slots.length > 0 && (
                    <div className="text-[11px] text-content-muted">
                      Declared slots:{" "}
                      {summary.slots.map((slot) => (
                        <code
                          key={slot}
                          className="mr-1.5 rounded bg-surface px-1.5 py-0.5 font-mono text-content-secondary"
                        >
                          {`{{${slot}}}`}
                        </code>
                      ))}
                    </div>
                  )}
                </div>
              )}

              {tab === "recipients" && (
                <div className="space-y-3">
                  <div className="flex flex-wrap items-center gap-2">
                    <input
                      type="text"
                      value={recipientQuery}
                      onChange={(e) => setRecipientQuery(e.target.value)}
                      placeholder="Filter recipients by email or reason…"
                      className="min-w-[200px] flex-1 rounded-md border border-border bg-input px-2.5 py-1 text-xs text-content placeholder:text-content-faint outline-none focus:border-accent"
                    />
                    <select
                      value={recipientStatusFilter}
                      onChange={(e) => setRecipientStatusFilter(e.target.value)}
                      aria-label="Filter recipient status"
                      className="rounded-md border border-border bg-input px-2 py-1 text-xs text-content outline-none focus:border-accent"
                    >
                      <option value="all">All statuses</option>
                      <option value="pending">Pending</option>
                      <option value="active">Active</option>
                      <option value="replied">Replied</option>
                      <option value="done">Done</option>
                      <option value="bounced">Bounced</option>
                      <option value="unsubscribed">Unsubscribed</option>
                      <option value="excluded">Excluded</option>
                    </select>
                  </div>

                  <div className="overflow-hidden rounded-lg border border-border-subtle">
                    <table className="w-full text-left text-xs">
                      <thead className="border-b border-border-subtle bg-surface/70 text-[11px] text-content-muted">
                        <tr>
                          <th className="px-3 py-2 font-medium">Recipient</th>
                          <th className="px-3 py-2 font-medium">Status</th>
                          <th className="px-3 py-2 font-medium">Progress / Detail</th>
                          <th className="px-3 py-2 text-right font-medium">Actions</th>
                        </tr>
                      </thead>
                      <tbody className="divide-y divide-border-subtle">
                        {filteredRecipients.length === 0 ? (
                          <tr>
                            <td
                              colSpan={4}
                              className="px-3 py-6 text-center text-content-muted"
                            >
                              No recipients match.
                            </td>
                          </tr>
                        ) : (
                          filteredRecipients.map((r) => (
                            <tr key={r.id} className="hover:bg-surface/40">
                              <td className="px-3 py-2 font-mono text-[11px] text-content">
                                {r.email}
                              </td>
                              <td className="px-3 py-2">
                                <span
                                  className={cn(
                                    "rounded-full px-2 py-0.5 text-[10px] font-medium",
                                    recipientStatusClass(r.status),
                                  )}
                                >
                                  {r.status}
                                </span>
                              </td>
                              <td className="px-3 py-2 text-[11px] text-content-secondary">
                                {r.exclude_reason
                                  ? `Excluded: ${r.exclude_reason}`
                                  : (r.steps_sent ?? r.current_step ?? 0) > 0
                                    ? `Step ${r.steps_sent ?? r.current_step} of ${summary.step_count}`
                                    : "Not sent yet"}
                                <Outcome detail={detail} recipient={r} readOnly={host.remote} reload={() => void loadDetail(summary.id)} />
                              </td>
                              <td className="px-3 py-2 text-right">
                                <div className="inline-flex items-center gap-1.5">
                                  {r.status === "pending" && canStop && (
                                    <button
                                      type="button"
                                      onClick={() => setEditing(r.id)}
                                      aria-label={`Edit the email to ${r.email}`}
                                      className="rounded px-2 py-0.5 text-[11px] font-medium text-accent hover:bg-accent/10"
                                    >
                                      Edit
                                    </button>
                                  )}
                                  {/* A reply's place in the mailbox is this-Mac-only, like recipient edits */}
                                  {!host.remote && r.reply_account_id &&
                                    r.reply_folder_name &&
                                    r.reply_message_uid && (
                                      <button
                                        type="button"
                                        onClick={() => handleOpenReplyThread(r)}
                                        className="inline-flex items-center gap-1 rounded px-2 py-0.5 text-[11px] font-medium text-accent hover:bg-accent/10"
                                      >
                                        <ExternalLink className="h-3 w-3" />
                                        Open thread
                                      </button>
                                    )}
                                  {!host.remote && (r.status === "pending" || r.status === "active") && (
                                    <button
                                      type="button"
                                      onClick={() => void handleRemoveRecipient(r.email)}
                                      title="Remove recipient from future sends"
                                      aria-label={`Remove ${r.email}`}
                                      className="rounded p-1 text-content-muted hover:bg-surface hover:text-error"
                                    >
                                      <Trash2 className="h-3 w-3" />
                                    </button>
                                  )}
                                </div>
                              </td>
                            </tr>
                          ))
                        )}
                      </tbody>
                    </table>
                  </div>
                </div>
              )}

              {tab === "activity" && (
                <div className="divide-y divide-border-subtle rounded-lg border border-border-subtle bg-surface/40">
                  {detail.events.length === 0 ? (
                    <div className="px-4 py-6 text-center text-xs text-content-muted">
                      No events recorded yet.
                    </div>
                  ) : (
                    detail.events.map((ev) => (
                      <div
                        key={ev.id}
                        className="flex items-start justify-between gap-4 px-3.5 py-2.5 text-xs"
                      >
                        <div className="min-w-0">
                          <div className="flex items-center gap-2">
                            <span className="font-mono text-[11px] font-medium text-content">
                              {ev.event_type}
                            </span>
                            <span className="rounded bg-elevated px-1.5 py-0.5 text-[10px] text-content-secondary">
                              {ev.actor}
                            </span>
                          </div>
                          {Object.keys(ev.detail || {}).length > 0 && (
                            <p className="mt-0.5 truncate font-mono text-[11px] text-content-secondary">
                              {JSON.stringify(ev.detail)}
                            </p>
                          )}
                        </div>
                        <span className="shrink-0 tabular-nums text-[11px] text-content-muted">
                          {formatDateTime(ev.created_at)}
                        </span>
                      </div>
                    ))
                  )}
                </div>
              )}
            </div>
          </div>
        )}
      </div>
    </div>
  );
}

/** Whether this campaign's emails print the postal address. People only: agents
 * have no way to change it. */
function MailingAddressSwitch({
  shown,
  busy,
  onChange,
}: {
  shown: boolean;
  busy: boolean;
  onChange: (show: boolean) => void;
}) {
  return (
    <div className="mt-2 flex flex-wrap items-center gap-2 text-[11px] text-content-secondary">
      <MapPin className="h-3 w-3 text-content-muted" />
      <span id="mailing-address-label">Show mailing address</span>
      <button
        type="button"
        role="switch"
        aria-checked={shown}
        aria-labelledby="mailing-address-label"
        aria-describedby="mailing-address-hint"
        disabled={busy}
        onClick={() => onChange(!shown)}
        className={cn(
          "flex h-4 w-7 shrink-0 items-center rounded-full border p-px transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent disabled:opacity-50",
          shown ? "border-accent bg-accent" : "border-border bg-elevated",
        )}
      >
        <span
          className={cn(
            "h-3 w-3 rounded-full bg-white shadow transition-transform",
            shown ? "translate-x-3" : "translate-x-0",
          )}
        />
      </button>
      <span id="mailing-address-hint" className="text-content-muted">
        {shown
          ? "Printed under the “no thanks” line."
          : "Hidden in this campaign’s emails. Your saved address isn’t deleted."}{" "}
        US law requires a mailing address in sales emails.
      </span>
    </div>
  );
}

/** Start date row in a campaign's header: what it is, and a native date field
 * to set, move or clear it until the first send. A person may bring it earlier
 * or clear it here; agents may only push it later (enforced in Rust). */
function StartDateControl({
  summary,
  busy,
  onSave,
}: {
  summary: CampaignSummary;
  busy: boolean;
  onSave: (startDate: string | null) => void;
}) {
  const [value, setValue] = useState(summary.start_date ?? "");
  const editable = canEditStartDate(summary);
  if (!editable && !summary.start_date) return null;
  const lead = summary.start_date
    ? summary.scheduled
      ? `Starts ${formatStartDate(summary.start_date)}, when the ${summary.window_start_hour}:00 window opens`
      : editable
        ? `Planned start ${formatStartDate(summary.start_date)}`
        : `Started ${formatStartDate(summary.start_date)}`
    : "Sends as soon as it's approved";
  const dirty = value !== "" && value !== (summary.start_date ?? "");
  return (
    <div
      className="mt-2 flex flex-wrap items-center gap-2 text-[11px] text-content-secondary"
      data-testid="campaign-start-date"
    >
      <CalendarClock className="h-3 w-3 text-content-muted" />
      <span className={cn(summary.scheduled && "text-accent font-medium")}>{lead}</span>
      {editable && (
        <>
          <input
            type="date"
            aria-label="Start date"
            min={todayYmd()}
            value={value}
            disabled={busy}
            onChange={(e) => setValue(e.target.value)}
            className="rounded-md border border-border-subtle bg-surface px-1.5 py-0.5 text-[11px] text-content [color-scheme:light_dark]"
          />
          <button
            type="button"
            disabled={busy || !dirty}
            onClick={() => onSave(value)}
            className="rounded-md bg-accent px-2 py-0.5 text-[11px] font-semibold text-white disabled:opacity-40"
          >
            {summary.start_date ? "Move" : "Set"}
          </button>
          {summary.start_date && (
            <button
              type="button"
              disabled={busy}
              onClick={() => onSave(null)}
              className="rounded-md bg-elevated px-2 py-0.5 text-[11px] font-medium text-content-secondary hover:text-content disabled:opacity-40"
            >
              Clear
            </button>
          )}
          <span className="text-content-muted">Nothing sends before this day. Changing it never needs re-approval.</span>
        </>
      )}
    </div>
  );
}
