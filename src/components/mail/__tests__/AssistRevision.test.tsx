import { fireEvent, render, screen, within } from "@testing-library/react";
import { Editor } from "@tiptap/core";
import StarterKit from "@tiptap/starter-kit";
import { afterEach, expect, it, vi } from "vitest";
import { api } from "@/lib/tauri";
import AIAssistPanel from "../AIAssistPanel";

vi.mock("@/lib/tauri", () => ({
  api: {
    ai: { generateCompose: vi.fn(), rewriteText: vi.fn(), proofread: vi.fn() },
    system: { logClientError: vi.fn() },
  },
}));

const original = HTMLElement.prototype.scrollTo;
afterEach(() => {
  HTMLElement.prototype.scrollTo = original;
  vi.clearAllMocks();
});

it("revises the proposed text and only learns from an applied full draft", async () => {
  HTMLElement.prototype.scrollTo = vi.fn();
  const editor = new Editor({ extensions: [StarterKit], content: "<p></p>" });
  const accepted = vi.fn();
  vi.mocked(api.ai.generateCompose).mockResolvedValue("Initial candidate");
  vi.mocked(api.ai.rewriteText).mockResolvedValue("Revised candidate");
  try {
    render(
      <AIAssistPanel
        open
        onClose={vi.fn()}
        editor={editor}
        selection={null}
        accountId="a"
        recipientEmail="sam@example.org"
        subject="Test"
        onSubjectChange={vi.fn()}
        launch={{
          mode: "chat",
          chat: {
            kind: "draft",
            instruction: "Write an update",
            autoRun: true,
          },
        }}
        getDraft={vi.fn()}
        onAIDraftApplied={accepted}
      />,
    );
    await screen.findByText("Initial candidate");
    fireEvent.change(screen.getByPlaceholderText("Describe the change…"), {
      target: { value: "Shorter" },
    });
    fireEvent.click(screen.getByLabelText("Send"));
    const candidate = await screen.findByText("Revised candidate");
    expect(api.ai.rewriteText).toHaveBeenCalledWith(
      "Initial candidate",
      "Shorter",
    );
    expect(accepted).not.toHaveBeenCalled();
    fireEvent.click(
      within(candidate.parentElement!).getByText("Replace draft"),
    );
    expect(accepted).toHaveBeenCalledWith("Revised candidate");
    editor.commands.setContent("<p>My revision</p>");
    fireEvent.click(screen.getAllByText("Replace draft")[0]);
    expect(editor.getText()).toBe("My revision");
    expect(accepted).toHaveBeenCalledTimes(1);
  } finally {
    editor.destroy();
  }
});

it("reviews changes one at a time and restores original formatting without training on a fragment", async () => {
  HTMLElement.prototype.scrollTo = vi.fn();
  const editor = new Editor({
    extensions: [StarterKit],
    content: "<p><strong>Original</strong></p><p>Keep me</p>",
  });
  const accepted = vi.fn();
  vi.mocked(api.ai.rewriteText).mockResolvedValue("First edit\n\nSecond edit");
  try {
    render(
      <AIAssistPanel
        open
        onClose={vi.fn()}
        editor={editor}
        selection={null}
        accountId="a"
        recipientEmail="sam@example.org"
        subject="Test"
        onSubjectChange={vi.fn()}
        launch={{
          mode: "chat",
          chat: { kind: "rewrite", instruction: "Shorter", autoRun: true },
        }}
        getDraft={vi.fn()}
        onAIDraftApplied={accepted}
      />,
    );
    fireEvent.click(await screen.findByText("Compare"));
    fireEvent.click(screen.getAllByText("Accept change")[0]);
    fireEvent.click(screen.getByText("Apply selected (1)"));
    expect(editor.getText()).toBe("First edit\n\nKeep me");
    expect(accepted).not.toHaveBeenCalled();
    fireEvent.click(screen.getByText("Restore original"));
    expect(editor.getHTML()).toBe(
      "<p><strong>Original</strong></p><p>Keep me</p>",
    );
  } finally {
    editor.destroy();
  }
});

it("starts a fresh review when a second menu action replaces a pending request", async () => {
  HTMLElement.prototype.scrollTo = vi.fn();
  const editor = new Editor({
    extensions: [StarterKit],
    content: "<p>Review this draft</p>",
  });
  const props = {
    open: true,
    editor,
    onClose: vi.fn(),
    selection: null,
    accountId: "a",
    subject: "Draft",
    onSubjectChange: vi.fn(),
    getDraft: vi.fn(),
  };
  let finish!: (text: string) => void;
  vi.mocked(api.ai.rewriteText).mockReturnValueOnce(
    new Promise((resolve) => {
      finish = resolve;
    }),
  );
  vi.mocked(api.ai.proofread).mockResolvedValueOnce("Reviewed.");
  try {
    const { rerender } = render(
      <AIAssistPanel
        {...props}
        launch={{
          session: 1,
          mode: "chat",
          chat: { kind: "rewrite", instruction: "Friendly", autoRun: true },
        }}
      />,
    );
    rerender(
      <AIAssistPanel
        {...props}
        launch={{
          session: 2,
          mode: "chat",
          chat: { kind: "proofread", instruction: "Proofread", autoRun: true },
        }}
      />,
    );
    finish("Outdated");
    await screen.findByText("Reviewed.");
    expect(api.ai.proofread).toHaveBeenCalledWith("Review this draft");
    expect(screen.queryByText("Outdated")).toBeNull();
  } finally {
    editor.destroy();
  }
});
