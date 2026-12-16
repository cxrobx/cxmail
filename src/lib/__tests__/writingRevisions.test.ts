import { Editor } from "@tiptap/core";
import StarterKit from "@tiptap/starter-kit";
import { expect, it } from "vitest";
import { captureRewrite } from "../draftEdits";
import {
  chosenText,
  compareRevision,
  installRevision,
} from "../writingRevisions";

it("aligns insertions and deletions without touching unchanged paragraphs", () => {
  const a = "Dear Pat,\n\nThe time has changed.\n\nRegards";
  const b = "I'm following up.\n\nDear Pat,\n\nRegards";
  const lines = compareRevision(a, b);
  expect(lines.filter((line) => line.original !== line.proposed)).toHaveLength(
    2,
  );
  expect(chosenText(lines, new Set())).toBe(a);
  expect(chosenText(lines, new Set([0, 2]))).toBe(b);
});

it("keeps marks and links and restores the rich original until the writer intervenes", () => {
  const editor = new Editor({
    extensions: [StarterKit],
    content:
      '<p><b>Hello</b></p><p>Try <a href="https://example.org">this</a></p><p>Later</p>',
  });
  try {
    const original = editor.getHTML();
    const base = captureRewrite(editor, null)!;
    expect(
      installRevision(editor, base, null, "Hello\n\nTry this\n\nEarlier"),
    ).toBe(true);
    expect(editor.getHTML()).toContain("<strong>Hello</strong>");
    expect(editor.getHTML()).toContain('href="https://example.org"');
    const applied = editor.state.doc;
    expect(installRevision(editor, base, applied, null)).toBe(true);
    expect(editor.getHTML()).toBe(original);
    editor.commands.setContent("<p>Do not overwrite</p>");
    expect(installRevision(editor, base, applied, "Replacement")).toBe(false);
    expect(installRevision(editor, base, applied, null)).toBe(false);
    expect(editor.getText()).toBe("Do not overwrite");
  } finally {
    editor.destroy();
  }
});

it("targets the same selection even if a previous accepted version was longer", () => {
  const editor = new Editor({
    extensions: [StarterKit],
    content: "<p>One two three</p>",
  });
  try {
    const base = captureRewrite(editor, { from: 5, to: 8 })!;
    expect(installRevision(editor, base, null, "long text here")).toBe(true);
    const last = editor.state.doc;
    expect(installRevision(editor, base, last, "<two>")).toBe(true);
    expect(editor.getText()).toBe("One <two> three");
    expect(installRevision(editor, base, editor.state.doc, null)).toBe(true);
    expect(editor.getText()).toBe("One two three");
  } finally {
    editor.destroy();
  }
});
