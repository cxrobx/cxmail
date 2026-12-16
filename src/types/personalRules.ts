import type { EmailCategory } from "./email";

export interface RulePattern {
  account_id: string;
  sender: string;
  target: Exclude<EmailCategory, "junk"> | "snooze";
}
export interface PersonalRuleDraft {
  pattern: RulePattern;
  skip_starred: boolean;
  skip_files: boolean;
}
export interface PersonalRuleOverview {
  proposals: { pattern: RulePattern; account: string; examples: number }[];
  history: (PersonalRuleDraft & {
    id: number;
    account: string;
    state: "active" | "undone";
    changes: number;
  })[];
}
export interface PersonalRulePreview {
  /** Empty for a large set. Approval then applies only to future messages. */
  ids: number[];
  count: number;
  examples: string[];
}
