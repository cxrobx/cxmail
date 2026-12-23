import { captureReview } from "@/lib/threadReview";
import { useMailPreferences } from "@/stores/mailPreferences";
import { useVirtualRow } from "@/hooks/useVisibleRows";
import { useEffect, useState, useRef, useCallback, useMemo } from "react";
import { useMailStore } from "@/stores/mailStore";
import { useWindowStore } from "@/stores/windowStore";
import { useAccountStore } from "@/stores/accountStore";
import { api } from "@/lib/tauri";
import SenderAuthentication from "./SenderAuthentication";
import MessageBody from "./MessageBody";
import { buildReplyComposeProps } from "@/lib/replyCompose";
import AttachmentList from "./AttachmentList";
import ComposeModal from "./ComposeModal";
import type { ComposeMode } from "./ComposeModal";
import EmptyState from "@/components/shared/EmptyState";
import LoadingSpinner from "@/components/shared/LoadingSpinner";
import ThreadMessageCard from "./ThreadMessageCard";
import type { MessageDetail, MessageSummary, OutgoingEmail, SavedDraftRef } from "@/types/email";
import { Mail, Reply, ReplyAll, Forward, Clock, MailMinus, MailX, CheckSquare, Trash2, Archive } from "lucide-react";
import SnoozePopover from "./SnoozePopover";
import ReaderContext from "./ReaderContext";
import ReplySuggestionCard from "./ReplySuggestionCard";
import CalendarEventCard from "./CalendarEventCard";
import RecipientLines from "./RecipientLines";
import TrackingBadge from "./TrackingBadge";
import { useUnsubscribe } from "@/hooks/useUnsubscribe";
import { archiveMessage, deleteMessage } from "@/lib/messageActions";
import { isDraftFolder } from "@/lib/draftFolder";
import { openDraftForEdit } from "@/lib/draftCompose";
import { FOLDER_STARTED_OVER, messageKey } from "@/lib/folderRuns";

type BodyKey = string;
const BODY_CACHE_LIMIT = 30;

