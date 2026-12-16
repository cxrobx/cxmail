import { captureReview, checkReview } from "@/lib/threadReview";
import { useEffect, useRef, useState } from "react";
import { api } from "@/lib/tauri";
import { openMessageWindow } from "@/lib/openMessageWindow";
import { useChatStore } from "@/stores/chatStore";
import { useMailStore } from "@/stores/mailStore";
import type { MessageDetail, MessageSummary } from "@/types/email";
import MeetingTimes from "./MeetingTimes";
import AISummary from "./AISummary";
import SmartReplies from "./SmartReplies";

const button =
  "rounded-md px-2 py-1 text-xs font-medium text-accent hover:bg-elevated disabled:opacity-50";
type Source = { row: MessageSummary; quote: string };
interface Props {
  detail: MessageDetail;
  accountId: string;
  folder: string;
  self: string[];
  root?: string | null;
  members: MessageSummary[] | null;
  onReply: (text: string) => void;
  tools: boolean;
}

/** Show actual text from each revision. No generated quote and no need to
 * reveal any correspondence to a model to see the change. */
export function sinceReply(rows: MessageSummary[], self: string[]) {
  const own = new Set(self.map((address) => address.toLowerCase()));
  const sorted = [...rows].sort(
    (a, b) => Date.parse(b.date) - Date.parse(a.date),
  );
  const last = sorted.findIndex((row) =>
    own.has(row.from_email?.toLowerCase() ?? ""),
  );
  if (last < 1) return [];
  const before = sorted
    .slice(last + 1)
    .find((row) => !own.has(row.from_email?.toLowerCase() ?? ""));
  return [
    ...sorted.slice(0, Math.min(last, 4)),
    sorted[last],
    ...(before ? [before] : []),
  ];
}

