import { useEffect, useRef, useState } from "react";
import { api } from "@/lib/tauri";
import { buildReplyComposeProps } from "@/lib/replyCompose";
import { useMailStore } from "@/stores/mailStore";
import { useWindowStore } from "@/stores/windowStore";
import type {
  CampaignDetail,
  CampaignRecipient,
  CampaignReplyContext,
} from "@/types/campaigns";

type Props = { detail: CampaignDetail };

const action =
  "rounded-md px-2 py-1.5 text-accent hover:bg-accent/10 disabled:opacity-50";

export function CampaignResponses({ detail }: Props) {
  const replies = detail.recipients.filter(
    (r) =>
      (r.status === "replied" || r.status === "unsubscribed") &&
      r.reply_account_id &&
      r.reply_folder_name &&
      r.reply_message_uid,
  );
  const [selected, setSelected] = useState<number>();
  if (!replies.length) return null;
  const label = (r: CampaignRecipient) =>
    r.status === "unsubscribed"
      ? "Unsubscribed"
      : detail.performance?.replies[r.id] || "Review";
  const current =
    replies.find((r) => r.id === selected) ??
    replies.find((r) => label(r) === "interested") ??
    replies[0];
  return (
    <section className="border-b border-border-subtle pb-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h3 className="font-semibold text-content">
          Replies · {replies.length}
        </h3>
        <select
          aria-label="Review campaign reply"
          className="max-w-full rounded-md bg-elevated px-2 py-1.5 text-content"
          value={current.id}
          onChange={(e) => setSelected(Number(e.target.value))}
        >
          {replies.map((r) => (
            <option key={r.id} value={r.id}>
              {r.email} · {label(r)}
            </option>
          ))}
        </select>
      </div>
      <ReplyEvidence
        key={JSON.stringify([
          detail.summary.id,
          current.id,
          current.reply_account_id,
          current.reply_folder_name,
          current.reply_message_uid,
          current.status,
          label(current),
        ])}
        detail={detail}
        recipient={current}
      />
    </section>
  );
}

function ReplyEvidence({
  detail,
  recipient,
}: Props & { recipient: CampaignRecipient }) {
  const [context, setContext] = useState<CampaignReplyContext>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [version, refresh] = useState(0);
  const generation = useRef(0);
  const campaignId = detail.summary.id;
  const recipientId = recipient.id;
  useEffect(() => {
    const request = ++generation.current;
    setError("");
    setContext(undefined);
    setBusy(false);
    void api.campaigns
      .replyContext(campaignId, recipientId)
      .then((reply) => {
        if (generation.current === request) setContext(reply);
      })
      .catch((e) => {
        if (generation.current === request) setError(String(e));
      });
    return () => {
      generation.current++;
    };
  }, [campaignId, recipientId, version]);

  const draft = async (reply: CampaignReplyContext) => {
    if (busy || !reply.can_reply) return;
    const request = ++generation.current;
    setBusy(true);
    try {
      const args = [reply.account, reply.folder, reply.uid] as const;
      const [message, suggestion] = await Promise.all([
        api.messages.fetchBody(...args),
        api.intelligence.suggestion(...args).catch(() => null),
      ]);
      if (request !== generation.current) return;
      // Re-read suppression and message identity after fetching the body.
      // Neither opening nor relabelling a reply can restart a campaign.
      const latest = await api.campaigns.replyContext(campaignId, recipientId);
      if (request !== generation.current) return;
      if (
        !latest.can_reply ||
        latest.account !== reply.account ||
        latest.folder !== reply.folder ||
        latest.uid !== reply.uid ||
        message.uid !== reply.uid ||
        !reply.message_id ||
        latest.message_id !== reply.message_id ||
        message.message_id !== reply.message_id ||
        latest.from_email !== reply.from_email ||
        message.from_email !== reply.from_email
      ) {
        throw Error("The reply or contact status changed. Review it again.");
      }
      const props = buildReplyComposeProps(
        message,
        "reply",
        {
          accountId: reply.account,
          folder: reply.folder,
          uid: reply.uid,
          accountEmail: detail.summary.sender_email,
        },
        suggestion?.body,
      );
      useWindowStore.getState().openWindow({
        type: "compose",
        key: JSON.stringify([
          "campaign-reply",
          campaignId,
          recipientId,
          reply.message_id,
        ]),
        title: String(props.defaultSubject),
        props: { ...props, suggestedReplyText: suggestion?.body },
      });
    } catch (e) {
      if (request === generation.current) setError(String(e));
    } finally {
      if (request === generation.current) setBusy(false);
    }
  };

  if (error)
    return (
      <p role="alert" className="mt-2 text-warning">
        {error}{" "}
        <button className={action} onClick={() => refresh((v) => v + 1)}>
          Refresh reply
        </button>
      </p>
    );
  if (!context) return <p className="mt-3">Loading reply…</p>;
  const step = context.step;
  return (
    <div className="mt-3 flex flex-wrap gap-4">
      <div className="min-w-0 flex-[2_1_280px]">
        <h4 className="break-words text-base font-semibold text-content">
          {context.subject || "(no subject)"}
        </h4>
        <p className="mt-1 break-all text-content-muted">
          {context.from_email} · {new Date(context.date).toLocaleString()}
        </p>
        <p className="my-3 max-h-56 overflow-auto whitespace-pre-wrap break-words text-sm leading-relaxed text-content">
          {context.text || "Open the conversation to read the message."}
        </p>
        {context.can_reply && (
          <button
            className={action + " bg-accent/10 font-medium"}
            disabled={busy}
            onClick={() => void draft(context)}
          >
            Draft personal reply
          </button>
        )}
        <button
          className={action}
          disabled={busy}
          onClick={() => {
            const mail = useMailStore.getState();
            mail.setSpecialView(null);
            mail.openCalendarMessage(
              context.uid,
              context.account,
              context.folder,
            );
          }}
        >
          View conversation
        </button>
      </div>
      <aside className="min-w-0 flex-[1_1_180px] rounded-lg bg-surface p-3">
        <strong className="text-content">
          {context.status === "unsubscribed"
            ? "Unsubscribed"
            : "Sequence stopped"}
        </strong>
        <p className="mt-1 text-content-muted">
          No further steps scheduled for this recipient.
        </p>
        {step && (
          <>
            <p className="mt-3 font-medium text-content">
              {context.direct ? "Replied to" : "Last sent before reply"} · Step{" "}
              {step.position} of {detail.summary.step_count}
            </p>
            <p className="mt-1 break-words">{step.subject}</p>
            {step.text ? (
              <details className="mt-2">
                <summary className="cursor-pointer text-accent">
                  View exact email
                </summary>
                <p className="mt-2 max-h-56 overflow-auto whitespace-pre-wrap break-words">
                  {step.text}
                </p>
              </details>
            ) : (
              <p className="mt-1">Sent text unavailable</p>
            )}
          </>
        )}
      </aside>
    </div>
  );
}