export default function ReadingPane() {
  const {
    selectedAccountId,
    selectedFolder,
    selectedMessageUid,
    selectedMessageAccountId,
    selectedMessageFolder,
    selectedMessageUids,
    isUnifiedInbox,
    selectedGroupId,
    messages,
    markMessageRead,
    setSelectedMessage,
    unsubscribedSenders,
    inlineComposeTarget,
    inlineComposeProps,
    setInlineCompose,
    clearInlineCompose,
    foldersByAccount,
  } = useMailStore();
  const openWindow = useWindowStore((s) => s.openWindow);
  const accounts = useAccountStore((s) => s.accounts);
  const { handleUnsubscribeResult, addToast } = useUnsubscribe();
  const [loaded, setLoaded] = useState<{key: BodyKey; value: MessageDetail} | null>(null);
  const [retry, setRetry] = useState(0);
  const [tools, setTools] = useState(false);
  const [isLoading, setIsLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // Send-as alias addresses for the receiving account, used (alongside the
  // account's own address) to keep the user out of a reply-all Cc.
  const [aliasEmails, setAliasEmails] = useState<string[]>([]);
  const [composeMode, setComposeMode] = useState<ComposeMode | null>(null);
  const [unsubscribing, setUnsubscribing] = useState(false);
  const markReadTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  // Thread stack state. `threadMembers` is null until getThread resolves;
  // single-message threads (thread_count === 0 OR getThread returned ≤ 1)
  // collapse back to today's single-message view via `effectiveMembers`
  // below. `bodyCache` is FIFO-evicted so a long session doesn't grow
  // unbounded.
  const [threadMembers, setThreadMembers] = useState<MessageSummary[] | null>(null);
  const [bodyCache, setBodyCache] = useState<Map<BodyKey, MessageDetail>>(new Map());
  const [expandedKeys, setExpandedKeys] = useState<Set<BodyKey>>(new Set());
  const [loadingKeys, setLoadingKeys] = useState<Set<BodyKey>>(new Set());
  const [errorKeys, setErrorKeys] = useState<Map<BodyKey, string>>(new Map());
  const getThreadDebounce = useRef<ReturnType<typeof setTimeout> | null>(null);

  // A selection that carries its own account_id wins, always. Every caller of
  // setSelectedMessage passes the account_id off the message row, and views
  // that are neither the unified inbox nor a group — Needs You, Snoozed — left
  // selectedAccountId pointing at whatever account was picked last, so the
  // reader fetched the right UID from the WRONG mailbox and reported
  // "Message UID N not found" on a message it had cached all along.
  const needsMessageLookup = isUnifiedInbox || selectedGroupId !== null;
  const resolvedAccountId =
    selectedMessageAccountId ?? (needsMessageLookup ? null : selectedAccountId);
  // A selection that carries its own folder (e.g. a search result, which can
  // live in Sent/Drafts/etc.) wins over the view-derived fallback. Without this
  // a non-INBOX search hit gets fetched from INBOX → "Message UID N not found".
  const resolvedFolder = selectedMessageFolder ?? (needsMessageLookup ? "INBOX" : selectedFolder);

  const key = resolvedAccountId && resolvedFolder && selectedMessageUid
    ? messageKey(resolvedAccountId, resolvedFolder, selectedMessageUid) : null;
  const detail = loaded && loaded.key === key ? loaded.value : null;
  const readerMode = useMailPreferences(s=>s.reader);
  useEffect(() => setTools(readerMode==="expanded"), [key,readerMode]);

  // The receiving account's own address — the primary self-filter for reply-all
  // Cc. May be undefined briefly before accounts load; guarded at use.
  const accountEmail = accounts.find((a) => a.id === resolvedAccountId)?.email;

  // Load the account's send-as aliases once per account (cheap local DB read).
  // These extend the self-filter so an alias the user sends-as also can't land
  // in their own reply-all Cc. On error/null → [] (account address still filters).
  useEffect(() => {
    if (!resolvedAccountId) {
      setAliasEmails([]);
      return;
    }
    let cancelled = false;
    api.identities
      .list(resolvedAccountId)
      .then((list) => {
        if (!cancelled) setAliasEmails((list ?? []).map((i) => i.email));
      })
      .catch(() => {
        if (!cancelled) setAliasEmails([]);
      });
    return () => {
      cancelled = true;
    };
  }, [resolvedAccountId]);

  // Reset thread-stack state on selection change so old members never
  // bleed into the next read.
  useEffect(() => {
    setThreadMembers(null);
    setExpandedKeys(new Set());
    setLoadingKeys(new Set());
    setErrorKeys(new Map());
  }, [resolvedAccountId, resolvedFolder, selectedMessageUid]);

  useEffect(() => {
    if (!resolvedAccountId || !resolvedFolder || !selectedMessageUid) {
      setLoaded(null);
      return;
    }

    let cancelled = false;
    const accountId = resolvedAccountId;
    const folder = resolvedFolder;
    const uid = selectedMessageUid;
    const key = messageKey(accountId, folder, uid);

    const loadBody = async () => {
      // Cache hit: skip the network round-trip. Clear any global loading/
      // error left over from a prior selection so the cached card renders
      // immediately instead of inheriting a spinner or error screen.
      const cached = bodyCache.get(key);
      setIsLoading(!cached);
      setError(null);
      try {
        const result = cached ?? (await api.messages.fetchBody(accountId, folder, uid));
        if (cancelled) return;
        setLoaded({key, value: result});
        if (!cached) cacheBody(key, result);
        setExpandedKeys((prev) => {
          const next = new Set(prev);
          next.add(key);
          return next;
        });

        // The read decision belongs to a selection, not a cache miss. Keep
        // the local flag and the command on the same side of the dwell time.
        markReadTimer.current = setTimeout(async () => {
          const state = useMailStore.getState();
          const msg = (state.searchQuery ? state.searchResults : state.messages).find((m) =>
            m.uid === uid && m.account_id === accountId &&
            (m.folder_name ?? state.selectedFolder ?? "INBOX") === folder
          );
          if (cancelled || !msg || msg.is_read) return;
          try {
            await api.messages.markRead(accountId, folder, [uid]);
            markMessageRead(uid, accountId, folder);
          } catch (e) {
            void api.system.logClientError("mark-read", String(e));
          }
        }, 500);
      } catch (e) {
        if (cancelled) return;
        console.error("Failed to fetch message body:", e);
        setError(String(e));
      } finally {
        if (!cancelled) setIsLoading(false);
      }
    };

    loadBody();

    return () => {
      cancelled = true;
      if (markReadTimer.current) clearTimeout(markReadTimer.current);
    };
  // bodyCache intentionally omitted: we don't want a cache mutation to
  // re-fire fetchBody. cacheBody is stable via useCallback below.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [resolvedAccountId, resolvedFolder, selectedMessageUid, retry]);

  // FIFO-evict the body cache to keep memory bounded across long sessions.
  const cacheBody = useCallback((key: BodyKey, value: MessageDetail) => {
    setBodyCache((prev) => {
      if (prev.has(key)) {
        const next = new Map(prev);
        next.set(key, value);
        return next;
      }
      const next = new Map(prev);
      next.set(key, value);
      while (next.size > BODY_CACHE_LIMIT) {
        const firstKey = next.keys().next().value as BodyKey | undefined;
        if (firstKey === undefined) break;
        next.delete(firstKey);
      }
      return next;
    });
  }, []);

  // Selected row metadata — provides thread_root_id so we can fire
  // getThread in PARALLEL with fetchBody (no chained dependency on
  // detail.message_id arriving first).
  const virtualRow = useVirtualRow(resolvedAccountId, resolvedFolder, selectedMessageUid);
  const selectedRow = useMemo(() => {
    if (!resolvedAccountId || !selectedMessageUid) return null;
    if (virtualRow) return virtualRow;
    return (
      messages.find(
        (m) =>
          m.uid === selectedMessageUid && m.account_id === resolvedAccountId &&
          (m.folder_name ?? selectedFolder ?? "INBOX") === resolvedFolder,
      ) ?? null
    );
  }, [virtualRow, messages, resolvedAccountId, resolvedFolder, selectedFolder, selectedMessageUid]);

  // A folder that started again may hold some of the open thread, and a click on
  // one of those would open whatever email has its UID now. An answer that is
  // still on its way may list them too: the thread is asked for again.
  const [threadRun, setThreadRun] = useState(0);
  useEffect(() => {
    const reload = () => {
      setThreadMembers(null);
      setThreadRun((n) => n + 1);
    };
    window.addEventListener(FOLDER_STARTED_OVER, reload);
    return () => window.removeEventListener(FOLDER_STARTED_OVER, reload);
  }, []);

  // Load thread members when the selected row has siblings. 120 ms debounce
  // so rapid j/k navigation doesn't fire a getThread per keypress.
  useEffect(() => {
    if (!resolvedAccountId || !selectedRow) return;
    // `thread_count` counts messages EXCHANGED; an unsent draft is reported
    // separately so the badge stays honest. Both open the stack — a thread
    // that is one message plus the reply you started is exactly where the
    // draft card needs to appear.
    if (!selectedRow.thread_root_id ||
        ((selectedRow.thread_count ?? 1) <= 0 && (selectedRow.thread_draft_count ?? 0) <= 0)) {
      // A send can retire the only sibling before the Sent copy syncs.
      setThreadMembers(null);
      return;
    }

    if (getThreadDebounce.current) clearTimeout(getThreadDebounce.current);
    let cancelled = false;
    const accountId = resolvedAccountId;
    const rootId = selectedRow.thread_root_id;

    getThreadDebounce.current = setTimeout(async () => {
      try {
        const rows = await api.messages.getThread(accountId, rootId);
        if (cancelled) return;
        // ≤ 1 row: stale thread_count or single-message conversation.
        if (rows.length <= 1) {
          setThreadMembers(null);
          return;
        }
        setThreadMembers(rows);
      } catch (e) {
        if (cancelled) return;
        console.warn("getThread failed; falling back to single-message view:", e);
        setThreadMembers(null);
      }
    }, 120);

    return () => {
      cancelled = true;
      if (getThreadDebounce.current) clearTimeout(getThreadDebounce.current);
    };
  }, [resolvedAccountId, selectedRow, threadRun]);

  // Mark-read fan-out: when a multi-message thread loads, mark every
  // sibling in the displayed folder as read on the server, and clear
  // the representative row's `thread_has_unread` locally.
  //
  // If the representative is already read, clear only its aggregate unread
  // indicator. An unread representative still needs its own dwell timer.
  useEffect(() => {
    if (!threadMembers || !resolvedAccountId || !resolvedFolder) return;
    const folder = resolvedFolder;
    const accountId = resolvedAccountId;
    const hasUnreadInFolder = threadMembers.some(
      (m) =>
        m.account_id === accountId
        && (m.folder_name ?? folder) === folder
        && !m.is_read,
    );
    if (hasUnreadInFolder && selectedMessageUid && selectedRow?.is_read && selectedRow.thread_has_unread) {
      markMessageRead(selectedMessageUid, accountId, folder);
    }

    const siblingUids = threadMembers
      .filter(
        (m) =>
          m.account_id === accountId
          && (m.folder_name ?? folder) === folder
          && m.uid !== selectedMessageUid
          && !m.is_read,
      )
      .map((m) => m.uid);
    if (siblingUids.length === 0) return;

    api.messages
      .markRead(accountId, folder, siblingUids)
      .catch((e) => console.error("Failed to mark thread siblings read:", e));
  }, [threadMembers, resolvedAccountId, resolvedFolder, selectedMessageUid, selectedRow?.is_read, selectedRow?.thread_has_unread, markMessageRead]);

  // Is this member an unsent draft? Threads span folders, so a member can be
  // one even when the folder being browsed is not the drafts folder.
  const memberIsDraft = useCallback(
    (member: MessageSummary) =>
      isDraftFolder(
        foldersByAccount,
        member.account_id ?? resolvedAccountId,
        member.folder_name ?? resolvedFolder,
      ),
    [foldersByAccount, resolvedAccountId, resolvedFolder],
  );

  // Click handler: open a draft in the composer, or lazy-load a collapsed
  // card's body / collapse it.
  const handleToggleMember = useCallback(
    async (member: MessageSummary) => {
      const accountId = member.account_id ?? resolvedAccountId;
      const folder = member.folder_name ?? resolvedFolder;
      if (!accountId || !folder) return;

      // A draft is finished, not read. `openDraftForEdit` focuses an already
      // open window and joins an open fetch rather than stacking a second
      // composer (gotcha #55), so repeated clicks during the IMAP round trip
      // are safe.
      if (memberIsDraft(member)) {
        void openDraftForEdit(accountId, folder, member.uid);
        return;
      }

      const key = messageKey(accountId, folder, member.uid);

      // Toggle off if already expanded.
      if (expandedKeys.has(key)) {
        setExpandedKeys((prev) => {
          const next = new Set(prev);
          next.delete(key);
          return next;
        });
        return;
      }

      // Cache hit → expand instantly.
      if (bodyCache.has(key)) {
        setExpandedKeys((prev) => {
          const next = new Set(prev);
          next.add(key);
          return next;
        });
        return;
      }

      setLoadingKeys((prev) => new Set(prev).add(key));
      setErrorKeys((prev) => {
        const next = new Map(prev);
        next.delete(key);
        return next;
      });
      try {
        const result = await api.messages.fetchBody(accountId, folder, member.uid);
        cacheBody(key, result);
        setExpandedKeys((prev) => {
          const next = new Set(prev);
          next.add(key);
          return next;
        });
      } catch (e) {
        console.error("Failed to load thread member body:", e);
        setErrorKeys((prev) => {
          const next = new Map(prev);
          next.set(key, String(e));
          return next;
        });
      } finally {
        setLoadingKeys((prev) => {
          const next = new Set(prev);
          next.delete(key);
          return next;
        });
      }
    },
    [bodyCache, cacheBody, expandedKeys, memberIsDraft, resolvedAccountId, resolvedFolder],
  );

  // Listen for keyboard shortcut reply event
  useEffect(() => {
    const handleReply = () => setComposeMode("reply");
    window.addEventListener("cxmail:compose-reply", handleReply);
    return () => window.removeEventListener("cxmail:compose-reply", handleReply);
  }, []);

  const actOnSelectedThread = (action: typeof archiveMessage) => {
    if (!resolvedAccountId || !resolvedFolder || selectedMessageUid === null) return;
    action({ accountId: resolvedAccountId, folder: resolvedFolder, uid: selectedMessageUid });
  };
  const inArchive = resolvedAccountId && foldersByAccount[resolvedAccountId]?.some(
    (folder) => folder.name === resolvedFolder && folder.folder_type === "archive",
  );

  // Build the props payload for a new compose targeting the current thread.
  // Used for both inline reply and pop-out floating handoff.
  const buildComposeProps = useCallback(
    (mode: ComposeMode, body?: string | null): Record<string, unknown> | null => {
      if (!detail) return null;
      return buildReplyComposeProps(detail, mode, {
        accountId: resolvedAccountId,
        folder: resolvedFolder,
        uid: selectedMessageUid,
        accountEmail,
        aliasEmails,
      }, body);
    },
    [detail, resolvedAccountId, resolvedFolder, selectedMessageUid, accountEmail, aliasEmails],
  );

  const openInlineCompose = useCallback(
    (mode: "reply" | "reply-all" | "forward", body?: string | null, suggested = false) => {
      if (!resolvedAccountId || !resolvedFolder || !selectedMessageUid) return;
      const props = buildComposeProps(mode, body);
      if (!props) return;
      setInlineCompose(
        { accountId: resolvedAccountId, folder: resolvedFolder, uid: selectedMessageUid },
        {
          mode,
          // defaultTo may be a single address (common reply) or an array
          // (reply-all to your own sent message → the original recipients).
          defaultTo: Array.isArray(props.defaultTo)
            ? (props.defaultTo as string[]).map((e) => ({ name: null, email: e }))
            : typeof props.defaultTo === "string"
              ? [{ name: null, email: props.defaultTo as string }]
              : undefined,
          defaultCc: Array.isArray(props.defaultCc)
            ? (props.defaultCc as string[]).map((e) => ({ name: null, email: e }))
            : undefined,
          defaultSubject: props.defaultSubject as string | undefined,
          defaultBody: props.defaultBody as string | undefined,
          suggestedReplyText: suggested ? body ?? undefined : undefined,
          quotedHtml: props.quotedHtml as string | undefined,
          inReplyTo: props.inReplyTo as string | undefined,
          referencesHeader: props.referencesHeader as string | undefined,
          replyContext: props.replyContext ? {
            accountId: resolvedAccountId, folder: resolvedFolder, uid: selectedMessageUid,
            ...(body && selectedRow?.thread_root_id ? {review: captureReview(
              {accountId: resolvedAccountId, folder: resolvedFolder, uid: selectedMessageUid},
              selectedRow.thread_root_id, threadMembers)} : {}),
          } : undefined,
        },
      );
    },
    [buildComposeProps, resolvedAccountId, resolvedFolder, selectedMessageUid, setInlineCompose, selectedRow, threadMembers],
  );

  // Handle keyboard shortcut compose mode trigger (always "reply" — see listener above).
  useEffect(() => {
    if (composeMode && composeMode !== "new" && detail) {
      openInlineCompose(composeMode);
      setComposeMode(null);
    }
  }, [composeMode, detail, openInlineCompose]);

  const handleInlinePopOut = useCallback(
    (snapshot: OutgoingEmail, draftRef: SavedDraftRef | null, composeAccountId?: string) => {
      if (!resolvedAccountId || !inlineComposeProps) return;
      // The modal's currently selected From account — may differ from the
      // receiving account when the user changed the From dropdown.
      const popAccountId = composeAccountId ?? resolvedAccountId;
      const subjectFallback = snapshot.subject || inlineComposeProps.defaultSubject || "";
      // Convert recipient lists to the string-form props ComposeModal accepts.
      const popProps: Record<string, unknown> = {
        mode: inlineComposeProps.mode,
        accountId: popAccountId,
        // Carry the From ADDRESS too, not just its account: an alias the user
        // picked (or that the reply default chose) is otherwise re-derived in
        // the new window, which loses an explicit choice.
        fromAddress: snapshot.from_email || undefined,
        // ALL To recipients, not just the first — taking to[0] silently dropped
        // every other recipient when popping out a multi-recipient inline compose.
        defaultTo: snapshot.to.map((r) => r.email),
        defaultCc: snapshot.cc.map((r) => r.email),
        // Carry Bcc across the inline→floating handoff (was dropped before).
        defaultBcc: snapshot.bcc.map((r) => r.email),
        defaultSubject: subjectFallback,
        defaultBody: snapshot.html_body,
        defaultAttachments: snapshot.attachments,
        inReplyTo: snapshot.in_reply_to ?? inlineComposeProps.inReplyTo,
        referencesHeader: snapshot.references ?? inlineComposeProps.referencesHeader,
        replyContext: inlineComposeProps.replyContext,
        draftContext: draftRef
          ? { accountId: popAccountId, folder: draftRef.folder, uid: draftRef.uid }
          : undefined,
      };
      openWindow({ type: "compose", title: subjectFallback || "Reply", props: popProps });
      clearInlineCompose();
    },
    [resolvedAccountId, inlineComposeProps, openWindow, clearInlineCompose],
  );

  // === All hooks above, early returns below ===

  if (selectedMessageUids.size > 1) {
    return (
      <EmptyState
        icon={CheckSquare}
        title={`${selectedMessageUids.size} messages selected`}
        description="Right-click to apply actions to all selected messages"
      />
    );
  }

  if (!selectedMessageUid) {
    return (
      <EmptyState
        icon={Mail}
        title="Select a message"
        description="Choose a message to read"
      />
    );
  }

  if (isLoading) {
    return (
      <div className="flex h-full flex-col items-center justify-center gap-3">
        <LoadingSpinner />
        <p className="text-xs text-content-muted">Loading message...</p>
      </div>
    );
  }

  if (error) {
    return (
      <div className="flex h-full items-center justify-center">
        <div className="text-center">
          <p className="text-sm text-red-400">Failed to load message</p>
          <p className="mt-1 text-xs text-content-muted">{error}</p>
          <button
            onClick={() => {
              setError(null);
              setLoaded(null);
              setRetry(n => n + 1);
            }}
            className="mt-3 rounded-md bg-surface px-3 py-1.5 text-xs text-content-secondary hover:bg-elevated hover:text-content"
          >
            Retry
          </button>
        </div>
      </div>
    );
  }

  if (!detail) return null;


  return (
    <div className="flex h-full flex-col overflow-auto">
      {/* Header */}
      <div className="shrink-0 border-b border-border-subtle px-4 py-3">
        <div className="flex items-start justify-between gap-3">
          <div className="min-w-0 flex-1 break-words">
            <h2 className="text-lg font-semibold text-content">
              {detail.subject || "(no subject)"}
            </h2>
            <div className="mt-1 space-y-0.5 text-sm text-content-secondary">
              <p>
                <span className="text-content-muted">From:</span>{" "}
                <span className="text-content-secondary">
                  {detail.from_name || detail.from_email}
                </span>{" "}
                {detail.from_name && (
                  <span className="text-content-muted">&lt;{detail.from_email}&gt;</span>
                )}
                <SenderAuthentication accountId={resolvedAccountId} folder={resolvedFolder} uid={detail.uid} />
                {detail.from_email && unsubscribedSenders.has(detail.from_email.toLowerCase()) && (
                  <span className="ml-2 inline-flex items-center gap-1 rounded-full bg-red-500/15 px-2 py-0.5 text-xs font-medium text-red-400">
                    <MailX className="h-3 w-3" />
                    Unsubscribed
                  </span>
                )}
              </p>
              <RecipientLines
                key={`${detail.message_id ?? ""}|${detail.uid}`}
                to={detail.to_list}
                cc={detail.cc_list}
              />
              {detail.date && (
                <p className="flex items-center gap-2 text-xs text-content-muted">
                  {new Date(detail.date).toLocaleString()}
                  {tools && <TrackingBadge messageId={detail.message_id} />}
                </p>
              )}
            </div>
          </div>
          {/* Action buttons */}
          <div className="flex items-center gap-1">
            <button onClick={() => openInlineCompose("reply")} className="rounded p-1.5 text-content-secondary hover:bg-surface hover:text-content" title="Reply">
              <Reply className="h-4 w-4" />
            </button>
            {resolvedAccountId && resolvedFolder && selectedMessageUid && !inArchive && (
              <button
                onClick={() => actOnSelectedThread(archiveMessage)}
                className="rounded p-1.5 text-content-secondary hover:bg-surface hover:text-content"
                title="Archive"
                aria-label="Archive"
              >
                <Archive className="h-4 w-4" />
              </button>
            )}
            <button className="rounded-md px-2 py-1 text-xs font-medium text-content-secondary hover:bg-surface aria-expanded:bg-elevated"
              aria-expanded={tools} aria-label="More message actions" onClick={()=>setTools(!tools)}>More</button>
          </div>
        </div>
        {tools && <div className="mt-2 flex flex-wrap items-center gap-1 border-t border-border-subtle pt-2">
            <button onClick={() => openInlineCompose("reply-all")} className="rounded p-1.5 text-content-secondary hover:bg-surface hover:text-content" title="Reply All">
              <ReplyAll className="h-4 w-4" />
            </button>
            <button onClick={() => openInlineCompose("forward")} className="rounded p-1.5 text-content-secondary hover:bg-surface hover:text-content" title="Forward">
              <Forward className="h-4 w-4" />
            </button>
            {resolvedAccountId && resolvedFolder && selectedMessageUid && (
              <SnoozePopover
                onSnooze={async (wakeAt) => {
                  try {
                    await api.snooze.snooze(resolvedAccountId, resolvedFolder, selectedMessageUid, wakeAt);
                    setSelectedMessage(null);
                  } catch (e) {
                    console.error("Failed to snooze:", e);
                  }
                }}
              >
                <button className="rounded p-1.5 text-content-secondary hover:bg-surface hover:text-content" title="Snooze">
                  <Clock className="h-4 w-4" />
                </button>
              </SnoozePopover>
            )}
            {resolvedAccountId && resolvedFolder && (
              <button
                onClick={async () => {
                  if (!resolvedAccountId || !resolvedFolder || !selectedMessageUid) return;
                  setUnsubscribing(true);
                  try {
                    const result = await api.messages.unsubscribe(resolvedAccountId, resolvedFolder, selectedMessageUid);
                    await handleUnsubscribeResult(result, {
                      postAction: {
                        label: "Move to Trash",
                        onClick: () => {
                          actOnSelectedThread(deleteMessage);
                        },
                      },
                      accountId: resolvedAccountId,
                      senderEmail: detail.from_email,
                    });
                  } catch {
                    addToast({ message: "Unsubscribe failed", type: "error" });
                  } finally {
                    setUnsubscribing(false);
                  }
                }}
                disabled={unsubscribing}
                className="rounded p-1.5 text-content-secondary hover:bg-surface hover:text-content disabled:opacity-50"
                title="Unsubscribe"
              >
                <MailMinus className="h-4 w-4" />
              </button>
            )}
            {resolvedAccountId && resolvedFolder && selectedMessageUid && (
              <button
                onClick={() => actOnSelectedThread(deleteMessage)}
                className="rounded p-1.5 text-content-secondary hover:bg-surface hover:text-content"
                title="Move to Trash"
              >
                <Trash2 className="h-4 w-4" />
              </button>
            )}
        </div>}
      </div>
      {resolvedAccountId && resolvedFolder && !inlineComposeTarget && (
        <>
          <ReaderContext key={key} accountId={resolvedAccountId} folder={resolvedFolder} detail={detail}
            root={selectedRow?.thread_root_id} members={threadMembers?.filter(member=>!memberIsDraft(member)) ?? null} self={[...(accountEmail ? [accountEmail] : []),...aliasEmails]}
            tools={tools} onReply={body => { if (!useMailStore.getState().inlineComposeTarget) openInlineCompose("reply", body); }}/>
          <ReplySuggestionCard accountId={resolvedAccountId} folder={resolvedFolder} uid={selectedMessageUid}
            onUse={(body) => { if (!useMailStore.getState().inlineComposeTarget) openInlineCompose("reply", body, true); }}/>
        </>
      )}

      {/* Calendar Events */}
      {resolvedAccountId && resolvedFolder && (
        <CalendarEventCard key={key}
          accountId={resolvedAccountId}
          folder={resolvedFolder}
          uid={selectedMessageUid}
        />
      )}

      {/* Body */}
      {threadMembers && threadMembers.length > 1 ? (
        <div className="flex-1 space-y-2 overflow-auto px-3 py-3">
          {threadMembers.map((m) => {
            const acct = m.account_id ?? resolvedAccountId ?? "";
            const fld = m.folder_name ?? resolvedFolder ?? "";
            const k = messageKey(acct, fld, m.uid);
            const isSelected =
              m.uid === selectedMessageUid && m.account_id === resolvedAccountId && fld === resolvedFolder;
            const isExpanded = expandedKeys.has(k);
            // The selected member's body lives in `detail` (loaded by the
            // top-level effect). Other members come from `bodyCache`.
            const memberDetail = isSelected ? detail : (bodyCache.get(k) ?? null);
            return (
              <ThreadMessageCard threadMembers={threadMembers}
                key={k}
                member={m}
                isDraft={memberIsDraft(m)}
                isExpanded={isExpanded}
                detail={memberDetail}
                isLoading={isSelected ? isLoading : loadingKeys.has(k)}
                error={isSelected ? error : (errorKeys.get(k) ?? null)}
                onToggle={() => handleToggleMember(m)}
                fallbackAccountId={resolvedAccountId}
                fallbackFolder={resolvedFolder}
              />
            );
          })}
        </div>
      ) : (
        <>
          {/* The email dial's veil: the body only, never the header rows above
              it — the text here sits right on the pane's glass. */}
          <div className="flex-1 overflow-auto bg-email-veil">
            {detail.sanitized_html || detail.plain_text ? (
              <MessageBody detail={detail} accountId={resolvedAccountId} folder={resolvedFolder} />
            ) : (
              <EmptyState icon={Mail} title="No content" />
            )}
          </div>

          {detail.attachments.length > 0 && resolvedAccountId && resolvedFolder && (
            <AttachmentList key={key} threadMembers={threadMembers}
              accountId={resolvedAccountId}
              folder={resolvedFolder}
              uid={detail.uid}
              attachments={detail.attachments}
            />
          )}
        </>
      )}

      {/* Inline composer (Gmail-style reply box) */}
      {inlineComposeTarget &&
        inlineComposeProps &&
        resolvedAccountId &&
        resolvedFolder &&
        selectedMessageUid &&
        inlineComposeTarget.accountId === resolvedAccountId &&
        inlineComposeTarget.folder === resolvedFolder &&
        inlineComposeTarget.uid === selectedMessageUid && (
          <div className="border-t border-border-subtle px-4 py-3">
            <ComposeModal
              key={`inline-${inlineComposeTarget.accountId}-${inlineComposeTarget.uid}-${inlineComposeProps.mode}`}
              composeSurface="inline"
              onClose={clearInlineCompose}
              onPopOut={handleInlinePopOut}
              mode={inlineComposeProps.mode}
              accountId={resolvedAccountId}
              defaultTo={inlineComposeProps.defaultTo?.map((r) => r.email)}
              defaultCc={inlineComposeProps.defaultCc?.map((r) => r.email)}
              defaultSubject={inlineComposeProps.defaultSubject}
              defaultBody={inlineComposeProps.defaultBody}
              quotedHtml={inlineComposeProps.quotedHtml}
              inReplyTo={inlineComposeProps.inReplyTo}
              referencesHeader={inlineComposeProps.referencesHeader}
              replyContext={inlineComposeProps.replyContext}
              suggestedReplyText={inlineComposeProps.suggestedReplyText}
            />
          </div>
        )}
    </div>
  );
}
