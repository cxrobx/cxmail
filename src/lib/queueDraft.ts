import { captureReview } from "./threadReview";
import { api } from "./tauri";
import { plainToHtmlParagraphs } from "./utils";
import { useWindowStore } from "@/stores/windowStore";
import type { NeedsYouItem } from "@/types/email";

/** A personal draft to the counterpart only. Never Reply All to a Sent
 * message, never copy hidden recipients, never send from this surface. */
export async function draftFollowup(item: NeedsYouItem) {
  const key = `waiting:${item.account_id}|${item.folder_name}|${item.uid}`;
  const detail = await api.messages.fetchBody(
    item.account_id,
    item.folder_name,
    item.uid,
  );
  const recipient = item.from_email?.toLowerCase();
  const context = {
    accountId: item.account_id,
    folder: item.folder_name,
    uid: item.uid,
  };
  const review = item.thread_key
    ? captureReview(
        context,
        item.thread_key,
        await api.messages.getThread(item.account_id, item.thread_key),
      )
    : undefined;
  const latest = await api.needsYou.list();
  const live = latest.find(
    (row) =>
      row.lane === "waiting" &&
      row.account_id === item.account_id &&
      row.folder_name === item.folder_name &&
      row.uid === item.uid &&
      row.source_id === item.source_id &&
      row.from_email?.toLowerCase() === recipient,
  );
  if (
    !live ||
    !recipient ||
    ![...detail.to_list, ...detail.cc_list].some(
      (r) => r.email.toLowerCase() === recipient,
    )
  ) {
    throw new Error(
      "This conversation changed. Refresh Waiting before following up.",
    );
  }
  const subject = detail.subject ?? "";
  useWindowStore.getState().openWindow({
    key,
    type: "compose",
    title: "Review follow-up",
    props: {
      mode: "reply",
      accountId: item.account_id,
      fromAddress: detail.from_email,
      replyContext: { ...context, review },
      defaultTo: recipient,
      defaultSubject: /^re:/i.test(subject) ? subject : `Re: ${subject}`,
      defaultBody: plainToHtmlParagraphs(
        "Hi,\n\nJust following up on my last message. Do you have an update?",
      ),
      inReplyTo: detail.message_id ?? undefined,
      referencesHeader:
        [detail.references, detail.message_id].filter(Boolean).join(" ") ||
        undefined,
    },
  });
}
