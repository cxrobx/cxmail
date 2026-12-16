import { useState } from "react";
import {
  Paperclip,
  Download,
  File,
  FileText,
  Image as ImageIcon,
  FileArchive,
  FileAudio,
  FileVideo,
} from "lucide-react";
import type { LucideIcon } from "lucide-react";
import { api } from "@/lib/tauri";
import { formatBytes } from "@/lib/utils";
import type {
  AttachmentMeta,
  AttachmentVersion,
  MessageSummary,
} from "@/types/email";

interface AttachmentListProps {
  threadMembers?: MessageSummary[] | null;
  accountId: string;
  folder: string;
  uid: number;
  attachments: AttachmentMeta[];
}

function iconFor(contentType: string): LucideIcon {
  const ct = contentType.toLowerCase();
  if (ct.startsWith("image/")) return ImageIcon;
  if (ct.startsWith("audio/")) return FileAudio;
  if (ct.startsWith("video/")) return FileVideo;
  if (ct === "application/pdf") return FileText;
  if (ct.includes("wordprocessingml") || ct === "application/msword")
    return FileText;
  if (ct.includes("spreadsheetml") || ct === "application/vnd.ms-excel")
    return FileText;
  if (ct.includes("presentationml") || ct === "application/vnd.ms-powerpoint")
    return FileText;
  if (ct.startsWith("text/")) return FileText;
  if (
    ct === "application/zip" ||
    ct === "application/x-tar" ||
    ct === "application/gzip" ||
    ct === "application/x-7z-compressed"
  )
    return FileArchive;
  return File;
}

const button =
  "rounded px-1.5 py-1 text-xs text-accent hover:bg-elevated disabled:opacity-50";
const limit = 5 * 1024 * 1024;

function label(a: AttachmentMeta, index: number) {
  return (
    a.filename
      ?.replace(
        /[\u0000-\u001f\u007f\u200b-\u200f\u202a-\u202e\u2060-\u2069\ufeff]/g,
        "",
      )
      .split(/[/\\:]/)
      .pop() || `Attachment ${index + 1}`
  );
}

export function versionsByContent(rows: AttachmentVersion[]) {
  const sorted = [...rows].sort(
    (a, b) => Date.parse(b.date) - Date.parse(a.date),
  );
  const grouped = new Map<
    string,
    { newest: AttachmentVersion; copies: number }
  >();
  for (const row of sorted) {
    const id =
      row.attachment.content_sha256 ||
      JSON.stringify([row.folder, row.uid, row.index]);
    const known = grouped.get(id);
    if (known) known.copies++;
    else grouped.set(id, { newest: row, copies: 1 });
  }
  return [...grouped.values()];
}

export default function AttachmentList(props: AttachmentListProps) {
  return (
    <MessageFiles
      key={JSON.stringify([props.accountId, props.folder, props.uid])}
      {...props}
    />
  );
}

