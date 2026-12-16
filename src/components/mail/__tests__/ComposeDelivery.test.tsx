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

const calls = vi.hoisted(() => ({
  getThread: vi.fn(),
  send: vi.fn(),
  schedule: vi.fn(),
  saveDraft: vi.fn(),
  editDraft: vi.fn(),
  delete: vi.fn(),
}));
vi.mock("@/lib/tauri", () => {
  const empty = async () => [];
  const fallback = new Proxy({}, { get: () => empty });
  const compose = new Proxy(calls, {
    get: (obj, key) => obj[key as keyof typeof obj] ?? empty,
  });
  return {
    api: new Proxy(
      { compose, messages: compose, schedule: compose },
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
