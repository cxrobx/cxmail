import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import ComposeModal from "../ComposeModal";
import { useAccountStore } from "@/stores/accountStore";
import type { Account } from "@/types/email";
import { parseRecipientInput } from "@/lib/recipientInput";
import { noteFolderStartedOver } from "@/lib/folderRuns";

const calls = vi.hoisted(() => ({
  getThread: vi.fn(),
  send: vi.fn(),
  schedule: vi.fn(),
  saveDraft: vi.fn(),
  editDraft: vi.fn(),
  delete: vi.fn(),
  listSendAs: vi.fn(),
  fetchBody: vi.fn(),
}));
vi.mock("@/lib/tauri", () => {
  const empty = async () => [];
  const fallback = new Proxy({}, { get: () => empty });
  const compose = new Proxy(calls, {
    get: (obj, key) => obj[key as keyof typeof obj] ?? empty,
  });
  return {
    api: new Proxy(
      { compose, messages: compose, schedule: compose, identities: compose },
      {
        get: (obj, key) => obj[key as keyof typeof obj] ?? fallback,
      },
    ),
  };
});

const draft = { accountId: "a", folder: "Drafts", uid: 1 };
const send = () => screen.getByRole("button", { name: "Send" });
const recipient = (label: string) =>
  screen.getByText(label + ":").parentElement!.querySelector("input")!;
const type = (label: string, value: string) =>
  fireEvent.change(recipient(label), { target: { value } });

beforeEach(() => {
  vi.clearAllMocks();
  useAccountStore.setState({
    accounts: [{ id: "a", email: "me@example.org" } as Account],
  });
  calls.send.mockResolvedValue({ message_id: "m", send_id: null });
  calls.schedule.mockResolvedValue({ superseded: 0 });
  calls.saveDraft.mockResolvedValue({ folder: "Drafts", uid: 2 });
  calls.editDraft.mockResolvedValue({ folder: "Drafts", uid: 2 });
  calls.delete.mockResolvedValue(undefined);
  calls.listSendAs.mockResolvedValue([]);
  calls.fetchBody.mockResolvedValue([]);
});

