import { useState, useRef, useEffect } from "react";
import { VoiceScope } from "@/components/shared/WritingVoice";
import {
  Sparkles,
  Wand2,
  Briefcase,
  Coffee,
  Heart,
  Scissors,
  AlignLeft,
  PenLine,
  SpellCheck,
  ChevronRight,
  ShieldCheck,
  MessageSquarePlus,
} from "lucide-react";
import type { Editor } from "@tiptap/react";
import type { AssistLaunch } from "./AIAssistPanel";

interface AIWritingMenuProps {
  editor: Editor;
  /** Pass these to enable "Draft reply" — requires the original email context */
  replyContext?: {
    accountId: string;
    folder: string;
    uid: number;
  };
  /** Active account for compose-mode drafting (no-op when undefined). */
  accountId?: string;
  /** First recipient address from the To field. Used to load the recipient voice profile. */
  firstRecipientEmail?: string;
  /** "compose" enables the "Draft for me" action; "reply" hides it. */
  composeMode?: "reply" | "compose";
  /** Review every generated change against the selection frozen at launch. */
  onOpenAssist: (launch: AssistLaunch) => void;
  /** Findings from the last review, for the Validate badge. */
  reviewCount?: number;
}

const TONE_OPTIONS = [
  { label: "Professional", value: "professional", icon: Briefcase },
  { label: "Casual", value: "casual", icon: Coffee },
  { label: "Friendly", value: "friendly and warm", icon: Heart },
  { label: "Concise", value: "concise and direct — shorten significantly while keeping the key points", icon: Scissors },
  { label: "Detailed", value: "detailed and thorough — expand on the points", icon: AlignLeft },
] as const;

