import { invoke } from "@tauri-apps/api/core";
import { applyCorrections } from "./queuePreferences";
import type { PersonalRuleOverview, PersonalRuleDraft, PersonalRulePreview } from "@/types/personalRules";
import type { ChatSeed, ChatStarted } from "@/types/chat";
import type {
  AddRecipientsResult,
  CampaignApproval,
  CampaignDetail,
  CampaignEmail,
  CampaignChange,
  CampaignHost,
  CampaignReplyContext,
  ExperimentPlan,
  CampaignPreview,
  CampaignSidebarSummary,
  CampaignSummary,
  CreateCampaignInput,
  RecipientInput,
  SaveCampaignEmail,
  Suppression,
  UpdateCampaignInput,
} from "@/types/campaigns";
import type {
  Account,
  ImagePolicy,
  ImapAccountSettings,
  DiscoveredConfig,
  FetchOutcome,
  Folder,
  MessagePage,
  MessageDetail,
  AttachmentVersion,
  SyncResult,
  ContactResult,
  SearchResult,
  SearchFilters,
  AiSearchResponse,
  OutgoingEmail,
  OutgoingAttachment,
  SendResult,
  SavedDraftRef,
  SnoozedMessageView,
  ScheduledEmail,
  SendProposal,
  SendProposalOutcome,
  FollowupReminder,
  TrackingConfig,
  TrackingPixel,
  EmailTemplate,
  Identity,
  SendAsAddress,
  SendAsSuggestion,
  SignatureContext,
  SignaturePreset,
  SignatureAccountConfig,
  ResolvedSignatureResponse,
  CalendarEvent,
  CalendarConnection,
  CalendarEventInput,
  CalendarEventUpdate,
  InboxGroup,
  MailRule,
  ReclassifyResult,
  UnsubscribeResult,
  VoiceProfileStatus,
  AiDraftFinding,
  InsightStatus,
  LearnResult,
  RecipientProfileStatus,
  Archetype,
  NeedsYouItem,
  NeedsYouFeedback,
  NeedsYouHistory,
  NeedsYouPattern,
  NeedsYouRef,
  Nudge,
  NudgeKind,
  TriageStatus,
  TriagePassStats,
  IntelligenceAccount,
  EmbeddingSettings,
  IntelligenceStatus,
  IntelligencePassStats,
  ReplySuggestion,
  MailAnswer,
  EmailCategory,
} from "@/types/email";

/**
 * Where "Open in Session" lands, and what decided it.
 *
 * Four scopes, resolved most-specific-first in Rust
 * (`db::claude_repos::resolve_for_message`): a mapped `contact` (address or
 * domain) beats a `group` whose rules match, which beats the `account` the mail
 * arrived in, which beats a group merely containing that account, which beats
 * the `default`. Nothing mapped means the old behaviour — a scratch directory.
 */
export type ClaudeRepoScope = "contact" | "group" | "account" | "default";

/** Which mapping to write or clear. Tagged so an impossible combination — a
 *  contact row carrying a group id — cannot be expressed. */
export type ClaudeRepoKey =
  | { scope: "contact"; contact: string }
  | { scope: "group"; group_id: number }
  | { scope: "account"; account_id: string }
  | { scope: "default" };

export interface ClaudeRepo {
  scope: ClaudeRepoScope;
  contact: string | null;
  group_id: number | null;
  account_id: string | null;
  repo_path: string;
  /** Computed per read — a mapping stays valid while its volume is unmounted. */
  exists: boolean;
}

export interface ResolvedClaudeRepo {
  repo_path: string;
  scope: ClaudeRepoScope;
  /** The row that decided it: a domain, a group name, an account address. */
  source: string;
}

export interface ClaudeHandoff {
  working_dir: string;
  repo: ResolvedClaudeRepo | null;
  /** Mapped, but the directory is gone — the session landed in the scratch
   *  directory instead. Never a failure. */
  missing_repo_path: string | null;
}

export interface AccountShareStatus {
  state: "unavailable" | "unpaired" | "ready" | "on";
  check_code: string | null;
  heard_at: number | null;
  accounts: { email: string; can_send: boolean }[];
  log: { email: string; event: string; at: number }[];
}

/** Where "Open in Session" starts Claude (Settings → Open sessions in). */
export type SessionHarness = "t3" | "herdr" | "ghostty";

/** What `open_email_in_session` did: a T3 thread, or a terminal session. */
export type SessionHandoff =
  | ({ kind: "t3" } & T3Handoff)
  | ({ kind: "terminal"; harness: Exclude<SessionHarness, "t3"> } & ClaudeHandoff);

/** A T3 Code thread about one email (`t3_handoff::open_email_in_t3`). */
export interface T3Handoff {
  thread_id: string;
  /** The `t3code://threads/…` link CXMail opened. */
  url: string;
  project: string;
  /** Started in the repo mapped to this email, not the home folder. */
  mapped: boolean;
  /** The SSH target it ran on (the Herdr host), or null for this Mac. */
  host: string | null;
}

export interface AgentModeConfig {
  enabled: boolean;
  allowlist: string[];
  replied_threads: boolean;
  require_actionable_for_replied: boolean;
  suppress_initial_push: boolean;
  accounts: string[];
  max_concurrent: number;
  max_daily_runs: number;
  timeout_seconds: number;
  /** How much a run may do without asking. Never `auto` or `full-access`. */
  runtime_mode: AgentModeRuntimeMode;
  /** Compare-and-set token: send back the revision you loaded. */
  revision: number;
  /** Activation boundary, set by the server when Agent Mode is turned on. */
  start_id: number | null;
}

/** The only mode: the per-run T3 credential cannot launch anything broader. */
export type AgentModeRuntimeMode = "approval-required";

export interface AgentModeRun {
  id: string;
  account_id: string;
  folder_name: string;
  uid: number;
  from_email: string | null;
  from_name: string | null;
  subject: string | null;
  trigger_reason: string;
  status: "queued" | "running" | "ready" | "needs_input" | "skipped" | "failed" | "cancelled" | string;
  t3_thread_id: string | null;
  session_url: string | null;
  project: string | null;
  summary: string | null;
  question: string | null;
  draft_folder: string | null;
  draft_uid: number | null;
  error: string | null;
  created: number;
  finished: number | null;
}

export interface AgentModeActivity {
  active: boolean;
  daily_runs: number;
  runs: AgentModeRun[];
}

