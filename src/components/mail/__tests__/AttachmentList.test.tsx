import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { api } from "@/lib/tauri";
import type {
  AttachmentMeta,
  AttachmentVersion,
  MessageSummary,
} from "@/types/email";
import AttachmentList, { versionsByContent } from "../AttachmentList";

vi.mock("@/lib/tauri", () => ({
  api: {
    compose: {
      attachmentHistory: vi.fn(),
      inspectAttachment: vi.fn(async () => 2),
      downloadAttachment: vi.fn(async () => true),
    },
    intelligence: { indexDocuments: vi.fn() },
  },
}));

afterEach(() => {
  vi.restoreAllMocks();
  vi.clearAllMocks();
});

const pdf: AttachmentMeta = {
  filename: "proof.pdf",
  content_type: "application/pdf",
  size_bytes: 100,
  content_id: null,
  is_inline: false,
};
const inline: AttachmentMeta = {
  ...pdf,
  filename: "cid.png",
  content_type: "image/png",
  content_id: "cid",
  is_inline: true,
};
const members = [
  { uid: 1, folder_name: "Inbox", account_id: "other", has_attachments: true },
  { uid: 2, folder_name: "Out", account_id: "a", has_attachments: true },
  { uid: 3, folder_name: "Inbox", account_id: "a", has_attachments: true },
] as MessageSummary[];
function version(
  uid: number,
  hash: string | null,
  filename = "proof.pdf",
): AttachmentVersion {
  return {
    uid,
    folder: uid === 2 ? "Out" : "Inbox",
    index: 1,
    date: `2026-01-0${uid}T00:00:00Z`,
    attachment: { ...pdf, content_sha256: hash, filename },
  };
}
function mount() {
  render(
    <AttachmentList
      accountId="a"
      uid={3}
      folder="Inbox"
      attachments={[inline, pdf]}
      threadMembers={members}
    />,
  );
}

it("groups copies by matching content even after rename and keeps unknowns separate", () => {
  const groups = versionsByContent([
    version(1, "abc"),
    version(2, "abc", "renamed.pdf"),
    version(3, "xyz"),
    version(4, null),
    version(5, null),
  ]);
  expect(groups.map((g) => [g.newest.uid, g.copies])).toEqual([
    [5, 1],
    [4, 1],
    [3, 1],
    [2, 2],
  ]);
});

it("loads cached thread history on demand, then previews only the chosen version", async () => {
  vi.mocked(api.compose.attachmentHistory).mockResolvedValue([
    version(2, "abc", "../../old.pdf"),
    version(3, "xyz"),
  ]);
  mount();
  expect(screen.queryByText("cid.png")).toBeNull();
  expect(api.compose.attachmentHistory).not.toHaveBeenCalled();
  fireEvent.click(screen.getByText("File history"));
  await screen.findByText("old.pdf");
  expect(api.compose.attachmentHistory).toHaveBeenCalledWith("a", [
    { folder: "Out", uid: 2 },
    { folder: "Inbox", uid: 3 },
  ]);
  expect(api.compose.inspectAttachment).not.toHaveBeenCalled();
  fireEvent.click(screen.getAllByText("Quick Look")[1]);
  await waitFor(() =>
    expect(api.compose.inspectAttachment).toHaveBeenCalledWith(
      "a",
      "Out",
      2,
      1,
      "preview",
    ),
  );
  await waitFor(() => expect(screen.queryByRole("status")).toBeNull());
  fireEvent.click(screen.getByLabelText("Download old.pdf"));
  await screen.findByText("Saved old.pdf");
  expect(api.compose.downloadAttachment).toHaveBeenCalledWith("a", "Out", 2, 1);
});

it("asks before recognizing a scan and retains the original MIME index", async () => {
  const confirm = vi
    .spyOn(window, "confirm")
    .mockReturnValueOnce(false)
    .mockReturnValueOnce(true);
  mount();
  fireEvent.click(screen.getByText("Index scan"));
  expect(confirm).toHaveBeenCalled();
  expect(api.compose.inspectAttachment).not.toHaveBeenCalled();
  fireEvent.click(screen.getByText("Index scan"));
  await screen.findByText(/Indexed 2 scanned pages.*OCR can misread/);
  expect(api.compose.inspectAttachment).toHaveBeenCalledWith(
    "a",
    "Inbox",
    3,
    1,
    "recognize",
  );
  expect(api.intelligence.indexDocuments).not.toHaveBeenCalled();
});