export default function AIWritingMenu({
  editor,
  replyContext,
  accountId,
  firstRecipientEmail,
  composeMode = "reply",
  onOpenAssist,
  reviewCount,
}: AIWritingMenuProps) {
  const [isOpen, setIsOpen] = useState(false);
  const [voiceOpen, setVoiceOpen] = useState(false);
  const [showToneSubmenu, setShowToneSubmenu] = useState(false);
  const menuRef = useRef<HTMLDivElement>(null);
  const session = useRef(0);

  const showDraftForMe = composeMode === "compose" && !!accountId && !!firstRecipientEmail;

  const launch = (l: AssistLaunch) => {
    closeMenu();
    onOpenAssist({ ...l, session: ++session.current });
  };

  // Close on outside click
  useEffect(() => {
    if (!isOpen) return;
    const handleClick = (e: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) {
        closeMenu();
      }
    };
    document.addEventListener("mousedown", handleClick);
    return () => document.removeEventListener("mousedown", handleClick);
  }, [isOpen]);

  const closeMenu = () => {
    setIsOpen(false);
    setShowToneSubmenu(false);
    setVoiceOpen(false);
  };

  const handleToneAdjust = (tone: string) => launch({
    mode: "chat", chat: { kind: "tone", instruction: tone, autoRun: true },
  });
  const handleProofread = () => launch({
    mode: "chat", chat: { kind: "proofread", instruction: "Fix spelling and grammar", autoRun: true },
  });

  return (
    <div className="relative" ref={menuRef}>
      <button
        onClick={() => isOpen ? closeMenu() : setIsOpen(true)}
        disabled={editor.isDestroyed}
        className="flex items-center gap-1 rounded p-1.5 text-ai hover:bg-surface hover:text-ai transition-colors disabled:opacity-50"
        title="AI Writing Assist"
      >
        <Sparkles className="h-4 w-4" />
      </button>

      {isOpen && voiceOpen && accountId && (
        <div className="absolute right-0 top-full z-50 mt-1 max-h-[min(360px,50vh)] w-72 overflow-auto rounded-lg border border-border bg-base-solid p-3 shadow-xl">
          <button type="button" className="mb-2 text-xs text-accent" onClick={() => setVoiceOpen(false)}>‹ Writing Assist</button>
          <VoiceScope key={JSON.stringify([accountId,firstRecipientEmail])} accountId={accountId}
            recipient={firstRecipientEmail?.trim().toLowerCase() ?? ""}/>
        </div>
      )}

      {isOpen && !voiceOpen && (
        <div className="absolute left-0 top-full z-50 mt-1 w-56 rounded-lg border border-border bg-base-solid p-1 shadow-xl">
          <div className="px-2 py-1.5 text-xs font-medium text-content-muted">
            AI Writing
          </div>

          {accountId && (
            <button type="button" onClick={() => setVoiceOpen(true)}
              className="flex w-full items-center justify-between gap-1 rounded-md px-2 pb-1.5 text-left text-xs text-accent hover:bg-surface">
              Writing voice
              <span className="min-w-0 flex-1 truncate text-right text-content-muted">{firstRecipientEmail || "Account"}</span>
              <ChevronRight className="h-3 w-3 shrink-0" />
            </button>
          )}

          {/* Validate — first, because checking is cheaper than rewriting */}
          <button
            onClick={() => launch({ mode: "review" })}
            disabled={editor.isDestroyed}
            className="flex w-full items-center gap-2 rounded-md px-2 py-2 text-sm text-content hover:bg-surface disabled:opacity-50"
          >
            <ShieldCheck className="h-4 w-4 text-ai" />
            Validate
            {reviewCount !== undefined && reviewCount > 0 && (
              <span className="ml-auto flex h-4 min-w-4 items-center justify-center rounded-full bg-warning/20 px-1 text-[10px] font-semibold text-warning">
                {reviewCount}
              </span>
            )}
          </button>

          <div className="my-1 border-t border-border-subtle" />

          {/* Draft for me — fresh compose path */}
          {showDraftForMe && (
            <button
              onClick={() =>
                launch({
                  mode: "chat",
                  chat: { kind: "draft", instruction: "", autoRun: false },
                })
              }
              disabled={editor.isDestroyed}
              className="flex w-full items-center gap-2 rounded-md px-2 py-2 text-sm text-content-secondary hover:bg-surface hover:text-content disabled:opacity-50"
            >
              <MessageSquarePlus className="h-4 w-4 text-content-muted" />
              Draft for me
            </button>
          )}

          {/* Draft Reply — only when replying */}
          {replyContext && (
            <button
              onClick={() =>
                launch({
                  mode: "chat",
                  chat: { kind: "reply", instruction: "", autoRun: true },
                })
              }
              disabled={editor.isDestroyed}
              className="flex w-full items-center gap-2 rounded-md px-2 py-2 text-sm text-content-secondary hover:bg-surface hover:text-content disabled:opacity-50"
            >
              <MessageSquarePlus className="h-4 w-4 text-content-muted" />
              Draft Reply
            </button>
          )}

          {/* Tone Adjust submenu */}
          <div
            className="relative"
            onMouseEnter={() => setShowToneSubmenu(true)}
            onMouseLeave={() => setShowToneSubmenu(false)}
          >
            <button aria-expanded={showToneSubmenu} onClick={() => setShowToneSubmenu(true)} disabled={editor.isDestroyed} className="flex w-full items-center gap-2 rounded-md px-2 py-2 text-sm text-content-secondary hover:bg-surface hover:text-content disabled:opacity-50">
              <Wand2 className="h-4 w-4 text-content-muted" />
              Adjust Tone
              <ChevronRight className="ml-auto h-3.5 w-3.5 text-content-faint" />
            </button>
            {showToneSubmenu && (
              <div className="absolute right-full top-0 z-50 w-48 rounded-lg border border-border bg-base-solid p-1 shadow-xl">
                {TONE_OPTIONS.map(({ label, value, icon: Icon }) => (
                  <button
                    key={value}
                    onClick={() => handleToneAdjust(value)}
                    disabled={editor.isDestroyed}
                    className="flex w-full items-center gap-2 rounded-md px-2 py-2 text-sm text-content-secondary hover:bg-surface hover:text-content disabled:opacity-50"
                  >
                    <Icon className="h-4 w-4 text-content-muted" />
                    {label}
                  </button>
                ))}
              </div>
            )}
          </div>

          {/* Custom Rewrite — opens the panel so the result can be read and refined */}
          <button
            onClick={() =>
              launch({
                mode: "chat",
                chat: { kind: "rewrite", instruction: "", autoRun: false },
              })
            }
            disabled={editor.isDestroyed}
            className="flex w-full items-center gap-2 rounded-md px-2 py-2 text-sm text-content-secondary hover:bg-surface hover:text-content disabled:opacity-50"
          >
            <PenLine className="h-4 w-4 text-content-muted" />
            Rewrite with Instructions
          </button>

          {/* Fix Spelling & Grammar — one-shot proofread of selection or full draft */}
          <button
            onClick={handleProofread}
            disabled={editor.isDestroyed}
            className="flex w-full items-center gap-2 rounded-md px-2 py-2 text-sm text-content-secondary hover:bg-surface hover:text-content disabled:opacity-50"
          >
            <SpellCheck className="h-4 w-4 text-content-muted" />
            Fix Spelling & Grammar
          </button>
        </div>
      )}
    </div>
  );
}