export interface VoiceControls {
  /** Rules and suggestions together, rules first. */
  rules: {id:number; recipient:string; text:string; suggestion:boolean}[];
  excluded:boolean;
  exclusions:string[];
  sample_count:number;
  model:string | null;
  /** Patterns CXMail noticed, waiting for an answer. Everyone's, for the account. */
  lessons: {id:number; text:string; recipient:string; emails:number; contacts:number}[];
  /** Emails you changed between first draft and sent. */
  changed_emails:number;
  /** Average rounds of changes: latest ten emails, and the ten before. */
  rounds:[number, number] | null;
}
export type VoiceChange =
  | { kind: "pin"; text:string; suggestion:boolean }
  | { kind: "unpin"; id:number }
  | { kind: "move"; id:number; suggestion:boolean }
  | { kind: "exclude"; enabled:boolean }
  | { kind: "reset" }
  | { kind: "lesson"; id:number; keep:boolean };

export type AIProvider = "openai" | "anthropic" | "compatible";

export interface AIProviderSettings {
  provider: AIProvider;
  model: string;
  baseUrl: string;
  apiKeyConfigured: boolean;
  maskedApiKey: string | null;
}

export interface SaveAIProviderSettings {
  provider: AIProvider;
  model: string;
  baseUrl: string;
  apiKey?: string | null;
  clearApiKey?: boolean;
}

export interface WriterSettings {
  /** Stored override; null = using the built-in default. */
  model: string | null;
  /** What an MCP draft call omitting writer_model will actually use. */
  effectiveModel: string;
  builtinDefault: string;
}

export interface WriterModel {
  id: string;
  label: string;
}

export interface ZoomStatus {
  configured: boolean;
  /** Masked — the client secret is never returned in any form. */
  maskedAccountId: string | null;
  /** Links whose Google event is gone; a real meeting may be running unreferenced. */
  orphanCount: number;
  /** Links that could not be verified. Never auto-deleted, so they need surfacing. */
  unverifiedCount: number;
}

export interface SaveZoomCredentials {
  accountId: string;
  clientId: string;
  clientSecret: string;
}

export interface LicenseStatus {
  active: boolean;
  maskedKey: string | null;
  validatedAt: string | null;
  offlineGrace: boolean;
  developmentBuild: boolean;
}

/** A UID and the stored row it was when the email was picked. */
export type ChosenMessage = [uid: number, row: number];