function MessageFiles({
  accountId,
  folder,
  uid,
  attachments,
  threadMembers,
}: AttachmentListProps) {
  const files = attachments
    .map((attachment, index) => ({ attachment, index, folder, uid, date: "" }))
    .filter(({ attachment: a }) => !(a.is_inline && a.content_id));
  const members =
    threadMembers
      ?.filter(
        (m) =>
          m.has_attachments &&
          m.folder_name &&
          (m.account_id ?? accountId) === accountId,
      )
      .map((m) => ({ folder: m.folder_name!, uid: m.uid }))
      .slice(-200) ?? [];
  const [history, setHistory] = useState<AttachmentVersion[] | null>(null);
  const [working, setWorking] = useState("");
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  if (!files.length) return null;
  const indexable = files.some(
    ({ attachment: a }) =>
      a.size_bytes <= limit &&
      (a.content_type.startsWith("text/") ||
        /\.(pdf|docx|txt|md|csv|tsv|json)$/i.test(a.filename ?? "") ||
        a.content_type === "application/pdf" ||
        a.content_type.includes("wordprocessingml")),
  );
  const busy = !!working;
  const run = async (name: string, task: () => Promise<void>) => {
    if (busy) return;
    setWorking(name);
    setError("");
    setNotice("");
    try {
      await task();
    } catch (e) {
      setError(String(e));
    } finally {
      setWorking("");
    }
  };
  const load = async () =>
    setHistory(await api.compose.attachmentHistory(accountId, members));
  const inspect = async (
    file: AttachmentVersion,
    action: "preview" | "verify" | "recognize",
  ) => {
    const pages = await api.compose.inspectAttachment(
      accountId,
      file.folder,
      file.uid,
      file.index,
      action,
    );
    if (history) await load();
    if (action === "recognize") {
      setNotice(
        `Indexed ${pages} scanned page${pages === 1 ? "" : "s"}. OCR can misread text. Check the original.`,
      );
      window.dispatchEvent(new CustomEvent("cxmail:intelligence-updated"));
    }
  };
  const renderFile = (
    file: AttachmentVersion,
    copies: number,
    latest: boolean,
  ) => {
    const { attachment: a, index } = file;
    const title = label(a, index);
    const Icon = iconFor(a.content_type);
    const scan =
      /^(application\/pdf|image\/(png|jpeg))$/i.test(a.content_type) ||
      /\.(pdf|png|jpe?g)$/i.test(title);
    const preview =
      scan ||
      /^(text\/|image\/gif)/i.test(a.content_type) ||
      /\.(txt|md|csv|gif)$/i.test(title);
    return (
      <div
        key={JSON.stringify([file.folder, file.uid, index])}
        className="flex min-w-0 flex-wrap items-center gap-1.5 rounded-md border border-border-subtle bg-surface px-2.5 py-2 text-xs"
      >
        <Icon className="h-4 w-4 shrink-0 text-content-muted" />
        <div className="min-w-0 flex-1 basis-32">
          <div className="truncate text-content" title={title}>
            {title}
          </div>
          <div className="text-[11px] text-content-muted">
            {latest && <span className="text-accent">Latest · </span>}
            {file.date && (
              <>
                {new Date(file.date).toLocaleDateString(undefined, {
                  month: "short",
                  day: "numeric",
                  hour: "numeric",
                  minute: "2-digit",
                })}{" "}
                ·{" "}
              </>
            )}
            {formatBytes(a.size_bytes)}
            {copies > 1 && ` · ${copies} copies`}
          </div>
        </div>
        {history && !a.content_sha256 && (
          <button
            type="button"
            disabled={busy}
            className={button}
            onClick={() => run("Checking file…", () => inspect(file, "verify"))}
          >
            Check copy
          </button>
        )}
        {preview && a.size_bytes <= 25 * 1024 * 1024 && (
          <button
            type="button"
            disabled={busy}
            className={button}
            onClick={() =>
              run("Opening preview…", () => inspect(file, "preview"))
            }
          >
            Quick Look
          </button>
        )}
        {scan && a.size_bytes <= limit && (
          <button
            type="button"
            disabled={busy}
            className={button}
            onClick={() => {
              if (
                window.confirm(
                  "Recognize up to six pages on this Mac and index the text for search? The same AI search settings as your other mail apply.",
                )
              )
                void run("Recognizing text…", () => inspect(file, "recognize"));
            }}
          >
            Index scan
          </button>
        )}
        <button
          type="button"
          title="Download"
          aria-label={`Download ${title}`}
          disabled={busy}
          className="rounded p-1 text-content-secondary hover:bg-elevated"
          onClick={() =>
            run("Saving…", async () => {
              if (
                await api.compose.downloadAttachment(
                  accountId,
                  file.folder,
                  file.uid,
                  index,
                )
              )
                setNotice(`Saved ${title}`);
            })
          }
        >
          <Download className="h-3.5 w-3.5" />
        </button>
      </div>
    );
  };
  const groups = versionsByContent(history ?? []);
  return (
    <div className="shrink-0 border-t border-border-subtle px-4 py-3">
      <div className="mb-2 flex flex-wrap items-center gap-1.5 text-xs text-content-muted">
        <Paperclip className="h-3.5 w-3.5" />
        <span>
          {history
            ? `${groups.length} cached file${groups.length === 1 ? "" : "s"} in this thread`
            : `${files.length} attachment${files.length === 1 ? "" : "s"}`}
        </span>
        {members.length > 1 && (
          <button
            type="button"
            className={button}
            disabled={busy}
            onClick={() =>
              history ? setHistory(null) : run("Looking up files…", load)
            }
          >
            {history ? "This message" : "File history"}
          </button>
        )}
        {!history && indexable && (
          <button
            type="button"
            className={button + " ml-auto"}
            disabled={busy}
            onClick={() =>
              run("Indexing…", async () => {
                const count = await api.intelligence.indexDocuments(
                  accountId,
                  folder,
                  uid,
                );
                setNotice(
                  count
                    ? "Document text indexed for search"
                    : "No readable text. Use Index scan for an image or scanned PDF under 5 MB.",
                );
                window.dispatchEvent(
                  new CustomEvent("cxmail:intelligence-updated"),
                );
              })
            }
          >
            Index document text
          </button>
        )}
      </div>
      <div className="space-y-1.5">
        {history
          ? groups.map(({ newest, copies }, i) =>
              renderFile(newest, copies, i === 0),
            )
          : files.map((f) => renderFile(f, 1, false))}
      </div>
      {history && history.some((r) => !r.attachment.content_sha256) && (
        <p className="mt-2 text-[11px] text-content-muted">
          Use Check copy to compare older files by content.
        </p>
      )}
      {error && (
        <p role="alert" className="mt-2 text-xs text-error">
          {error}
        </p>
      )}
      {(working || notice) && (
        <p role="status" className="mt-2 text-xs text-content-muted">
          {working || notice}
        </p>
      )}
    </div>
  );
}