export default function ReaderContext({
  detail,
  accountId,
  folder,
  self,
  members,
  onReply,
  tools,
  root,
}: Props) {
  const [panel, setPanel] = useState<"changes" | "times" | "chat" | null>(null);
  const [sources, setSources] = useState<Source[]>([]);
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(false);
  const request = useRef(0);
  useEffect(
    () => () => {
      request.current++;
    },
    [],
  );
  const text = (detail.plain_text || "")
    .split(/\n(?:>|On .+ wrote:|From: )/)[0]
    .trim();
  const meeting =
    /\b(available|availability|find a time|meet(?:ing)?|what time|schedule|free (?:on|to|at)|quick call|calendar)\b/i.test(
      text,
    );
  const needsYou = useMailStore((s) => s.specialView === "needs_you");
  const decision =
    needsYou &&
    /\b(approve|approval|sign off|confirm the (?:proof|design|crop))\b/i.test(
      text,
    ) &&
    !self.some(
      (email) => email.toLowerCase() === detail.from_email?.toLowerCase(),
    );
  const changes = members && sinceReply(members, self);
  const seed = { account_id: accountId, folder, uid: detail.uid };
  const chat = useChatStore();
  const same =
    chat.seed?.account_id === accountId &&
    chat.seed.folder === folder &&
    chat.seed.uid === detail.uid;
  const pin = () => {
    if (same && chat.alive) chat.setOpen(true);
    else if (chat.wouldReplaceChat(seed) && panel !== "chat") {
      setPanel("chat");
      return;
    } else void chat.askAboutEmail(seed);
    setPanel(null);
  };
  const compare = async () => {
    if (!changes?.length) return;
    setPanel("changes");
    setLoading(true);
    setError("");
    const seq = ++request.current;
    try {
      const result = await Promise.all(
        changes.map(async (row) => {
          const name = row.folder_name ?? folder;
          const msg =
            row.uid === detail.uid && name === folder
              ? detail
              : await api.messages.fetchBody(accountId, name, row.uid);
          const prose = (msg.plain_text || "")
            .split(/\n(?:>|On .+ wrote:|From: )/)[0]
            .trim();
          const lines = prose.split(/(?<=[.!?])\s+|\n+/);
          const quote =
            lines.find((line) =>
              /\d|\$|\b(?:instead|changed|deadline|tomorrow|moved|revised)\b/i.test(
                line,
              ),
            ) ||
            prose ||
            row.snippet ||
            "(Open the original to see this message.)";
          return { row, quote };
        }),
      );
      if (request.current === seq) setSources(result);
    } catch {
      if (request.current === seq)
        setError("Couldn’t load the original messages.");
    } finally {
      if (request.current === seq) setLoading(false);
    }
  };
  const review = async (candidate: string) => {
    const seq = ++request.current;
    setError("");
    try {
      const ref = { accountId, folder, uid: detail.uid };
      if (root)
        await checkReview({
          ...ref,
          review: captureReview(ref, root, members),
        });
      if (
        seq === request.current &&
        !useMailStore.getState().inlineComposeTarget
      )
        onReply(candidate);
    } catch (e) {
      if (seq === request.current) setError(String(e));
    }
  };
  const contextual = !!changes?.length || meeting || decision;
  if (!tools && !contextual && text.length < 1200) return null;
  return (
    <div className="shrink-0">
      {(tools || contextual) && (
        <div className="flex flex-wrap items-center gap-1 px-3 py-1.5">
          {!!changes?.length && (
            <button
              className={button}
              onClick={() =>
                panel === "changes" ? setPanel(null) : void compare()
              }
            >
              What changed since my reply?
            </button>
          )}
          {(meeting || tools) && (
            <button
              className={button}
              onClick={() => setPanel(panel === "times" ? null : "times")}
            >
              Find a time
            </button>
          )}
          {decision && (
            <>
              <button
                className={button}
                onClick={() =>
                  void review("This looks good to me. Please go ahead.")
                }
              >
                Draft approval
              </button>
              <button
                className={button}
                onClick={() =>
                  void review(
                    "Could you send me a revised version before we proceed?",
                  )
                }
              >
                Request changes
              </button>
            </>
          )}
          {tools && (
            <button
              className={button}
              disabled={chat.busy || chat.starting}
              onClick={pin}
            >
              {same && chat.alive
                ? "Open pinned conversation"
                : "Pin in Chat"}
            </button>
          )}
        </div>
      )}
      {panel === "chat" && (
        <div className="px-4 pb-2 text-xs text-content-secondary">
          This will close your current conversation.
          <button className={button} onClick={pin}>
            Start new chat
          </button>
          <button className={button} onClick={() => setPanel(null)}>
            Cancel
          </button>
        </div>
      )}
      {panel === "changes" && (
        <div className="max-h-48 space-y-2 overflow-auto px-5 pb-3 text-xs">
          {loading
            ? "Checking the thread…"
            : sources.map(({ row, quote }) => (
                <button
                  key={row.folder_name + "-" + row.uid}
                  className="block w-full border-l-2 border-accent/50 pl-3 text-left text-content hover:bg-surface"
                  onClick={() =>
                    openMessageWindow(
                      accountId,
                      row.folder_name ?? folder,
                      row.uid,
                      row.subject,
                    )
                  }
                >
                  <span className="block text-content-muted">
                    {row.from_name || row.from_email} ·{" "}
                    {new Date(row.date).toLocaleString()}
                  </span>
                  <span className="line-clamp-3">{quote}</span>
                </button>
              ))}
        </div>
      )}
      {error && (
        <p className="px-4 py-2 text-xs text-warning" role="alert">
          {error}
        </p>
      )}
      {panel === "times" && (
        <MeetingTimes
          accountId={accountId}
          subject={detail.subject ?? ""}
          recipient={detail.from_email ?? undefined}
          onClose={() => setPanel(null)}
          onInsert={(time) => {
            setPanel(null);
            onReply("Would " + time + " work for you?");
          }}
        />
      )}
      {(tools || (!contextual && text.length >= 1200)) && (
        <AISummary accountId={accountId} folder={folder} uid={detail.uid} />
      )}
      {tools && (
        <SmartReplies
          accountId={accountId}
          folder={folder}
          uid={detail.uid}
          onSelectReply={onReply}
        />
      )}
    </div>
  );
}