export const api = {
  license: {
    getStatus: () => invoke<LicenseStatus>("get_license_status"),
    refresh: () => invoke<LicenseStatus>("refresh_license_status"),
    activate: (licenseKey: string) => invoke<LicenseStatus>("activate_license", { licenseKey }),
  },
  accounts: {
    list: () => invoke<Account[]>("list_accounts"),
    remove: (accountId: string) =>
      invoke<void>("remove_account", { accountId }),
    rename: (accountId: string, displayName: string) =>
      invoke<void>("rename_account", { accountId, displayName }),
    reorder: (accountIds: string[]) =>
      invoke<void>("reorder_accounts", { accountIds }),
    setGroup: (accountId: string, groupName: string | null) =>
      invoke<void>("set_account_group", { accountId, groupName }),
    setNotifyEnabled: (accountId: string, enabled: boolean) =>
      invoke<void>("set_account_notify_enabled", { accountId, enabled }),
    setHiddenFromAggregates: (accountId: string, hidden: boolean) =>
      invoke<void>("set_account_hidden_from_aggregates", { accountId, hidden }),
    setTrackOpensEnabled: (accountId: string, enabled: boolean) =>
      invoke<void>("set_account_track_opens_enabled", { accountId, enabled }),
  },
  /** Sharing sign-ins with a second Mac. Settings only. A new sign-in carries its own answer (`auth`). */
  accountShare: {
    status: () => invoke<AccountShareStatus>("account_share_status"),
    /** `checkCode` is the one on screen, so a key delivered since can't be turned on unseen. */
    turnOn: (checkCode: string) => invoke<void>("account_share_turn_on", { checkCode }),
    turnOff: () => invoke<void>("account_share_turn_off"),
    send: (email: string) => invoke<void>("account_share_send", { email }),
  },
  auth: {
    /** `share`: "Also add to my other Mac", for all three. It stays with this sign-in. */
    startOAuth2: (provider: string, share: boolean) =>
      invoke<string>("start_oauth2", { provider, share }),
    addICloudAccount: (email: string, password: string, share: boolean) =>
      invoke<void>("add_icloud_account", { email, password, share }),
    /**
     * Generic IMAP/SMTP account. Omit any `settings` field the preset should
     * fill — the backend resolves preset → explicit value → port-implied
     * security, and refuses rather than guessing when none of those answer.
     */
    /**
     * Look up server settings for an address. Safe to call as the user types:
     * no connection is made and no credential is sent.
     */
    discoverMailConfig: (email: string) =>
      invoke<DiscoveredConfig | null>("discover_mail_config", { email }),
    addImapAccount: (
      email: string,
      password: string,
      settings: ImapAccountSettings,
      share: boolean,
    ) => invoke<void>("add_imap_account", { email, password, settings, share }),
  },
  folders: {
    list: (accountId: string) =>
      invoke<Folder[]>("list_folders", { accountId }),
    sync: (accountId: string) =>
      invoke<Folder[]>("sync_folders", { accountId }),
    create: (accountId: string, folderName: string) =>
      invoke<Folder[]>("create_folder", { accountId, folderName }),
    delete: (accountId: string, folderName: string) =>
      invoke<Folder[]>("delete_folder", { accountId, folderName }),
    rename: (accountId: string, oldName: string, newName: string) =>
      invoke<Folder[]>("rename_folder", { accountId, oldName, newName }),
  },
  messages: {
    fetch: (
      accountId: string,
      folder: string,
      page: number,
      pageSize: number,
      category?: string | null,
      unreadOnly?: boolean,
    ) =>
      invoke<MessagePage>("fetch_messages", {
        accountId,
        folder,
        page,
        pageSize,
        category: category ?? null,
        unreadOnly: unreadOnly ?? null,
      }),
    fetchBody: (accountId: string, folder: string, uid: number) =>
      invoke<MessageDetail>("fetch_message_body", {
        accountId,
        folder,
        uid,
      }),
    fetchCachedBody: (accountId: string, folder: string, uid: number) =>
      invoke<MessageDetail | null>("get_cached_message_body", {
        accountId,
        folder,
        uid,
      }),
    sync: (accountId: string, folder: string) =>
      invoke<SyncResult>("sync_folder", { accountId, folder }),
    pendingFlags: () => invoke<number>("pending_flag_count"),
    retryFlags: () => invoke<void>("retry_pending_flags"),
    markRead: (accountId: string, folder: string, uids: number[]) =>
      invoke<void>("mark_as_read", { accountId, folder, uids }),
    markUnread: (accountId: string, folder: string, uids: number[]) =>
      invoke<void>("mark_as_unread", { accountId, folder, uids }),
    fetchUnifiedInbox: (
      page: number,
      pageSize: number,
      category?: string | null,
      accountIds?: string[] | null,
      unreadOnly?: boolean,
    ) =>
      invoke<MessagePage>("fetch_unified_inbox", {
        page,
        pageSize,
        category: category ?? null,
        accountIds: accountIds ?? null,
        unreadOnly: unreadOnly ?? null,
      }),
    syncAllInboxes: () => invoke<SyncResult>("sync_all_inboxes"),
    forceFullSync: (accountId?: string) =>
      invoke<SyncResult>("force_full_sync", { accountId: accountId ?? null }),
    /** Ask when a move is chosen and pass it on when it runs: the folder may
     * have started again in between, and a UID then names another email. */
    choose: (accountId: string, folder: string, uids: number[]) =>
      invoke<ChosenMessage[]>("chosen_messages", { accountId, folder, uids }),
    move: (accountId: string, folder: string, uids: number[], destination: string, chosen?: ChosenMessage[]) =>
      invoke<void>("move_messages", { accountId, folder, uids, destination, chosen }),
    archive: (accountId: string, folder: string, uids: number[], chosen?: ChosenMessage[]) =>
      invoke<void>("archive_messages", { accountId, folder, uids, chosen }),
    delete: (accountId: string, folder: string, uids: number[], chosen?: ChosenMessage[]) =>
      invoke<void>("delete_messages", { accountId, folder, uids, chosen }),
    toggleStar: (accountId: string, folder: string, uid: number, starred: boolean) =>
      invoke<void>("toggle_star", { accountId, folder, uid, starred }),
    toggleMute: (accountId: string, folder: string, uid: number, muted: boolean) =>
      invoke<void>("toggle_mute", { accountId, folder, uid, muted }),
    togglePin: (accountId: string, folder: string, uid: number, pinned: boolean) =>
      invoke<void>("toggle_pin", { accountId, folder, uid, pinned }),
    search: (
      query: string,
      opts?: { accountIds?: string[]; prefix?: boolean; limit?: number; offset?: number },
    ) =>
      invoke<SearchResult[]>("search_messages", {
        query,
        accountIds: opts?.accountIds ?? null,
        prefix: opts?.prefix ?? null,
        limit: opts?.limit ?? null,
        offset: opts?.offset ?? null,
      }),
    aiSearch: (query: string, accountIds?: string[], options?: { keywordOnly?: boolean }) =>
      invoke<AiSearchResponse>("ai_search_messages", {
        query,
        accountIds: accountIds ?? null,
        keywordOnly: options?.keywordOnly ?? null,
      }),
    searchWithFilters: (
      filters: SearchFilters,
      opts?: { limit?: number; offset?: number; includeMeaning?: boolean },
    ) =>
      invoke<SearchResult[]>("search_with_filters", {
        filters,
        limit: opts?.limit ?? null,
        offset: opts?.offset ?? null,
        includeMeaning: opts?.includeMeaning ?? null,
      }),
    serverSearch: (filters: SearchFilters, accountIds?: string[]) =>
      invoke<SearchResult[]>("server_search", {
        filters,
        accountIds: accountIds ?? null,
      }),
    /** Where a `cxmail://message|thread/…` link points on this Mac; null = not here (yet). */
    resolveMessageIdLink: (link: { kind: "message" | "thread"; messageId: string; account?: string; folder?: string; uid?: number }) =>
      invoke<{ account_id: string; folder: string; uid: number } | null>("resolve_message_id_link", {
        kind: link.kind,
        messageId: link.messageId,
        account: link.account ?? null,
        folder: link.folder ?? null,
        uid: link.uid ?? null,
      }),
    /** Sync the folders that could hold mail this Mac lacks (`fetch_missing.rs`). */
    fetchMissing: (missing: { draftId: string } | { messageId: string; account?: string; folder?: string }) =>
      invoke<FetchOutcome>("fetch_missing_mail", {
        draftId: "draftId" in missing ? missing.draftId : null,
        messageId: "messageId" in missing ? missing.messageId : null,
        account: "messageId" in missing ? (missing.account ?? null) : null,
        folder: "messageId" in missing ? (missing.folder ?? null) : null,
      }),
    getThread: (accountId: string, messageId: string) =>
      invoke<MessagePage["messages"]>("get_thread", { accountId, messageId }),
    threadUidsInFolder: (accountId: string, folder: string, threadRootId: string) =>
      invoke<number[]>("get_thread_uids_in_folder", { accountId, folder, threadRootId }),
    recentCorrespondents: (accountId: string) =>
      invoke<{ name: string | null; email: string }[]>("recent_correspondents", {accountId}),
    link: (id:number, accountId:string, folder:string, uid:number) =>
      invoke<string>("message_link",{id,accountId,folder,uid}),
    resolveLink: (key:string) =>
      invoke<[string,string,number,string|null]>("resolve_message_link",{key}),
    searchContacts: (query: string) =>
      invoke<ContactResult[]>("search_contacts", { query }),
    unsubscribe: (accountId: string, folder: string, uid: number) =>
      invoke<UnsubscribeResult>("unsubscribe", { accountId, folder, uid }),
    unsubscribeSender: (accountId: string, senderEmail: string) =>
      invoke<UnsubscribeResult>("unsubscribe_sender", { accountId, senderEmail }),
    listUnsubscribedSenders: (accountId?: string | null) =>
      invoke<string[]>("list_unsubscribed_senders", { accountId: accountId ?? null }),
    recordUnsubscribedSender: (accountId: string, senderEmail: string, method: string) =>
      invoke<void>("record_unsubscribed_sender", { accountId, senderEmail, method }),
    removeUnsubscribedSender: (accountId: string, senderEmail: string) =>
      invoke<void>("remove_unsubscribed_sender", { accountId, senderEmail }),
  },
  compose: {
    send: (accountId: string, email: OutgoingEmail, delaySeconds?: number, sourceDraft?: SavedDraftRef | null, followupAt?: string | null) =>
      invoke<SendResult>("send_email", { accountId, email, delaySeconds: delaySeconds ?? null, sourceDraft: sourceDraft ?? null, followupAt: followupAt ?? null }),
    cancelSend: (sendId: string) =>
      invoke<void>("cancel_send", { sendId }),
    saveDraft: (accountId: string, email: OutgoingEmail) =>
      invoke<SavedDraftRef>("save_draft", { accountId, email }),
    /** Where a `cxmail://draft/…` link points on this Mac; null = not known here (yet). */
    resolveDraftLink: (target: { draftId: string } | { accountId: string; uid: number }) =>
      invoke<{ account_id: string; folder: string; uid: number } | null>("resolve_draft_link", {
        draftId: "draftId" in target ? target.draftId : null,
        accountId: "accountId" in target ? target.accountId : null,
        uid: "uid" in target ? target.uid : null,
      }),
    editDraft: (accountId: string, folder: string, uid: number, email: OutgoingEmail) =>
      invoke<SavedDraftRef>("edit_draft", { accountId, folder, uid, email }),
    /** Watch this account's Drafts folder for revisions saved on another
     * machine (T666). Returns a lease for `unwatchDrafts`. */
    watchDrafts: (accountId: string) =>
      invoke<number>("draft_watch_start", { accountId }),
    unwatchDrafts: (lease: number) =>
      invoke<void>("draft_watch_stop", { lease }),
    attachmentHistory:(accountId:string,members:{folder:string;uid:number}[]) =>
      invoke<AttachmentVersion[]>("attachment_history",{accountId,members}),
    inspectAttachment:(accountId:string,folder:string,uid:number,attachmentIndex:number,action:"preview"|"recognize"|"verify") =>
      invoke<number>("inspect_attachment",{accountId,folder,uid,attachmentIndex,action}),
    downloadAttachment:(accountId:string,folder:string,uid:number,attachmentIndex:number) =>
      invoke<boolean>("download_attachment",{accountId,folder,uid,attachmentIndex}),
    readFile: (path: string) =>
      invoke<[string, string, string]>("read_file_as_base64", { path }),
    fetchOutgoingAttachments: (accountId: string, folder: string, uid: number) =>
      invoke<OutgoingAttachment[]>("fetch_outgoing_attachments", { accountId, folder, uid }),
  },
  snooze: {
    snooze: (accountId: string, folder: string, uid: number, wakeAt: string) =>
      invoke<void>("snooze_message", { accountId, folder, uid, wakeAt }),
    unsnooze: (accountId: string, folder: string, uid: number) =>
      invoke<void>("unsnooze_message", { accountId, folder, uid }),
    listSnoozed: () =>
      invoke<SnoozedMessageView[]>("list_snoozed_messages"),
  },
  schedule: {
    summary: () => invoke<[number, boolean]>("outbox_summary"),
    findSent: (id:number) => invoke<[string,number] | null>("find_sent_copy",{id}),
    saveConflict: (accountId:string,email:OutgoingEmail) => invoke<number>("save_conflict_copy",{accountId,email}),
    schedule: (accountId: string, email: OutgoingEmail, sendAt: string, sourceDraft?: SavedDraftRef | null, followupAt?: string | null, holdIfLate = false) =>
      invoke<{ id: number; superseded: number }>("schedule_send", { accountId, email, sendAt, holdIfLate, sourceDraft: sourceDraft ?? null, followupAt: followupAt ?? null }),
    list: () =>
      invoke<ScheduledEmail[]>("list_scheduled"),
    cancel: (row: ScheduledEmail) =>
      invoke<void>("cancel_scheduled", { id: row.id, revision: row.revision }),
    sendNow: (row: ScheduledEmail) =>
      invoke<void>("send_scheduled_now", { id: row.id, revision: row.revision }),
    edit: (row: ScheduledEmail, newSendAt: string) =>
      invoke<void>("edit_scheduled", { id: row.id, revision: row.revision, newSendAt }),
    recover: (id: number) => invoke<[string, OutgoingEmail]>("recover_send", { id }),
    dismiss: (id: number) => invoke<void>("dismiss_delivery", { id }),
    /** Agent proposals: the MCP can only propose; approving happens here. */
    listProposals: (status?: SendProposal["status"]) =>
      invoke<SendProposal[]>("list_send_proposals", { status: status ?? null }),
    approveProposal: (id: string, proposalSha256: string, rejectPositions: number[]) =>
      invoke<SendProposalOutcome>("approve_send_proposal", { id, proposalSha256, rejectPositions }),
    rejectProposal: (id: string) =>
      invoke<SendProposal>("reject_send_proposal", { id }),
  },
  ai: {
    summarize: (accountId: string, folder: string, uid: number) =>
      invoke<string>("summarize_message", { accountId, folder, uid }),
    getApiKey: () => invoke<string | null>("get_ai_api_key"),
    saveApiKey: (apiKey: string) =>
      invoke<void>("save_ai_api_key", { apiKey }),
    getProviderSettings: () =>
      invoke<AIProviderSettings>("get_ai_provider_settings"),
    saveProviderSettings: (settings: SaveAIProviderSettings) =>
      invoke<AIProviderSettings>("save_ai_provider_settings", { settings }),
    testProvider: () => invoke<string>("test_ai_provider"),
    getWriterSettings: () => invoke<WriterSettings>("get_writer_settings"),
    saveWriterModel: (model: string | null) =>
      invoke<WriterSettings>("save_writer_model", { model }),
    listWriterModels: () => invoke<WriterModel[]>("list_writer_models"),
    getTriageStatus: () => invoke<TriageStatus>("get_triage_status"),
    setTriageMode: (mode: string) => invoke<string>("set_triage_mode", { mode }),
    setTriageModel: (model: string) => invoke<string>("set_triage_model", { model }),
    setTriageEffort: (effort: string) => invoke<string>("set_triage_effort", { effort }),
    setAccountTriageEnabled: (accountId: string, enabled: boolean) =>
      invoke<void>("set_account_triage_enabled", { accountId, enabled }),
    runTriagePassNow: () => invoke<TriagePassStats>("run_triage_pass_now"),
    generateReply: (accountId: string, folder: string, uid: number, context?: string) =>
      invoke<string>("ai_generate_reply", { accountId, folder, uid, context: context ?? "" }),
    rewriteText: (text: string, instruction: string) =>
      invoke<string>("ai_rewrite_text", { text, instruction }),
    adjustTone: (text: string, tone: string) =>
      invoke<string>("ai_adjust_tone", { text, tone }),
    proofread: (text: string) =>
      invoke<string>("ai_proofread", { text }),
    /** The contextual half of Validate. The instant half is `validateDraft()`
     *  in `src/lib/draftValidation.ts` and never touches IPC. */
    validateDraft: (args: {
      accountId: string;
      recipientEmail: string | null;
      subject: string;
      bodyText: string;
      replyFolder: string | null;
      replyUid: number | null;
    }) => invoke<AiDraftFinding[]>("ai_validate_draft", args),
    smartReplies: (accountId: string, folder: string, uid: number) =>
      invoke<{ replies: string[] }>("ai_smart_replies", { accountId, folder, uid }),
    suggestSubject: (text: string) =>
      invoke<string>("ai_suggest_subject", { text }),
    getVoiceProfileStatus: (accountId: string) =>
      invoke<VoiceProfileStatus>("ai_get_voice_profile_status", { accountId }),
    extractVoiceProfile: (accountId: string) =>
      invoke<VoiceProfileStatus>("ai_extract_voice_profile", { accountId }),
    logReplyEdit: (
      accountId: string,
      aiDraft: string,
      sentBody: string,
      recipientEmail?: string | null,
    ) =>
      invoke<void>("ai_log_reply_edit", {
        accountId,
        aiDraft,
        sentBody,
        recipientEmail: recipientEmail ?? null,
      }),
    getInsightStatus: (accountId: string) =>
      invoke<InsightStatus>("ai_get_insight_status", { accountId }),
    learnFromEdits: (accountId: string) =>
      invoke<LearnResult>("ai_learn_from_edits", { accountId }),
    writingVoice: (accountId: string, recipient: string, change?: VoiceChange) =>
      invoke<VoiceControls>("writing_voice", { accountId, recipient, change: change ?? null }),
    getRecipientProfile: (accountId: string, recipientEmail: string) =>
      invoke<RecipientProfileStatus>("ai_get_recipient_profile", {
        accountId,
        recipientEmail,
      }),
    refreshRecipientProfile: (accountId: string, recipientEmail: string) =>
      invoke<RecipientProfileStatus>("ai_refresh_recipient_profile", {
        accountId,
        recipientEmail,
      }),
    generateCompose: (
      accountId: string,
      recipientEmail: string,
      subject?: string | null,
      instruction?: string | null,
    ) =>
      invoke<string>("ai_generate_compose", {
        accountId,
        recipientEmail,
        subject: subject ?? null,
        instruction: instruction ?? null,
      }),
    listArchetypes: (accountId: string) =>
      invoke<Archetype[]>("ai_list_archetypes", { accountId }),
    extractArchetypes: (accountId: string) =>
      invoke<Archetype[]>("ai_extract_archetypes", { accountId }),
    reclusterArchetypes: (accountId: string) =>
      invoke<Archetype[]>("ai_recluster_archetypes", { accountId }),
    renameArchetype: (
      accountId: string,
      archetypeId: string,
      newName: string,
    ) =>
      invoke<void>("ai_rename_archetype", {
        accountId,
        archetypeId,
        newName,
      }),
    deleteArchetype: (accountId: string, archetypeId: string) =>
      invoke<void>("ai_delete_archetype", { accountId, archetypeId }),
  },
  intelligence: {
    status: () => invoke<IntelligenceStatus>("get_intelligence_status"),
    setAccount: (options: IntelligenceAccount) => invoke<void>("set_intelligence_account", { options }),
    saveEmbeddings: (settings: EmbeddingSettings) => invoke<void>("save_embedding_settings", { settings }),
    testEmbeddings: () => invoke<string>("test_embeddings"),
    runPass: () => invoke<IntelligencePassStats>("run_intelligence_pass"),
    suggestion: (accountId: string, folder: string, uid: number) => invoke<ReplySuggestion | null>("get_reply_suggestion", { accountId, folder, uid }),
    dismissSuggestion: (accountId: string, folder: string, uid: number) => invoke<void>("dismiss_reply_suggestion", { accountId, folder, uid }),
    answer: (query: string, accountIds?: string[]) => invoke<MailAnswer>("answer_mail_search", { query, accountIds: accountIds ?? null }),
    indexDocuments: (accountId: string, folder: string, uid: number) => invoke<number>("index_message_documents", { accountId, folder, uid }),
  },
  needsYou: {
    // Settings can restore eligible rows hidden by the old Wrong reason action.
    unfiltered: () => invoke<NeedsYouItem[]>("list_needs_you"),
    mark: (members: NeedsYouRef[], kind: NeedsYouFeedback) =>
      invoke<string>("mark_needs_you", { members, kind }),
    restoreMark: (id: string) => invoke<void>("restore_needs_you_mark", { id }),
    history: () => invoke<NeedsYouHistory>("needs_you_history"),
    decideRule: ({ account_id, sender, subject }: NeedsYouPattern, decision: "apply" | "dismiss" | "remove") =>
      invoke<void>("decide_needs_you_rule", { accountId: account_id, sender, subject, decision }),
    list: () => invoke<NeedsYouItem[]>("list_needs_you").then(rows => applyCorrections(rows)),
    dismiss: (accountId: string, folder: string, uid: number) =>
      invoke<void>("dismiss_needs_you", { accountId, folder, uid }),
    // Collapsed rows stand for many messages; dismissing only the representative
    // would let the row return, represented by its next member.
    dismissGroup: (members: NeedsYouRef[]) =>
      invoke<string>("dismiss_needs_you_group", { members }),
    restoreGroup: (stamp: string) => invoke<void>("restore_needs_you_group", { stamp }),
    restorePromise: (id: number) => invoke<void>("restore_personal_promise", { id }),
    trackPromise: (sourceId: number, expected: string, remindAt: string) =>
      invoke<number>("track_personal_promise", { sourceId, expected, remindAt }),
  },
  nudges: {
    list: () => invoke<Nudge[]>("list_nudges"),
    // Dismissal is per-lane and per-thread: silencing "follow up?" says nothing
    // about whether they later write something you owe an answer to.
    dismiss: (accountId: string, threadKey: string, kind: NudgeKind) =>
      invoke<void>("dismiss_nudge", { accountId, threadKey, kind }),
  },
  categories: {
    getCounts: (accountId?: string | null, accountIds?: string[] | null) =>
      invoke<Record<string, number>>("get_category_counts", { accountId: accountId ?? null, accountIds: accountIds ?? null }),
    setCategory: (accountId: string, folder: string, uid: number, category: string) =>
      invoke<void>("set_message_category", { accountId, folder, uid, category }),
    setBatchCategory: (accountId: string, folder: string, uids: number[], category: string) =>
      invoke<void>("set_messages_category", { accountId, folder, uids, category }),
  },
  followup: {
    create: (
      accountId: string,
      sentMessageId: string,
      senderEmail: string,
      toEmail: string,
      subject: string | null,
      remindAt: string,
    ) =>
      invoke<number>("create_followup_reminder", {
        accountId,
        sentMessageId,
        senderEmail,
        toEmail,
        subject,
        remindAt,
      }),
    cancel: (id: number) =>
      invoke<void>("cancel_followup_reminder", { id }),
    dismiss: (id: number) =>
      invoke<void>("dismiss_followup_reminder", { id }),
    list: () =>
      invoke<FollowupReminder[]>("list_followup_reminders"),
  },
  tracking: {
    getConfig: () => invoke<TrackingConfig>("get_tracking_config"),
    setConfig: (config: TrackingConfig) =>
      invoke<void>("set_tracking_config", { config }),
    listPixels: (accountId?: string, page?: number) =>
      invoke<TrackingPixel[]>("list_tracking_pixels", { accountId: accountId ?? null, page: page ?? null }),
    getPixel: (pixelCode: string) =>
      invoke<TrackingPixel | null>("get_tracking_pixel", { pixelCode }),
    getPixelForMessage: (messageId: string) =>
      invoke<TrackingPixel | null>("get_tracking_pixel_for_message", { messageId }),
    syncEvents: () => invoke<void>("sync_tracking_events"),
    testConnection: () => invoke<boolean>("test_tracker_connection"),
  },
  templates: {
    list: (accountId?: string | null) =>
      invoke<EmailTemplate[]>("list_templates", { accountId: accountId ?? null }),
    create: (accountId: string | null, name: string, subject: string, htmlBody: string, plainBody?: string | null) =>
      invoke<number>("create_template", { accountId, name, subject, htmlBody, plainBody: plainBody ?? null }),
    update: (id: number, name: string, subject: string, htmlBody: string, plainBody?: string | null) =>
      invoke<void>("update_template", { id, name, subject, htmlBody, plainBody: plainBody ?? null }),
    delete: (id: number) =>
      invoke<void>("delete_template", { id }),
  },
  identities: {
    list: (accountId: string) =>
      invoke<Identity[]>("list_identities", { accountId }),
    /** Every address this account may send as, primary first. */
    listSendAs: (accountId: string) =>
      invoke<SendAsAddress[]>("list_send_as", { accountId }),
    /** The address a reply to this message should go out FROM — the send-as
     * the original was addressed to, or the account's own address. The match
     * runs in Rust so compose and the MCP cannot disagree about it. */
    replyFrom: (accountId: string, folder: string, uid: number) =>
      invoke<SendAsAddress>("reply_from_for_message", { accountId, folder, uid }),
    /** Same-domain addresses this account has received mail at and is not yet
     * configured to send as. Offered, never applied. */
    /** Remove a non-primary send-as (configured or found in Sent) and keep it
     * removed; adding it back undoes that. */
    removeSendAs: (accountId: string, email: string) =>
      invoke<void>("remove_send_as", { accountId, email }),
    suggestSendAs: (accountId: string) =>
      invoke<SendAsSuggestion[]>("suggest_send_as", { accountId }),
    create: (identity: Identity) =>
      invoke<number>("create_identity", { identity }),
    update: (identity: Identity) =>
      invoke<void>("update_identity", { identity }),
    delete: (id: number) =>
      invoke<void>("delete_identity", { id }),
  },
  signatures: {
    list: (accountId: string) =>
      invoke<SignatureAccountConfig>("list_signatures", { accountId }),
    upsert: (params: {
      id?: number | null;
      accountId: string;
      identityId?: number | null;
      name: string;
      html: string;
    }) =>
      invoke<SignaturePreset>("upsert_signature", {
        id: params.id ?? null,
        accountId: params.accountId,
        identityId: params.identityId ?? null,
        name: params.name,
        html: params.html,
      }),
    delete: (id: number) =>
      invoke<void>("delete_signature", { id }),
    setDefault: (params: {
      accountId: string;
      identityId: number;
      context: SignatureContext;
      signatureId: number | null;
      inherit?: boolean;
    }) =>
      invoke<void>("set_signature_default", {
        accountId: params.accountId,
        identityId: params.identityId,
        context: params.context,
        signatureId: params.signatureId,
        inherit: params.inherit ?? false,
      }),
    resolve: (accountId: string, fromEmail: string | null, context: SignatureContext) =>
      invoke<ResolvedSignatureResponse>("resolve_signature", {
        accountId,
        fromEmail,
        context,
      }),
  },
  calendar: {
    busyIntervals: (accountId: string, calendars: string[], start: string, end: string) =>
      invoke<{start:number; end:number}[]>("calendar_busy_intervals", {accountId,calendars,start,end}),
    getEvents: (accountId: string, folder: string, uid: number) =>
      invoke<CalendarEvent[]>("get_calendar_events", { accountId, folder, uid }),
    rsvp: (eventId: number, accountId: string, response: string) =>
      invoke<void>("rsvp_event", { eventId, accountId, response }),
    listUpcoming: (accountId?: string | null, limit?: number) =>
      invoke<CalendarEvent[]>("list_upcoming_events", { accountId: accountId ?? null, limit: limit ?? 10 }),
    listByRange: (rangeStart: string, rangeEnd: string, accountId?: string | null) =>
      invoke<CalendarEvent[]>("list_calendar_events_in_range", {
        accountId: accountId ?? null,
        rangeStart,
        rangeEnd,
      }),
    dismiss: (eventId: number) =>
      invoke<void>("dismiss_calendar_event", { eventId }),
    connect: (email: string) =>
      invoke<string>("start_calendar_oauth", { email }),
    connectionStatus: (accountId: string) =>
      invoke<boolean>("calendar_connection_status", { accountId }),
    listGoogleCalendars: (accountId: string) =>
      invoke<CalendarConnection>("list_google_calendars", { accountId }),
    create: (input: CalendarEventInput) =>
      invoke<unknown>("create_google_calendar_event", { input }),
    update: (eventId: number, update: CalendarEventUpdate) =>
      invoke<unknown>("update_google_calendar_event", { eventId, update }),
    // `notify` is required, not defaulted: this is one of the few calls that
    // puts real mail in other people's inboxes, so every caller has to have
    // asked a human first. The backend clamps it — a caller can always choose
    // silence, and can never force mail the cancellation rule would not send.
    delete: (eventId: number, notify: boolean) =>
      invoke<void>("delete_google_calendar_event", { eventId, notify }),
    sendInvites: (eventId: number) =>
      invoke<unknown>("send_google_calendar_invites", { eventId }),
    syncNow: (accountId: string) =>
      invoke<void>("sync_google_calendar_now", { accountId }),
    resolveConflict: (eventId: number, resolution: "mine" | "theirs") =>
      invoke<void>("resolve_google_calendar_conflict", { eventId, resolution }),
  },
  zoom: {
    status: () => invoke<ZoomStatus>("zoom_connection_status"),
    save: (credentials: SaveZoomCredentials) =>
      invoke<ZoomStatus>("save_zoom_credentials", { credentials }),
    clear: () => invoke<ZoomStatus>("clear_zoom_credentials"),
    test: () => invoke<string>("test_zoom_connection"),
  },
  rules: {
    list: () => invoke<MailRule[]>("list_mail_rules"),
    personal: () => invoke<PersonalRuleOverview>("personal_rules"),
    previewPersonal: (draft: PersonalRuleDraft) =>
      invoke<PersonalRulePreview>("preview_personal_rule", { draft }),
    activatePersonal: (draft: PersonalRuleDraft, reviewedIds: number[] | null) =>
      invoke<number>("activate_personal_rule", { draft, reviewedIds }),
    dismissPersonal: (draft: PersonalRuleDraft) =>
      invoke<void>("dismiss_personal_rule", { draft }),
    undoPersonal: (id: number) => invoke<number>("undo_personal_rule", { id }),
    create: (rule: MailRule) => invoke<number>("create_mail_rule", { rule }),
    update: (rule: MailRule) => invoke<void>("update_mail_rule", { rule }),
    delete: (id: number) => invoke<void>("delete_mail_rule", { id }),
    reclassifyAll: () =>
      invoke<ReclassifyResult>("reclassify_inbox_messages"),
  },
  claude: {
    /** Routed by Settings → Open sessions in (T3, Herdr or Ghostty). */
    openSession: (accountId: string, folderName: string, uid: number) =>
      invoke<SessionHandoff>("open_email_in_session", { accountId, folderName, uid }),
    getPrompt: (accountId: string, folderName: string, uid: number) =>
      invoke<string>("get_claude_prompt", { accountId, folderName, uid }),
    /** `cx-7k3qf2a · Dana: “Subject here”`, for Copy ID. Rejects for mail without an ID. */
    getEmailId: (accountId: string, folderName: string, uid: number) =>
      invoke<string>("get_email_id", { accountId, folderName, uid }),
    listRepos: () => invoke<ClaudeRepo[]>("list_claude_repos"),
    setRepo: (key: ClaudeRepoKey, repoPath: string) =>
      invoke<ClaudeRepo>("set_claude_repo", { key, repoPath }),
    clearRepo: (key: ClaudeRepoKey) => invoke<void>("clear_claude_repo", { key }),
  },
  chat: {
    start: (seed: ChatSeed | null, model: string | null) =>
      invoke<ChatStarted>("chat_start", { seed, model }),
    /** `images` are data URLs; Rust re-checks type and size from the bytes. */
    send: (text: string, images: string[] = []) => invoke<void>("chat_send", { text, images }),
    answerPermission: (requestId: string, allow: boolean, remember: boolean) =>
      invoke<void>("chat_answer_permission", { requestId, allow, remember }),
    interrupt: () => invoke<void>("chat_interrupt"),
    stop: () => invoke<void>("chat_stop"),
    continueInTerminal: () => invoke<void>("chat_continue_in_terminal"),
  },
  inboxGroups: {
    list: () => invoke<InboxGroup[]>("list_inbox_groups"),
    create: (name: string, color: string, icon: string, rules: { field: string; operator: string; value: string }[], accountIds: string[]) =>
      invoke<number>("create_inbox_group", { name, color, icon, rules, accountIds }),
    update: (id: number, name: string, color: string, icon: string, rules: { field: string; operator: string; value: string }[], accountIds: string[]) =>
      invoke<void>("update_inbox_group", { id, name, color, icon, rules, accountIds }),
    delete: (id: number) => invoke<void>("delete_inbox_group", { id }),
    fetchMessages: (groupId: number, page: number, pageSize: number, unreadOnly?: boolean) =>
      invoke<MessagePage>("fetch_inbox_group_messages", {
        groupId,
        page,
        pageSize,
        unreadOnly: unreadOnly ?? null,
      }),
  },
  imageTrust: {
    policy: (accountId: string, folder: string, uid: number) =>
      invoke<ImagePolicy>("get_message_image_policy", { accountId, folder, uid }),
    isTrusted: (senderEmail: string) =>
      invoke<boolean>("is_image_sender_trusted", { senderEmail }),
    trust: (senderEmail: string) =>
      invoke<void>("trust_image_sender", { senderEmail }),
    untrust: (senderEmail: string) =>
      invoke<void>("untrust_image_sender", { senderEmail }),
    list: () => invoke<string[]>("list_trusted_image_senders"),
  },
  images: {
    saveToPath: (src: string, destPath: string) =>
      invoke<void>("save_image_to_path", { src, destPath }),
    copyToClipboard: (src: string) =>
      invoke<void>("copy_image_to_clipboard", { src }),
  },
  system: {
    getShowInMenuBar: () => invoke<boolean>("get_show_in_menu_bar"),
    setShowInMenuBar: (visible: boolean) => invoke<void>("set_show_in_menu_bar", { visible }),
    /** Categories that pop a macOS notification. Default: ["primary"]. */
    getSessionHarness: () => invoke<SessionHarness>("get_session_harness"),
    setSessionHarness: (harness: SessionHarness) =>
      invoke<SessionHarness>("set_session_harness", { harness }),
    getAgentModeConfig: () => invoke<AgentModeConfig>("get_agent_mode_config"),
    setAgentModeConfig: (config: AgentModeConfig) =>
      invoke<AgentModeConfig>("set_agent_mode_config", { config }),
    listAgentModeRuns: () => invoke<AgentModeActivity | null>("list_agent_mode_runs"),
    openAgentSessionUrl: (sessionUrl: string) =>
      invoke<void>("open_agent_session_url", { sessionUrl }),
    getNotifyCategories: () => invoke<EmailCategory[]>("get_notify_categories"),
    /** Resolves to the list as saved (validated, in display order). */
    setNotifyCategories: (categories: EmailCategory[]) =>
      invoke<EmailCategory[]>("set_notify_categories", { categories }),
    /** The SSH target whose Herdr takes Session handoffs; empty is this Mac. */
    getHerdrHost: () => invoke<string>("get_herdr_host"),
    /** Resolves to the value as saved, trimmed. */
    setHerdrHost: (host: string) => invoke<string>("set_herdr_host", { host }),
    /** Request that CXMail become the default `mailto:` handler. Resolves to
     * whether Launch Services accepted — NOT a guarantee it silently applied
     * (macOS may show a confirmation prompt). */
    setAsDefaultMailClient: () => invoke<boolean>("set_as_default_mail_client"),
    isDefaultMailClient: () => invoke<boolean>("is_default_mail_client"),
    /** Record a frontend failure in the Rust log. Release builds have no
     * DevTools, so `console.warn` is invisible in production — use this for
     * anything a user would file a bug about. Never rejects. */
    logClientError: (scope: string, message: string) =>
      invoke<void>("log_client_error", { scope, message }).catch(() => {}),
  },
  appearance: {
    /** Pin AppKit's `NSApp.appearance`. The web layer cannot reach native
     * chrome (NSMenu, sheets, scrollbars), so the theme toggle has to say it
     * twice: once in CSS, once here. See `appearance_macos` on the Rust side.
     *
     * `null` means the `system` preference: stop pinning, follow macOS. It is
     * not the same as sending the resolved value — a pinned appearance is also
     * what the webview reads `prefers-color-scheme` from, so pinning would
     * freeze the frontend's system-change listener. */
    setNative: (dark: boolean | null) => invoke<void>("set_native_appearance", { dark }),
  },
  glass: {
    /** Turn the window's desktop blur on or off (`glass_macos` on the Rust side).
     *
     * The RGB triple is the theme's base colour and is sent on BOTH edges:
     * turning glass off has to repaint the window opaque in something, and the
     * place that colour is authoritative is `globals.css`. Passing it from here
     * rather than hardcoding it in Rust is what stops the two drifting the next
     * time a theme token moves. */
    set: (enabled: boolean, radius: number, rgb: readonly [number, number, number]) =>
      invoke<void>("set_window_glass", { enabled, radius, r: rgb[0], g: rgb[1], b: rgb[2] }),
    /** Change only the radius, for the transparency slider. Separate from
     * `set` so a drag doesn't re-run the window setup on every step. */
    setRadius: (radius: number) => invoke<void>("set_blur_radius", { radius }),
    /** Is macOS's Reduce Transparency on? Read at hydrate; changes after that
     * arrive as a `reduce-transparency-changed` event. */
    reduceTransparency: () => invoke<boolean>("get_reduce_transparency"),
  },
  vaultLook: {
    /** Ask Onyx for the Obsidian vault's palette (`commands::vault_look`).
     * Resolves `null` whenever Onyx has none to give — not running, never
     * synced, or its own "Match vault appearance" off. Rejects only for an
     * address that is not this Mac. Typed `unknown` on purpose: the result is
     * run through `parseVaultPalette` before anything uses it. */
    fetch: (url: string) => invoke<unknown>("fetch_vault_look", { url }),
  },
  quickAsk: {
    publishSelection: (selection: {
      account_id: string | null;
      folder: string | null;
      uid: number | null;
      composing: boolean;
      view: string;
    }) => invoke<void>("publish_quickask_selection", { selection }),
  },
  campaigns: {
    host: () => invoke<CampaignHost>("get_campaign_host"),
    /** Prepared wording waiting for review, or null when there is none to review. */
    change: (campaignId: string) =>
      invoke<CampaignChange | null>("get_campaign_change", { campaignId }),
    approveChange: (campaignId: string, reviewSha256: string, stepsSha256: string, listSha256: string, termsSha256: string) =>
      invoke<void>("approve_campaign_change", { campaignId, reviewSha256, stepsSha256, listSha256, termsSha256 }),
    replyContext: (campaignId: string, recipientId: number) =>
      invoke<CampaignReplyContext>("campaign_reply_context", { campaignId, recipientId }),
    planFile: (campaignId: string) => invoke<string | null>("campaign_plan_file", {campaignId}),
    stage: (plan: ExperimentPlan, stepsSha256: string, listSha256: string) =>
      invoke<void>("stage_campaign_experiment", {plan, stepsSha256, listSha256}),
    outcome: (campaignId: string, recipientId: number, kind: string, value: string) =>
      invoke<void>("record_campaign_outcome", {campaignId, recipientId, kind, value}),
    list: (statusFilter?: string | null) =>
      invoke<CampaignSummary[]>("list_campaigns", { statusFilter: statusFilter ?? null }),
    detail: (campaignId: string) =>
      invoke<CampaignDetail>("get_campaign_detail", { campaignId }),
    summary: () => invoke<CampaignSidebarSummary>("get_campaign_sidebar_summary"),
    preview: (campaignId: string, sampleCount = 3) =>
      invoke<CampaignPreview>("preview_campaign", { campaignId, sampleCount }),
    create: (input: CreateCampaignInput) =>
      invoke<CampaignDetail>("create_campaign", { input }),
    update: (campaignId: string, input: UpdateCampaignInput) =>
      invoke<CampaignDetail>("update_campaign", { campaignId, input }),
    addRecipients: (campaignId: string, recipients: RecipientInput[]) =>
      invoke<AddRecipientsResult>("add_campaign_recipients", { campaignId, recipients }),
    removeRecipients: (campaignId: string, emails: string[]) =>
      invoke<number>("remove_campaign_recipients", { campaignId, emails }),
    approve: (campaignId: string, stepsSha256: string, listSha256: string, termsSha256: string, reviewSha256?: string) =>
      invoke<CampaignApproval>("approve_campaign", {
        campaignId, stepsSha256, listSha256, termsSha256, reviewSha256: reviewSha256 ?? null,
      }),
    /** Sends one email the check held, bound to the words shown. */
    sendAnyway: (campaignId: string, recipientId: number, contentSha256: string) =>
      invoke<CampaignDetail>("allow_held_campaign_email", { campaignId, recipientId, contentSha256 }),
    openEmail: (campaignId: string, recipientId: number) =>
      invoke<CampaignEmail>("open_campaign_email", { campaignId, recipientId }),
    /** A person's edit of one email. On an approved campaign it approves those words. */
    saveEmail: (input: SaveCampaignEmail) => invoke<CampaignEmail>("save_campaign_email", { input }),
    discardEdit: (campaignId: string, recipientId: number, revision: string) =>
      invoke<CampaignEmail>("discard_campaign_edit", { campaignId, recipientId, revision }),
    /** This person gets nothing from the campaign, and no agent can add them back. */
    leaveOut: (campaignId: string, recipientId: number, revision: string) =>
      invoke<CampaignEmail>("leave_out_campaign_recipient", { campaignId, recipientId, revision }),
    resume: (campaignId: string, stepsSha256: string, listSha256: string, termsSha256: string) =>
      invoke<CampaignDetail>("resume_campaign", { campaignId, stepsSha256, listSha256, termsSha256 }),
    pause: (campaignId: string, reason?: string | null) =>
      invoke<CampaignDetail>("pause_campaign", { campaignId, reason: reason ?? null }),
    stop: (campaignId: string) =>
      invoke<CampaignDetail>("stop_campaign", { campaignId }),
    /** Deletes a campaign that never sent anything; returns its last summary. */
    delete: (campaignId: string) =>
      invoke<CampaignSummary>("delete_campaign", { campaignId }),
    /** Sets, moves or clears (null) the planned start date, YYYY-MM-DD local. */
    setStartDate: (campaignId: string, startDate: string | null) =>
      invoke<CampaignDetail>("set_campaign_start_date", { campaignId, startDate }),
    /** Prints or hides the postal address line in this campaign's emails. */
    setShowPostalAddress: (campaignId: string, show: boolean) =>
      invoke<CampaignDetail>("set_campaign_show_postal_address", { campaignId, show }),
    setAccountCampaignSender: (accountId: string, enabled: boolean) =>
      invoke<number>("set_account_campaign_sender", { accountId, enabled }),
    getProtectedSenderDomains: () => invoke<string>("get_campaign_protected_sender_domains"),
    setProtectedSenderDomains: (domains: string) =>
      invoke<string>("set_campaign_protected_sender_domains", { domains }),
    getPostalAddress: () => invoke<string | null>("get_campaign_postal_address"),
    setPostalAddress: (address: string) =>
      invoke<void>("set_campaign_postal_address", { address }),
    listSuppressions: (query?: string | null) =>
      invoke<Suppression[]>("list_suppressions", { query: query ?? null }),
    addSuppression: (target: string, reason?: string | null) =>
      invoke<Suppression>("add_suppression", { target, reason: reason ?? null }),
    removeSuppression: (id: number) => invoke<boolean>("remove_suppression", { id }),
  },
} as const;