describe("composer delivery", () => {
  it("does not offer a blind retry after an uncertain SMTP result", async () => {
    calls.send.mockRejectedValueOnce(
      "Delivery could not be confirmed. Check Sent before sending again.",
    );
    render(<ComposeModal defaultTo="one@example.org" onClose={vi.fn()} />);
    fireEvent.click(send());
    await screen.findByText(/Check Sent/);
    fireEvent.click(send());
    expect(calls.send).toHaveBeenCalledTimes(1);
    expect((send() as HTMLButtonElement).disabled).toBe(true);
  });
  it("keeps my draft when a newer request arrives before sending a suggestion", async () => {
    const close = vi.fn();
    calls.getThread.mockResolvedValueOnce([
      { uid: 1, folder_name: "INBOX" },
      { uid: 1, folder_name: "Other" },
    ]);
    render(
      <ComposeModal
        defaultTo="one@example.org"
        defaultBody="I can do Friday."
        replyContext={{
          ...draft,
          folder: "INBOX",
          review: { root: "request", seen: ['["INBOX",1]'] },
        }}
        onClose={close}
      />,
    );
    fireEvent.click(send());
    expect(await screen.findByText(/conversation changed/i)).toBeTruthy();
    expect(calls.getThread).toHaveBeenCalledWith("a", "request");
    expect(calls.send).not.toHaveBeenCalled();
    expect(close).not.toHaveBeenCalled();
  });

  it("includes an uncommitted second recipient and visible Cc and Bcc exactly once", async () => {
    render(<ComposeModal onClose={vi.fn()} />);
    type("To", "one@example.org");
    fireEvent.keyDown(recipient("To"), { key: "Enter" });
    type("To", "two@example.org");
    fireEvent.blur(recipient("To"));
    fireEvent.click(screen.getByText("Cc/Bcc"));
    type("Cc", '"Jones, Sam" <sam@example.org>');
    type("Bcc", "private@example.org");
    const submit = send();
    await act(async () => {
      submit.click();
      submit.click();
    });
    await waitFor(() => expect(calls.send).toHaveBeenCalledTimes(1));
    expect(calls.send.mock.calls[0][1]).toMatchObject({
      to: [{ email: "one@example.org" }, { email: "two@example.org" }],
      cc: [{ name: "Jones, Sam", email: "sam@example.org" }],
      bcc: [{ email: "private@example.org" }],
    });
  });

  it("rejects incomplete lists without dropping recipients", () => {
    expect(parseRecipientInput("one@example.org, unfinished")).toBeNull();
    expect(parseRecipientInput("one@example.org <two@example.org>")).toBeNull();
    expect(
      parseRecipientInput("one@example.org; two@example.org"),
    ).toHaveLength(2);
    expect(
      parseRecipientInput("one@example.org\r\nBcc: two@example.org"),
    ).toBeNull();
  });

  it("passes an explicit late hold on just the reviewed schedule", async () => {
    render(<ComposeModal defaultTo="one@example.org" onClose={vi.fn()} />);
    fireEvent.click(send().nextElementSibling!);
    fireEvent.click(
      screen.getByLabelText("Hold for review if more than an hour late"),
    );
    fireEvent.click(screen.getByText("Tomorrow morning"));
    await waitFor(() => expect(calls.schedule).toHaveBeenCalledTimes(1));
    expect(calls.schedule.mock.calls[0][5]).toBe(true);
  });

  it("checks pending addresses for scheduled delivery", async () => {
    render(<ComposeModal defaultTo="one@example.org" onClose={vi.fn()} />);
    const schedule = () => {
      fireEvent.click(send().nextElementSibling!);
      fireEvent.click(screen.getByText("Tomorrow morning"));
    };
    type("To", "two@");
    schedule();
    expect(calls.schedule).not.toHaveBeenCalled();
    type("To", "two@example.org");
    schedule();
    await waitFor(() => expect(calls.schedule).toHaveBeenCalledTimes(1));
    expect(calls.schedule.mock.calls[0][1].to).toHaveLength(2);
    expect(calls.send).not.toHaveBeenCalled();
  });

  it("prevents a placeholder from reaching delivery", async () => {
    render(
      <ComposeModal
        defaultTo="one@example.org"
        defaultBody="<p>See you [confirm availability]</p>"
        onClose={vi.fn()}
      />,
    );
    await screen.findByText("See you [confirm availability]");
    fireEvent.click(send());
    expect(
      await screen.findByText(/Resolve .*confirm availability/),
    ).toBeTruthy();
    expect(calls.send).not.toHaveBeenCalled();
  });

  it("rechecks the conflict after an in-flight save drains", async () => {
    let finish!: (value: { folder: string; uid: number }) => void;
    calls.editDraft.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    );
    const close = vi.fn();
    render(
      <ComposeModal
        draftContext={draft}
        defaultTo="one@example.org"
        onClose={close}
      />,
    );
    fireEvent.change(screen.getByPlaceholderText("Subject"), {
      target: { value: "Locally changed" },
    });
    act(() => {
      window.dispatchEvent(new Event("online"));
    });
    await waitFor(() => expect(calls.editDraft).toHaveBeenCalledTimes(1));
    fireEvent.click(send());
    await act(async () => {
      window.dispatchEvent(
        new CustomEvent("cxmail:draft-updated", {
          detail: {
            account_id: "a",
            old_uid: 1,
            uid: 3,
            folder: "Drafts",
            tool: "another-device",
          },
        }),
      );
      finish({ folder: "Drafts", uid: 2 });
    });
    expect(screen.getByText("Keep mine")).toBeTruthy();
    expect(calls.send).not.toHaveBeenCalled();
    expect(calls.delete).not.toHaveBeenCalled();
    expect(close).not.toHaveBeenCalled();
    fireEvent.click(screen.getByText("Keep mine"));
    await waitFor(() =>
      expect(calls.editDraft).toHaveBeenLastCalledWith(
        "a",
        "Drafts",
        3,
        expect.objectContaining({ subject: "Locally changed" }),
      ),
    );
  });

  it("does not send or delete the newer revision during a conflict", async () => {
    render(
      <ComposeModal
        draftContext={draft}
        defaultTo="one@example.org"
        onClose={vi.fn()}
      />,
    );
    fireEvent.change(screen.getByPlaceholderText("Subject"), {
      target: { value: "Unsaved" },
    });
    act(() => {
      window.dispatchEvent(
        new CustomEvent("cxmail:draft-updated", {
          detail: {
            account_id: "a",
            old_uid: 1,
            uid: 2,
            folder: "Drafts",
            tool: "another-device",
          },
        }),
      );
    });
    expect(screen.getByText("Keep mine")).toBeTruthy();
    await act(async () => {
      fireEvent.click(send());
      fireEvent.click(screen.getByText("Discard"));
    });
    expect(calls.send).not.toHaveBeenCalled();
    expect(calls.delete).not.toHaveBeenCalled();
  });
});

