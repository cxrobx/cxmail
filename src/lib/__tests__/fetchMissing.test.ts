import { beforeEach, describe, expect, it, vi } from "vitest";
import type { FetchOutcome } from "@/types/email";

const { resolveDraftLink, resolveMessageIdLink, fetchMissing, openDraftForEdit } = vi.hoisted(() => ({
  resolveDraftLink: vi.fn(),
  resolveMessageIdLink: vi.fn(),
  fetchMissing: vi.fn(),
  openDraftForEdit: vi.fn(),
}));
vi.mock("@/lib/tauri", () => ({
  api: { compose: { resolveDraftLink }, messages: { resolveMessageIdLink, fetchMissing } },
}));
vi.mock("@/lib/draftCompose", () => ({ openDraftForEdit }));

import { openDraftLink } from "@/lib/draftLink";
import { openMessageLink } from "@/lib/messageLink";
import { notFoundMessage } from "@/lib/fetchMissing";
import { useMailStore } from "@/stores/mailStore";
import { useUIStore } from "@/stores/uiStore";

const outcome = (o: Partial<FetchOutcome> = {}): FetchOutcome => ({
  found: false,
  timed_out: false,
  checked: 3,
  total: 3,
  unreachable: [],
  ...o,
});
const LOC = { account_id: "acct", folder: "Drafts", uid: 7 };
const toasts = () => useUIStore.getState().toasts.map((t) => t.message);

beforeEach(() => {
  vi.resetAllMocks();
  useUIStore.setState({ toasts: [] });
  openDraftForEdit.mockResolvedValue("window-1");
});

describe("a draft link that misses", () => {
  it("opens at once, with no sync, when the draft is already here", async () => {
    resolveDraftLink.mockResolvedValue(LOC);
    expect(await openDraftLink({ draftId: "d1" })).toBeNull();
    expect(fetchMissing).not.toHaveBeenCalled();
    expect(openDraftForEdit).toHaveBeenCalledWith("acct", "Drafts", 7);
  });

  it("fetches, says so while it does, then opens the draft", async () => {
    resolveDraftLink.mockResolvedValueOnce(null).mockResolvedValueOnce(LOC);
    let during: string[] = [];
    fetchMissing.mockImplementation(async () => {
      during = toasts();
      return outcome({ found: true, checked: 1 });
    });
    expect(await openDraftLink({ draftId: "d1" })).toBeNull();
    expect(fetchMissing).toHaveBeenCalledExactlyOnceWith({ draftId: "d1" });
    expect(during).toEqual(["Fetching draft…"]);
    expect(toasts()).toEqual([]);
    expect(openDraftForEdit).toHaveBeenCalledWith("acct", "Drafts", 7);
  });

  it("says it wasn't found only after fetching", async () => {
    resolveDraftLink.mockResolvedValue(null);
    fetchMissing.mockResolvedValue(outcome());
    expect(await openDraftLink({ draftId: "d1" })).toMatch(/any of your 3 accounts/);
    expect(toasts()).toEqual([]);
    expect(openDraftForEdit).not.toHaveBeenCalled();
  });

  it("opens a draft that landed just as the time limit ran out", async () => {
    resolveDraftLink.mockResolvedValueOnce(null).mockResolvedValueOnce(LOC);
    fetchMissing.mockResolvedValue(outcome({ timed_out: true, checked: 0 }));
    expect(await openDraftLink({ draftId: "d1" })).toBeNull();
  });

  it("reports a timeout as unfinished, not as missing", async () => {
    resolveDraftLink.mockResolvedValue(null);
    fetchMissing.mockResolvedValue(outcome({ timed_out: true, checked: 1 }));
    expect(await openDraftLink({ draftId: "d1" })).toMatch(/again in a moment/);
  });

  it("clears the toast when the fetch itself fails", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    resolveDraftLink.mockResolvedValue(null);
    fetchMissing.mockRejectedValue(new Error("boom"));
    expect(await openDraftLink({ draftId: "d1" })).toMatch(/Couldn't find that draft/);
    expect(toasts()).toEqual([]);
  });

  it("never syncs for an account + UID link, which names a revision, not a draft", async () => {
    resolveDraftLink.mockResolvedValue(null);
    expect(await openDraftLink({ accountId: "acct", uid: 7 })).toMatch(/on this Mac/);
    expect(fetchMissing).not.toHaveBeenCalled();
  });
});

