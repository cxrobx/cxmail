import type { Editor } from "@tiptap/react";
import type { captureRewrite } from "./draftEdits";
import { plainToHtmlParagraphs } from "./utils";

export type Baseline = NonNullable<ReturnType<typeof captureRewrite>>;
export interface ChangeLine {
  original?: string;
  proposed?: string;
  index?: number;
}

function paragraphs(text: string) {
  return text
    .replace(/\r\n/g, "\n")
    .split(/\n{2,}/)
    .map((line) => line.trim())
    .filter(Boolean);
}

/** Align unchanged paragraphs before pairing replacements. This keeps an
 * insertion at the top from turning every following line into a change. */
export function compareRevision(before: string, after: string): ChangeLine[] {
  const a = paragraphs(before);
  const b = paragraphs(after);
  if (a.length > 256 || b.length > 256)
    return [{ original: before, proposed: after }];
  const common = Array.from(
    { length: a.length + 1 },
    () => new Uint16Array(b.length + 1),
  );
  for (let i = a.length - 1; i >= 0; i--)
    for (let j = b.length - 1; j >= 0; j--) {
      common[i][j] =
        a[i] === b[j]
          ? 1 + common[i + 1][j + 1]
          : Math.max(common[i + 1][j], common[i][j + 1]);
    }
  const lines: ChangeLine[] = [];
  let i = 0,
    j = 0;
  while (i < a.length || j < b.length) {
    const start = i,
      next = j;
    while ((i < a.length || j < b.length) && a[i] !== b[j]) {
      if (
        j === b.length ||
        (i < a.length && common[i + 1][j] >= common[i][j + 1])
      )
        i++;
      else j++;
    }
    for (let k = 0; k < Math.max(i - start, j - next); k++) {
      const index = start + k < i ? start + k : undefined;
      lines.push({
        index,
        original: index === undefined ? undefined : a[index],
        proposed: next + k < j ? b[next + k] : undefined,
      });
    }
    if (i < a.length && j < b.length)
      lines.push({ index: i, original: a[i++], proposed: b[j++] });
  }
  return lines;
}

export function chosenText(lines: ChangeLine[], accepted: Set<number>) {
  return lines
    .map((line, i) => (accepted.has(i) ? line.proposed : line.original))
    .filter(Boolean)
    .join("\n\n");
}

/** Reconstruct one candidate from the same immutable document every time.
 * Only this session's last applied revision or the original may be replaced.
 * Reverting restores all marks and custom nodes, including the signature. */
export function installRevision(
  editor: Editor,
  base: Baseline,
  lastApplied: Baseline["doc"] | null,
  text: string | null,
) {
  if (
    editor.isDestroyed ||
    !(editor.state.doc.eq(base.doc) || lastApplied?.eq(editor.state.doc))
  )
    return false;
  if (text !== null && !text.trim()) return false;
  const tr = editor.state.tr;
  if (!editor.state.doc.eq(base.doc))
    tr.replaceWith(0, tr.doc.content.size, base.doc.content);
  if (text === null) {
    editor.view.dispatch(tr);
    return true;
  }
  // Preserve links and formatting in unchanged paragraphs. Selections and
  // complex structures use the original captured range in the same transaction.
  const from = base.doc.resolve(base.range.from);
  const to = base.doc.resolve(base.range.to);
  if (
    from.parent.inlineContent &&
    from.sameParent(to) &&
    !text.includes("\n")
  ) {
    tr.insertText(text, base.range.from, base.range.to);
    editor.view.dispatch(tr);
    return true;
  }
  const old = base.doc.slice(base.range.from, base.range.to).content;
  const lines = compareRevision(base.text, text);
  const oldText = paragraphs(base.text);
  if (
    base.range.from === 0 &&
    old.childCount === oldText.length &&
    (editor.schema.nodes.hardBreak || !text.includes("\n")) &&
    oldText.every(
      (line, i) =>
        old.child(i).type.name === "paragraph" &&
        old.child(i).textContent.trim() === line,
    )
  ) {
    const nodes = lines.flatMap((line) => {
      if (!line.proposed) return [];
      if (line.index !== undefined && line.original === line.proposed)
        return [old.child(line.index)];
      const content = line.proposed
        .split("\n")
        .flatMap((part, i) => [
          ...(i ? [editor.schema.nodes.hardBreak.create()] : []),
          ...(part ? [editor.schema.text(part)] : []),
        ]);
      return [editor.schema.nodes.paragraph.create(null, content)];
    });
    tr.replaceWith(base.range.from, base.range.to, nodes);
    editor.view.dispatch(tr);
    return true;
  }
  const chain = editor.chain();
  if (!editor.state.doc.eq(base.doc))
    chain.command(({ tr }) => {
      tr.replaceWith(0, tr.doc.content.size, base.doc.content);
      return true;
    });
  return chain.insertContentAt(base.range, plainToHtmlParagraphs(text)).run();
}
