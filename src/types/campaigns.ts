export type CampaignStatus =
  | "draft"
  | "approved"
  | "sending"
  | "paused"
  | "completed"
  | "stopped";

export type RecipientStatus =
  | "pending"
  | "active"
  | "replied"
  | "bounced"
  | "unsubscribed"
  | "excluded"
  | "done";

export interface CampaignStep {
  id: number;
  campaign_id: string;
  step_order: number;
  subject_template: string | null;
  body_template: string;
  delay_days: number;
  delay_seconds_override: number | null;
}

export interface CampaignRecipient {
  id: number;
  campaign_id: string;
  email: string;
  slots: Record<string, string>;
  status: RecipientStatus | string;
  exclude_reason: string | null;
  current_step?: number;
  steps_sent?: number;
  approved_at: string | null;
  reply_account_id: string | null;
  reply_folder_name: string | null;
  reply_message_uid: number | null;
  reply_thread_root_id: string | null;
  created_at: string;
  updated_at: string;
}

export interface CampaignApproval {
  id: number;
  campaign_id: string;
  steps_sha256: string;
  list_sha256: string;
  account_id: string;
  daily_cap: number;
  min_gap_seconds: number;
  max_gap_seconds: number;
  window_days: string;
  window_start_hour: number;
  window_end_hour: number;
  expires_at: string;
  approver_surface: "desktop" | "remote" | string;
  approval_kind: "initial" | "reapproval" | "delta" | string;
  recipient_count: number;
  created_at: string;
  /** The start date the person saw when approving (null = as soon as approved). */
  start_date?: string | null;
}

export interface CampaignEvent {
  id: number;
  campaign_id: string;
  event_type: string;
  actor: string;
  detail: Record<string, unknown>;
  created_at: string;
}

/** Mirrors `CampaignCounts` in `cxmail-db/src/db/campaigns.rs` field for field. */
export interface CampaignCounts {
  total_recipients: number;
  eligible: number;
  pending: number;
  active: number;
  replied: number;
  bounced: number;
  unsubscribed: number;
  excluded: number;
  done: number;
  sends_sent: number;
  sends_unknown: number;
  sends_failed: number;
  sends_today_campaign: number;
  sends_today_account: number;
  delta_new_recipients: number;
  /** Every send row in any status. Zero means the campaign never sent anything. */
  sends_total: number;
}

export interface CampaignSummary {
  id: string;
  name: string;
  account_id: string;
  sender_email: string;
  sender_is_campaign_account: boolean;
  status: CampaignStatus | string;
  slots: string[];
  daily_cap: number;
  min_gap_seconds: number;
  max_gap_seconds: number;
  window_days: string;
  window_start_hour: number;
  window_end_hour: number;
  approval_ttl_days: number;
  needs_reapproval: boolean;
  reapproval_kind: string | null;
  pause_reason: string | null;
  created_by: string;
  created_at: string;
  updated_at: string;
  step_count: number;
  counts: CampaignCounts;
  next_send_at: string | null;
  latest_approval: CampaignApproval | null;
  /** Local calendar day (YYYY-MM-DD) sending may begin; null = as soon as approved. */
  start_date?: string | null;
  /** Approved but waiting for its start date. A label on the status, not a status. */
  scheduled?: boolean;
  /** Emails print the postal address. Missing from an older Mac, which always prints it. */
  show_postal_address?: boolean;
  /** Emails that wait for a person to decide on a suggested edit. */
  edits_waiting?: number;
}

export interface CampaignReplyContext {
  account: string;
  folder: string;
  uid: number;
  message_id: string | null;
  from_email: string;
  subject: string;
  date: string;
  text: string;
  status: "replied" | "unsubscribed";
  can_reply: boolean;
  direct: boolean;
  step: {position: number; subject: string; text: string | null; sent_at: string} | null;
}

/** One email the owner's check did not simply pass. */
export interface CheckedEmail {
  recipient_id: number;
  email: string;
  subject: string;
  state: "held" | "unchecked" | "allowed" | string;
  reasons: string[];
  content_sha256: string;
  can_allow: boolean;
}

/** Absent when this install doesn't use the email check. */
export interface EmailCheck {
  passed: number;
  held: number;
  unchecked: number;
  allowed: number;
  checked_at: string | null;
  emails: CheckedEmail[];
}

/** What the check said about one exact wording. */
export type WordsCheck = Pick<CheckedEmail, "state" | "reasons">;

/** An edit an agent suggested to one person's email. */
export interface SuggestedEdit {
  recipient_id: number;
  email: string;
  /** Empty once the email changed under it. */
  subject: string;
  created_at: string;
  /** Why the agent suggested it. Missing on older suggestions. */
  reason?: string | null;
  stale: boolean;
  check: WordsCheck | null;
}

/** One person's email, ready to edit. Mirrors `Editor` in `campaigns/edits.rs`. */
export interface CampaignEmail {
  campaign_id: string;
  campaign_name: string;
  recipient_id: number;
  email: string;
  /** Saving approves these words for this person, because the campaign is approved. */
  approved: boolean;
  /** Why it can't be edited, ready to show. */
  blocked: string | null;
  parts: { name: string; value: string; single_line: boolean }[];
  /** `subject` null: a reply to the first email. Placeholders name `parts`. */
  steps: { step_order: number; subject: string | null; body: string }[];
  /** The signature, the "no thanks" line and any postal address. Missing from an older Mac. */
  ending?: string;
  content_sha256: string;
  /** Everything on this screen, for a save or a discard to give back. */
  revision: string;
  check: WordsCheck | null;
  suggestion: {
    parts: Record<string, string>;
    suggested_by: string;
    created_at: string;
    reason?: string | null;
    /** Written for an older version of the email, so it can only be discarded. */
    stale: boolean;
    check: WordsCheck | null;
  } | null;
}