describe("a message link that misses", () => {
  const link = { kind: "message", messageId: "a@x.example", account: "me@x.example", folder: "INBOX", uid: 4 } as const;

  it("fetches with the link's own hints, then shows the message", async () => {
    resolveMessageIdLink.mockResolvedValueOnce(null).mockResolvedValueOnce({ ...LOC, folder: "INBOX" });
    fetchMissing.mockResolvedValue(outcome({ found: true, total: 1, checked: 1 }));
    expect(await openMessageLink(link)).toBeNull();
    expect(fetchMissing).toHaveBeenCalledExactlyOnceWith({
      messageId: "a@x.example",
      account: "me@x.example",
      folder: "INBOX",
    });
    const mail = useMailStore.getState();
    expect([mail.selectedAccountId, mail.selectedFolder]).toEqual(["acct", "INBOX"]);
  });

  it("doesn't pull the reader away from what they opened meanwhile", async () => {
    resolveMessageIdLink.mockResolvedValueOnce(null).mockResolvedValueOnce({ ...LOC, folder: "INBOX", uid: 4 });
    fetchMissing.mockImplementation(async () => {
      useMailStore.getState().setSelectedMessage(99, "other", "INBOX");
      return outcome({ found: true });
    });
    expect(await openMessageLink(link)).toBeNull();
    expect(useMailStore.getState().selectedMessageUid).toBe(99);
    const [offer] = useUIStore.getState().toasts;
    expect(offer).toMatchObject({ message: "The email from that link is here now", action: { label: "Open" } });
    offer.action?.onClick();
    expect(useMailStore.getState().selectedMessageUid).toBe(4);
  });

  it("notices a move to a message with the same UID in another account", async () => {
    useMailStore.getState().setSelectedMessage(7, "one", "INBOX");
    resolveMessageIdLink.mockResolvedValueOnce(null).mockResolvedValueOnce({ ...LOC, folder: "INBOX", uid: 4 });
    fetchMissing.mockImplementation(async () => {
      useMailStore.getState().setSelectedMessage(7, "two", "INBOX");
      return outcome({ found: true });
    });
    await openMessageLink(link);
    expect(useMailStore.getState().selectedMessageAccountId).toBe("two");
  });

  it("gives way to a newer link, whichever arrives first", async () => {
    let slowArrives = () => {};
    resolveMessageIdLink
      .mockResolvedValueOnce(null)
      .mockResolvedValueOnce({ ...LOC, folder: "INBOX", uid: 8 })
      .mockResolvedValueOnce({ ...LOC, folder: "INBOX", uid: 4 });
    fetchMissing.mockImplementation(
      () => new Promise((done) => { slowArrives = () => done(outcome({ found: true })); }),
    );
    const slow = openMessageLink(link);
    await vi.waitFor(() => expect(fetchMissing).toHaveBeenCalled());
    await openMessageLink({ ...link, messageId: "b@x.example" });
    expect(useMailStore.getState().selectedMessageUid).toBe(8);
    slowArrives();
    await slow;
    expect(useMailStore.getState().selectedMessageUid).toBe(8);
  });

  it("names the account that couldn't be reached", async () => {
    resolveMessageIdLink.mockResolvedValue(null);
    fetchMissing.mockResolvedValue(outcome({ total: 1, checked: 0, unreachable: ["me@x.example"] }));
    expect(await openMessageLink(link)).toBe("Couldn't find that email. me@x.example couldn't be reached.");
  });
});

it("words each outcome for the reader", () => {
  expect(notFoundMessage("email", null)).toBe("Couldn't find that email on this Mac");
  expect(notFoundMessage("email", outcome({ total: 1, checked: 1 }))).toMatch(/up to date/);
  expect(notFoundMessage("draft", outcome({ unreachable: ["a@x.example", "b@x.example"] }))).toMatch(/2 accounts couldn't/);
});
