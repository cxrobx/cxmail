import { create } from "zustand";

/** An edit somebody is typing. It outlives the screen, and approving waits for it. */
interface Draft {
  campaign: string;
  recipient: number;
  /** The email's revision when typing began. Another one means it changed since. */
  seen: string;
  text: Record<string, string>;
}
interface EmailDrafts {
  drafts: Draft[];
  keep: (draft: Draft) => void;
  drop: (campaign: string, recipient: number) => void;
  /** `text` was saved. Anything typed since stays, on top of what the save made. */
  saved: (campaign: string, recipient: number, text: Record<string, string>, seen: string) => void;
}

const others = (drafts: Draft[], campaign: string, recipient: number) =>
  drafts.filter((d) => d.campaign !== campaign || d.recipient !== recipient);

export const useEmailDrafts = create<EmailDrafts>((set) => ({
  drafts: [],
  keep: (draft) => set((s) => ({ drafts: [...others(s.drafts, draft.campaign, draft.recipient), draft] })),
  drop: (campaign, recipient) =>
    set((s) =>
      s.drafts.some((d) => d.campaign === campaign && d.recipient === recipient)
        ? { drafts: others(s.drafts, campaign, recipient) }
        : s,
    ),
  saved: (campaign, recipient, text, seen) =>
    set((s) => {
      const now = s.drafts.find((d) => d.campaign === campaign && d.recipient === recipient);
      if (!now) return s;
      const rest = others(s.drafts, campaign, recipient);
      const same = Object.keys(now.text).every((k) => now.text[k] === text[k]);
      return { drafts: same ? rest : [...rest, { ...now, seen }] };
    }),
}));
