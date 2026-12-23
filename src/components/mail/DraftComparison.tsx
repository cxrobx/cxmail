import { useEffect, useState } from "react";
import { api } from "@/lib/tauri";
import type { MessageDetail, OutgoingEmail } from "@/types/email";

type Fields = {
  sender: string;
  to: string;
  cc: string;
  bcc: string;
  subject: string;
  body: string;
  files: string;
};
function DraftVersion({ title, value }: { title: string; value: Fields }) {
  return (
    <section className="min-w-0 space-y-1 break-words rounded-lg bg-surface p-3 text-xs text-content-secondary">
      <h3 className="mb-2 font-medium text-content">{title}</h3>
      <p>From {value.sender}</p>
      <p>To {value.to}</p>
      {value.cc && <p>Cc {value.cc}</p>}
      {value.bcc && <p>Bcc {value.bcc}</p>}
      {value.files && <p>Files · {value.files}</p>}
      <p className="pt-1 font-medium text-content">
        {value.subject || "(no subject)"}
      </p>
      <p className="whitespace-pre-wrap">{value.body}</p>
    </section>
  );
}
const addresses = (list?: { email: string }[]) =>
  list?.map((r) => r.email).join(", ") ?? "";
export default function DraftComparison({
  account,
  folder,
  uid,
  local,
}: {
  account: string;
  folder: string;
  uid: number;
  local: OutgoingEmail;
}) {
  const [remote, setRemote] = useState<MessageDetail>();
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    let active = true;
    api.messages
      .fetchBody(account, folder, uid)
      .then((row) => {
        if (active) setRemote(row);
      })
      .catch(() => {
        if (active) setFailed(true);
      });
    return () => {
      active = false;
    };
  }, [account, folder, uid]);
  return (
    <div className="grid max-h-56 shrink-0 grid-cols-2 gap-2 overflow-auto p-2">
      <DraftVersion
        title="Your edits"
        value={{
          sender: local.from_email,
          to: addresses(local.to),
          cc: addresses(local.cc),
          bcc: addresses(local.bcc),
          subject: local.subject,
          body: local.plain_body ?? "",
          files: local.attachments?.map((a) => a.filename).join(", ") ?? "",
        }}
      />
      {remote ? (
        <DraftVersion
          title="Latest saved draft"
          value={{
            sender: remote.from_email,
            to: addresses(remote.to_list),
            cc: addresses(remote.cc_list),
            bcc: addresses(remote.bcc_list),
            subject: remote.subject ?? "",
            body:
              remote.plain_text ||
              new DOMParser().parseFromString(
                remote.sanitized_html ?? "",
                "text/html",
              ).body.textContent ||
              "",
            files:
              remote.attachments
                ?.filter((a) => !(a.is_inline && a.content_id))
                .map((a) => a.filename)
                .join(", ") ?? "",
          }}
        />
      ) : (
        <p role="status" className="text-xs text-content-secondary">
          {failed ? "Couldn’t load the saved draft." : "Loading saved draft…"}
        </p>
      )}
    </div>
  );
}
