/**
 * Editor operations for the AI Assist panel's Apply buttons, testable under jsdom. jsdom can't
 * model focus or selection (gotcha #33), so everything addresses by position.
 */
import type { Editor } from "@tiptap/react";
import { installRevision } from "./writingRevisions";

export interface TextRange {
  from: number;
  to: number;
}

/** Node types that mark the end of the user's own prose. */
const TRAILING_BLOCKS = new Set(["signatureBlock", "quotedBlock"]);

/**
 * End of the user's own body, before signature or quote; appending at `doc.content.size` would
 * land after the signature.
 */
export function bodyEndPos(editor: Editor): number {
  const { doc } = editor.state;
  let end = doc.content.size;
  doc.descendants((node, pos) => {
    if (TRAILING_BLOCKS.has(node.type.name)) {
      end = Math.min(end, pos);
      return false;
    }
    return true;
  });
  return end;
}

function normalize(s: string): string {
  return s.replace(/\s+/g, " ").trim();
}

/**
 * First an exact match within one text node, then a whitespace-normalized match per block (quote
 * split by marks).
 * Returns null rather than guessing, so the wrong text is never edited.
 */
export function findTextRange(editor: Editor, needle: string): TextRange | null {
  const target = needle.trim();
  if (!target) return null;
  const { doc } = editor.state;

  let hit: TextRange | null = null;

  doc.descendants((node, pos) => {
    if (hit) return false;
    if (node.isText && node.text) {
      const i = node.text.indexOf(target);
      if (i !== -1) {
        hit = { from: pos + i, to: pos + i + target.length };
        return false;
      }
    }
    return true;
  });
  if (hit) return hit;

  const wanted = normalize(target);
  if (!wanted) return null;

  doc.descendants((node, pos) => {
    if (hit) return false;
    // Leaf blocks only — a match on an ancestor would select the whole doc.
    if (node.isTextblock && normalize(node.textContent).includes(wanted)) {
      hit = { from: pos + 1, to: pos + 1 + node.content.size };
      return false;
    }
    return true;
  });

  return hit;
}

/**
 * Returns false if the text can no longer be found (edited since review), so an Apply that does
 * nothing is visible.
 */
export function replaceText(editor: Editor, needle: string, replacement: string): boolean {
  const range = findTextRange(editor, needle);
  if (!range) return false;
  editor
    .chain()
    .focus()
    .insertContentAt({ from: range.from, to: range.to }, replacement)
    .run();
  return true;
}

/** Add a paragraph at the end of the body, before any signature. */
export function appendParagraph(editor: Editor, text: string): void {
  const at = bodyEndPos(editor);
  editor
    .chain()
    .focus()
    .insertContentAt(at, { type: "paragraph", content: [{ type: "text", text }] })
    .run();
}

/**
 * Selects and scrolls to `needle`. Selection, not a decoration plugin, which would need remapping
 * through every transaction.
 */
export function locateText(editor: Editor, needle: string): boolean {
  const range = findTextRange(editor, needle);
  if (!range) return false;
  editor.chain().focus().setTextSelection(range).scrollIntoView().run();
  return true;
}

/** Capture the authored range before inference. Never use a later selection
 * to apply a response, and never flatten a designed block or inline image. */
export function captureRewrite(editor: Editor, selection: TextRange | null) {
  const doc = editor.state.doc;
  const end = bodyEndPos(editor);
  const range = selection && selection.from !== selection.to
    ? { from: selection.from, to: selection.to }
    : { from: 0, to: end };
  if (range.from < 0 || range.to > end || range.to < range.from) return null;
  let protectedContent = false;
  doc.nodesBetween(range.from, range.to, (node) => {
    if (node.type.name === "htmlBlock" || node.type.name === "image") protectedContent = true;
  });
  if (protectedContent) return null;
  return { doc, range, text: doc.textBetween(range.from, range.to, "\n\n", "\n") };
}

export function applyRewrite(
  editor: Editor,
  snapshot: ReturnType<typeof captureRewrite>,
  text: string,
): boolean {
  return !!snapshot && installRevision(editor, snapshot, null, text);
}