// Its number is another draft's by then (gotcha #75).
it.each([["Drafts", 0], ["Sent", 1]])("discarding after %s started over deletes %i drafts", async (folder, deleted) => {
  const close = vi.fn();
  render(<ComposeModal defaultTo="one@example.org" defaultBody="<p>Friday</p>" draftContext={draft} onClose={close} />);
  act(() => noteFolderStartedOver({ accountId: "a", folder }));
  await act(async () => { fireEvent.click(screen.getByText("Discard")); });
  await waitFor(() => expect(close).toHaveBeenCalled());
  expect(calls.delete).toHaveBeenCalledTimes(deleted);
});

it("saves an unchanged draft again once the server no longer has it", async () => {
  render(<ComposeModal defaultTo="one@example.org" defaultBody="<p>Friday</p>" draftContext={draft} onClose={vi.fn()} />);
  await screen.findByText("Friday");
  const online = () => act(async () => { window.dispatchEvent(new Event("online")); });
  // On a busy computer the first can come before the window knows what it opened.
  await online();
  calls.editDraft.mockClear();
  await online();
  expect(calls.saveDraft.mock.calls.length + calls.editDraft.mock.calls.length).toBe(0);
  act(() => noteFolderStartedOver({ accountId: "a", folder: "Drafts" }));
  await online();
  await waitFor(() => expect(calls.saveDraft).toHaveBeenCalledTimes(1));
  expect(calls.editDraft).not.toHaveBeenCalled();
});