export interface SaveCampaignEmail {
  campaign_id: string;
  recipient_id: number;
  revision: string;
  parts: Record<string, string>;
}

export interface CampaignDetail {
  performance?: Performance;
  edits?: SuggestedEdit[];
  email_check?: EmailCheck | null;
  /** First subject by recipient id, when a plan wrote each email. */
  subjects?: Record<string, string>;
  summary: CampaignSummary;
  steps: CampaignStep[];
  recipients: CampaignRecipient[];
  events: CampaignEvent[];
  steps_sha256: string;
  list_sha256: string;
  /** The schedule, the sender and where it stands. Missing from an older Mac. */
  terms_sha256?: string;
}

export interface CampaignSidebarSummary {
  needs_approval: number;
  paused_stop_rule: number;
  sending: number;
  total: number;
}

export interface RenderedSampleStep {
  step_order: number;
  delay_days: number;
  subject: string;
  body_plain: string;
  body_html: string | null;
  list_unsubscribe: string;
  threaded_reply: boolean;
}

export interface RenderedSample {
  label: string;
  email: string;
  slots: Record<string, string>;
  is_delta_new: boolean;
  steps: RenderedSampleStep[];
}

export interface ExclusionGroup {
  reason: string;
  count: number;
  emails: string[];
}

export interface CampaignPreview {
  forecast?: SendForecast;
  email_check?: EmailCheck | null;
  campaign_id: string;
  campaign_name: string;
  status: string;
  sender_account_id: string;
  sender_email: string;
  sender_display_name: string | null;
  sender_is_campaign_account: boolean;
  postal_address: string | null;
  show_postal_address?: boolean;
  steps: CampaignStep[];
  samples: RenderedSample[];
  eligible_count: number;
  delta_new_count: number;
  previously_approved_count: number;
  excluded_total: number;
  exclusions: ExclusionGroup[];
  daily_cap: number;
  sends_today_account: number;
  min_gap_seconds: number;
  max_gap_seconds: number;
  window_days: string;
  window_start_hour: number;
  window_end_hour: number;
  approval_ttl_days: number;
  estimated_expiry: string;
  start_date?: string | null;
  steps_sha256: string;
  list_sha256: string;
  /** The schedule, the sender and where it stands. Missing from an older Mac. */
  terms_sha256?: string;
  needs_reapproval: boolean;
  reapproval_kind: string | null;
  blockers: string[];
  /** Set when a plan is applied: approval through the other Mac must send it back. */
  review_sha256?: string | null;
}

/** Where campaigns run. `remote` means another Mac, reached through CXMail Remote. */
export interface CampaignHost {
  remote: boolean;
  name: string;
}

/** Prepared wording for the people a campaign hasn't emailed yet (`campaign_plan.py`). */
export interface CampaignPlan {
  campaign_id: string;
  review_sha256: string;
  /** Already applied and waiting for approval, so ordinary approval covers it. */
  staged: boolean;
  sender_name: string;
  delay_days: number;
  /** People already emailed, who stay on their current sequence. */
  continuing: number;
  assignments: {
    id: number;
    email: string;
    variant: string;
    timezone: string;
    district?: string | null;
    subject: string;
    opener: string;
    followup: string;
    followup_subject: string;
  }[];
}

export interface CampaignChange {
  campaign_id: string;
  plan: CampaignPlan;
  preview: CampaignPreview;
}

export interface Suppression {
  id: number;
  pattern: string;
  kind: "address" | "domain" | string;
  source: "unsubscribe" | "bounce" | "manual" | "agent" | string;
  reason: string | null;
  created_at: string;
}

export interface StepInput {
  step_order: number;
  subject_template: string | null;
  body_template: string;
  delay_days: number;
  delay_seconds_override?: number | null;
}

export interface CreateCampaignInput {
  name: string;
  account_id: string;
  slots: string[];
  steps: StepInput[];
  daily_cap?: number | null;
  min_gap_seconds?: number | null;
  max_gap_seconds?: number | null;
  window_days?: string | null;
  window_start_hour?: number | null;
  window_end_hour?: number | null;
  approval_ttl_days?: number | null;
  start_date?: string | null;
}

export interface UpdateCampaignInput {
  name?: string | null;
  slots?: string[] | null;
  steps?: StepInput[] | null;
  daily_cap?: number | null;
  min_gap_seconds?: number | null;
  max_gap_seconds?: number | null;
  window_days?: string | null;
  window_start_hour?: number | null;
  window_end_hour?: number | null;
  approval_ttl_days?: number | null;
}

export interface RecipientInput {
  email: string;
  slots: Record<string, string>;
}

export interface AddRecipientsResult {
  added: number;
  excluded: { email: string; reason: string }[];
  triggered_reapproval: boolean;
  list_sha256: string;
}

export interface SendForecast {
  remaining: number;
  before_expiry: number;
  finish: string | null;
  expiry: string;
  sharing: number;
  scheduled: number;
  grouped: number;
  next: string | null;
}
export interface ExperimentPlan {
  campaign_id: string;
  sender_name: string;
  assignments: Record<string, {
    variant: string;
    subject: string;
    opener: string;
    followup: string;
    timezone: string;
    district: string | null;
  }>;
}
export interface Performance {
  variants: Record<string, Record<string, number>>;
  replies: Record<string, string>;
  outcomes: Record<string, string[]>;
  assignments: Record<string, string>;
  health: string | null;
  forecast: SendForecast;
}