// A UID means nothing in another account (gotcha #75), and while the new
// account's addresses load, the draft is still in the one it was saved in.
describe("a draft while its From changes", () => {
  const online = () => act(async () => { window.dispatchEvent(new Event("online")); });
  const draftEvent = (uid: number) =>
    act(async () => {
      const detail = { account_id: "a", folder: "Drafts", old_uid: 1, uid, tool: "another-device" };
      window.dispatchEvent(new CustomEvent("cxmail:draft-updated", { detail }));
    });
  /** The draft of "a", with From just set to "b". `arrive` lets the change finish. */
  const changing = async (onClose = vi.fn(), empty = false) => {
    useAccountStore.setState({
      accounts: [{ id: "a", email: "me@example.org" } as Account, { id: "b", email: "you@example.net" } as Account],
    });
    let arrive!: () => void;
    const loaded = new Promise<never[]>((resolve) => { arrive = () => resolve([]); });
    calls.listSendAs.mockImplementation((id: string) => (id === "b" ? loaded : Promise.resolve([])));
    const view = render(
      <ComposeModal
        accountId="a"
        defaultTo={empty ? undefined : "one@example.org"}
        defaultBody={empty ? undefined : "<p>Friday</p>"}
        draftContext={draft}
        onClose={onClose}
        onPopOut={popOut}
        onDraftRefChange={place}
      />,
    );
    if (!empty) await screen.findByText("Friday");
    fireEvent.click(screen.getByLabelText("From address"));
    await act(async () => { fireEvent.click(screen.getByText("you@example.net")); });
    expect(calls.delete).not.toHaveBeenCalled();
    return { ...view, arrive: () => act(async () => arrive()) };
  };
  const popOut = vi.fn();
  const place = vi.fn();

  it("moves to the new account once", async () => {
    const { arrive } = await changing();
    await arrive();
    await online();
    await online();
    expect(calls.delete.mock.calls).toEqual([["a", "Drafts", [1]]]);
    expect(calls.saveDraft.mock.calls.map((call) => call[0])).toEqual(["b"]);
    expect(calls.editDraft).not.toHaveBeenCalled();
    // What another window finds this one by is never a mix of the two.
    expect(place).toHaveBeenLastCalledWith({ folder: "Drafts", uid: 2 }, "b");
    expect(place).not.toHaveBeenCalledWith(expect.objectContaining({ uid: 1 }), "b");
  });

  it("is saved as a new one there by an autosave that gets in first", async () => {
    const { arrive } = await changing();
    await online();
    await waitFor(() => expect(calls.saveDraft).toHaveBeenCalledTimes(1));
    await arrive();
    expect(calls.editDraft).not.toHaveBeenCalled();
    expect(calls.saveDraft.mock.calls[0][0]).toBe("b");
    expect(calls.delete.mock.calls).toEqual([["a", "Drafts", [1]]]);
  });

  it.each([["a", 0], ["b", 1]])("when the Drafts of %s start over, %i drafts are deleted", async (accountId, deleted) => {
    const { arrive } = await changing();
    act(() => noteFolderStartedOver({ accountId, folder: "Drafts" }));
    await arrive();
    await online();
    await waitFor(() => expect(calls.saveDraft).toHaveBeenCalledTimes(1));
    expect(calls.delete).toHaveBeenCalledTimes(deleted);
  });

  it("is discarded where it is", async () => {
    const close = vi.fn();
    await changing(close);
    await act(async () => { fireEvent.click(screen.getByText("Discard")); });
    await waitFor(() => expect(close).toHaveBeenCalled());
    expect(calls.delete.mock.calls).toEqual([["a", "Drafts", [1]]]);
  });

  it("doesn't go out with a number from the other account", async () => {
    await changing();
    await act(async () => { fireEvent.click(send()); });
    expect(await screen.findByText(/draft changed/i)).toBeTruthy();
    expect(calls.send).not.toHaveBeenCalled();
    await waitFor(() => expect(calls.saveDraft).toHaveBeenCalled(), { timeout: 4000 });
    await act(async () => { fireEvent.click(send()); });
    await waitFor(() => expect(calls.send).toHaveBeenCalledTimes(1));
    const [accountId, , , saved] = calls.send.mock.calls[0];
    expect([accountId, saved]).toEqual(["b", { folder: "Drafts", uid: 2 }]);
  });

  it("takes no number along to its own window when it is empty", async () => {
    await changing(vi.fn(), true);
    await act(async () => { fireEvent.click(screen.getByTitle("Pop out")); });
    await waitFor(() => expect(popOut).toHaveBeenCalledWith(expect.anything(), null, "b"));
    expect(calls.delete.mock.calls).toEqual([["a", "Drafts", [1]]]);
  });

  it("another device's newer revision stays until one is chosen", async () => {
    const { arrive } = await changing();
    fireEvent.change(screen.getByPlaceholderText("Subject"), { target: { value: "Mine" } });
    await draftEvent(3);
    await arrive();
    await online();
    expect(calls.delete).not.toHaveBeenCalled();
    await act(async () => { fireEvent.click(screen.getByText("Keep mine")); });
    await waitFor(() => expect(calls.saveDraft).toHaveBeenCalledTimes(1));
    expect(calls.saveDraft.mock.calls[0]).toMatchObject(["b", { subject: "Mine" }]);
    expect(calls.delete.mock.calls).toEqual([["a", "Drafts", [3]]]);
  });

  const theirs = {
    to_list: [{ name: null, email: "one@example.org" }],
    cc_list: [],
    subject: "Theirs",
    sanitized_html: "<p>Monday</p>",
    attachments: [],
  };

  it("moves there as well when the other device's revision is loaded", async () => {
    const { arrive } = await changing();
    calls.fetchBody.mockResolvedValue(theirs);
    fireEvent.change(screen.getByPlaceholderText("Subject"), { target: { value: "Mine" } });
    await draftEvent(3);
    await arrive();
    await act(async () => { fireEvent.click(screen.getByText("Reload")); });
    await screen.findByText("Monday");
    // Nothing is typed after this: the draft moves by itself.
    await waitFor(() => expect(calls.saveDraft).toHaveBeenCalledTimes(1), { timeout: 4000 });
    expect(calls.saveDraft.mock.calls[0]).toMatchObject(["b", { subject: "Theirs" }]);
    expect(calls.delete.mock.calls).toEqual([["a", "Drafts", [3]]]);
  });

  it.each(["asks about", "is loading"])("forgets the revision it %s when its Drafts start over", async (busy) => {
    const { arrive } = await changing();
    let load!: (body: typeof theirs) => void;
    calls.fetchBody.mockReturnValue(new Promise((resolve) => { load = resolve; }));
    fireEvent.change(screen.getByPlaceholderText("Subject"), { target: { value: "Mine" } });
    await draftEvent(3);
    await arrive();
    if (busy === "is loading") await act(async () => { fireEvent.click(screen.getByText("Reload")); });
    await act(async () => noteFolderStartedOver({ accountId: "a", folder: "Drafts" }));
    await act(async () => load(theirs));
    expect(screen.queryByText("Keep mine")).toBeNull();
    // That number is about to be another email's. What was written here is kept.
    await waitFor(() => expect(calls.saveDraft).toHaveBeenCalledTimes(1), { timeout: 4000 });
    expect(calls.saveDraft.mock.calls[0]).toMatchObject(["b", { subject: "Mine" }]);
    expect(calls.delete).not.toHaveBeenCalled();
  });

  it("keeping both leaves the other revision alone, now and later", async () => {
    const { arrive } = await changing();
    const subject = (value: string) => fireEvent.change(screen.getByPlaceholderText("Subject"), { target: { value } });
    subject("Mine");
    await draftEvent(3);
    await arrive();
    await act(async () => { fireEvent.click(screen.getByText("Save both")); });
    await waitFor(() => expect(calls.saveDraft).toHaveBeenCalledTimes(1));
    subject("Mine again");
    await online();
    await waitFor(() => expect(calls.editDraft).toHaveBeenCalledTimes(1));
    expect(calls.editDraft.mock.calls[0].slice(0, 3)).toEqual(["b", "Drafts", 2]);
    expect(calls.delete).not.toHaveBeenCalled();
  });
});

// A minimized window is built again when it's restored.
it("a window restored after its draft was lost saves a new one", async () => {
  render(<ComposeModal defaultTo="one@example.org" defaultBody="<p>Friday</p>" draftContext={draft} draftGone onClose={vi.fn()} />);
  await screen.findByText("Friday");
  await act(async () => { window.dispatchEvent(new Event("online")); });
  await waitFor(() => expect(calls.saveDraft).toHaveBeenCalledTimes(1));
  expect(calls.editDraft).not.toHaveBeenCalled();
});

it("keeps the chosen schedule through the missing attachment warning", async () => {
  render(
    <ComposeModal
      defaultTo="one@example.org"
      defaultBody="<p>I have attached the deck.</p>"
      onClose={vi.fn()}
    />,
  );
  await screen.findByText("I have attached the deck.");
  fireEvent.click(send().nextElementSibling!);
  fireEvent.click(screen.getByText("Tomorrow morning"));
  expect(calls.schedule).not.toHaveBeenCalled();
  fireEvent.click(await screen.findByText("Schedule Anyway"));
  await waitFor(() => expect(calls.schedule).toHaveBeenCalledTimes(1));
  expect(calls.send).not.toHaveBeenCalled();
});
