import { Node } from "@tiptap/core";

// Atomic nodes that keep raw HTML in an `html` attribute, the only way arbitrary email HTML
// survives the round-trip; TipTap's parser would drop it.
// Signature and quoted blocks are sealed. HtmlBlock is the exception (see `editable` below).

export const HTML_BLOCK_CLASS = "cx-html-block";

// In editable blocks native contentEditable handles typing, so the node's `html` goes stale.
// Anything that serializes the editor must call `flushHtmlBlockEdits()` first;
// `buildOutgoingEmail()` in ComposeModal is that choke point.
const pendingBlockFlushes = new Set<() => void>();

/** Push every pending in-block edit into the ProseMirror document, synchronously. */
export function flushHtmlBlockEdits(): void {
  // Iterate a copy: a flush dispatches a transaction, whose "update" listeners
  // can re-enter this function. Each flush is a no-op when nothing is dirty, so
  // the re-entrant pass terminates immediately.
  for (const flush of Array.from(pendingBlockFlushes)) flush();
}

/**
 * Formatting commands must branch on this: ProseMirror's selection is stale inside a block, so
 * `toggleBold()` would apply somewhere else.
 */
export function isEditingHtmlBlock(): boolean {
  if (typeof document === "undefined") return false;
  const sel = document.getSelection();
  const anchor = sel?.anchorNode;
  if (!anchor) return false;
  const el = anchor.nodeType === 1 ? (anchor as Element) : anchor.parentElement;
  return !!el?.closest(`div.${HTML_BLOCK_CLASS}`);
}

/**
 * Restore also refocuses the editing host, because `document.execCommand` silently does nothing
 * without one. Returns null if there is nothing to restore.
 */
export function captureCaret(): (() => void) | null {
  if (typeof document === "undefined") return null;
  const sel = document.getSelection();
  if (!sel || sel.rangeCount === 0) return null;
  const range = sel.getRangeAt(0).cloneRange();
  const anchor = range.commonAncestorContainer;
  const el = anchor.nodeType === 1 ? (anchor as Element) : anchor.parentElement;
  const host = el?.closest('[contenteditable="true"]') as HTMLElement | null;
  return () => {
    host?.focus();
    const after = document.getSelection();
    if (!after) return;
    after.removeAllRanges();
    after.addRange(range);
  };
}

/** Insert text at the caret without importing any foreign markup. */
function insertPlainTextAtCaret(text: string): void {
  // execCommand keeps the insertion in the browser's native undo stack, which is
  // what Cmd+Z uses inside a block. It's absent in jsdom, hence the fallback.
  try {
    if (typeof document.execCommand === "function" && document.execCommand("insertText", false, text)) {
      return;
    }
  } catch {
    // fall through
  }
  const sel = document.getSelection();
  if (!sel || sel.rangeCount === 0) return;
  const range = sel.getRangeAt(0);
  range.deleteContents();
  const node = document.createTextNode(text);
  range.insertNode(node);
  range.setStartAfter(node);
  range.collapse(true);
  sel.removeAllRanges();
  sel.addRange(range);
}

/**
 * Bound by hand in editable blocks: ProseMirror never sees the keys, and macOS gives a WKWebView
 * with no Format menu no Cmd+B.
 */
function nativeCommandForShortcut(e: KeyboardEvent): string | null {
  // Cmd on macOS, Ctrl elsewhere. Alt combinations belong to other commands.
  // ⌘K is deliberately absent: it opens the link field, which the compose
  // editor's wrapper handles for plain text and blocks alike.
  if (!(e.metaKey || e.ctrlKey) || e.altKey) return null;
  if (e.shiftKey) {
    // e.code, not e.key: Shift turns "7" into "&" on a US layout.
    switch (e.code) {
      case "KeyS":
      case "KeyX":
        return "strikeThrough";
      case "Digit7":
        return "insertOrderedList";
      case "Digit8":
        return "insertUnorderedList";
      default:
        return null;
    }
  }
  switch (e.key.toLowerCase()) {
    case "b":
      return "bold";
    case "i":
      return "italic";
    case "u":
      return "underline";
    case "\\":
      return "removeFormat";
    default:
      return null;
  }
}

interface AtomicBlockOptions {
  name: string;
  tagName: "div" | "blockquote";
  marker: string; // e.g., "data-cx-signature"
  className: string;
  /**
   * Let the user type inside the block. The subtree becomes its own native
   * editing host and ProseMirror is told to ignore everything that happens in
   * it; edits are synced back into the `html` attribute by the node view.
   */
  editable?: boolean;
}

function createAtomicBlock({ name, tagName, marker, className, editable = false }: AtomicBlockOptions) {
  return Node.create({
    name,
    group: "block",
    atom: true,
    selectable: true,
    defining: true,
    // StarterKit's Blockquote (priority 100) would otherwise win over `blockquote[data-cx-quote]`
    // and flatten the quote; SignatureBlock gets the same precaution.
    priority: 1000,

    addAttributes() {
      return {
        html: {
          default: "",
          parseHTML: (el: HTMLElement) => el.innerHTML,
          // Don't surface `html` as a DOM attribute — it's content, not metadata.
          renderHTML: () => ({}),
        },
      };
    },

    parseHTML() {
      return [
        { tag: `${tagName}[${marker}="1"]` },
        // Legacy selector covers content saved before this refactor.
        { tag: `${tagName}.${className}` },
      ];
    },

    // Returning a real DOM element (not a JSON DOMOutputSpec) lets us inject
    // the raw inner HTML so prosemirror's DOMSerializer captures it verbatim
    // when the editor produces getHTML() output.
    renderHTML({ node, HTMLAttributes }) {
      const dom = document.createElement(tagName);
      dom.setAttribute(marker, "1");
      dom.className = className;
      for (const [key, value] of Object.entries(HTMLAttributes)) {
        if (key === "html" || value == null) continue;
        dom.setAttribute(key, String(value));
      }
      const raw = (node.attrs as { html?: string }).html ?? "";
      dom.innerHTML = raw;
      return { dom };
    },

    addNodeView() {
      return ({ node, editor, getPos }) => {
        const dom = document.createElement(tagName);
        dom.setAttribute(marker, "1");
        dom.className = className;
        const html = (node.attrs as { html?: string }).html ?? "";

        if (!editable) {
          // Block edits inside the node so arbitrary email HTML doesn't get
          // mangled by ProseMirror selection / input handling.
          dom.innerHTML = html;
          dom.setAttribute("contenteditable", "false");
          return { dom };
        }

        // Editable content lives in a CHILD of an uneditable root: nested directly, keys target
        // ProseMirror and the first keystroke replaces the whole card.
        // The wrapper is node-view-only. Use setAttribute, not `.contentEditable`: ProseMirror
        // checks the ATTRIBUTE, and jsdom doesn't reflect the property.
        dom.setAttribute("contenteditable", "false");

        const host = document.createElement("div");
        host.setAttribute("contenteditable", "true");
        host.setAttribute("data-cx-html-body", "1");
        host.spellcheck = true;
        host.innerHTML = html;
        dom.appendChild(host);

        // The last `html` value this view and the document agree on. It's how
        // update() tells our own echo (leave the DOM and the caret alone) from a
        // genuine external change like an MCP live-reload (adopt it).
        let syncedHtml = html;
        let timer: ReturnType<typeof setTimeout> | null = null;
        let dirty = false;

        const push = () => {
          if (timer) {
            clearTimeout(timer);
            timer = null;
          }
          if (!dirty) return;
          dirty = false;

          const edited = host.innerHTML;
          if (edited === syncedHtml) return;

          const pos = typeof getPos === "function" ? getPos() : undefined;
          if (typeof pos !== "number") return;
          const { view } = editor;
          const target = view.state.doc.nodeAt(pos);
          if (!target || target.type.name !== name) return;

          // Dispatching would re-sync ProseMirror's stale selection into the DOM and yank the
          // caret out; the DOM range survives because update() leaves nodes in place on an echo.
          const sel = document.getSelection();
          const savedRange =
            sel && sel.rangeCount > 0 && host.contains(sel.anchorNode)
              ? sel.getRangeAt(0).cloneRange()
              : null;

          syncedHtml = edited;
          view.dispatch(view.state.tr.setNodeAttribute(pos, "html", edited));

          if (savedRange) {
            const after = document.getSelection();
            if (after) {
              after.removeAllRanges();
              after.addRange(savedRange);
            }
          }
        };

        const markDirty = () => {
          dirty = true;
          if (timer) clearTimeout(timer);
          timer = setTimeout(push, 250);
        };

        // `dom` is a union of element types, so addEventListener resolves to the
        // untyped overload — hence the Event parameter and the cast.
        const onPaste = (e: Event) => {
          // Styled paste would drop foreign CSS (Word/Gmail wrappers) into a
          // design that's meant to stay exactly as authored.
          e.preventDefault();
          const text = (e as ClipboardEvent).clipboardData?.getData("text/plain") ?? "";
          if (text) insertPlainTextAtCaret(text);
          markDirty();
        };

        const onDrop = (e: Event) => e.preventDefault();

        const onKeyDown = (e: Event) => {
          const ev = e as KeyboardEvent;
          const command = nativeCommandForShortcut(ev);
          if (!command) return;
          // Claim the key even if the command throws: a half-handled shortcut
          // that also falls through to a native binding would toggle twice.
          ev.preventDefault();
          try {
            document.execCommand(command, false);
          } catch (err) {
            console.error(`Native ${command} failed inside styled block:`, err);
            return;
          }
          // execCommand fires `input` in a real browser, but not in every
          // environment — and a formatting edit that never reaches the `html`
          // attribute is a formatting edit that never gets sent.
          markDirty();
        };

        host.addEventListener("input", markDirty);
        host.addEventListener("keydown", onKeyDown);
        host.addEventListener("blur", push, true);
        host.addEventListener("paste", onPaste);
        host.addEventListener("drop", onDrop);
        pendingBlockFlushes.add(push);

        return {
          dom,
          // `contentDOM` stays undefined on purpose: naming the host would hand
          // it back to ProseMirror to parse, which is the flattening this whole
          // node exists to avoid.

          update: (updatedNode) => {
            if (updatedNode.type.name !== name) return false;
            const incoming = (updatedNode.attrs as { html?: string }).html ?? "";
            // Our own edit coming back around. Rewriting innerHTML here would
            // destroy the text nodes the caret lives in, so don't.
            if (incoming === syncedHtml) return true;
            syncedHtml = incoming;
            host.innerHTML = incoming;
            return true;
          },

          // ProseMirror keeps a NodeSelection on the block (its own mousedown
          // handling is stopped, so nothing moves it) and would otherwise paint
          // the whole card as selected while the user types inside it.
          selectNode: () => {},
          deselectNode: () => {},

          // Everything inside the block is the browser's business, not
          // ProseMirror's — including selection changes, which is what keeps it
          // from re-parsing a subtree its schema can't represent.
          stopEvent: () => true,
          ignoreMutation: () => true,

          destroy: () => {
            if (timer) clearTimeout(timer);
            host.removeEventListener("input", markDirty);
            host.removeEventListener("keydown", onKeyDown);
            host.removeEventListener("blur", push, true);
            host.removeEventListener("paste", onPaste);
            host.removeEventListener("drop", onDrop);
            pendingBlockFlushes.delete(push);
          },
        };
      };
    },
  });
}

export const SignatureBlock = createAtomicBlock({
  name: "signatureBlock",
  tagName: "div",
  marker: "data-cx-signature",
  className: "email-signature",
});

export const QuotedBlock = createAtomicBlock({
  name: "quotedBlock",
  tagName: "blockquote",
  marker: "data-cx-quote",
  className: "cx-quote",
});

// Rich HTML block for MCP `layout: "card" | "rich"` drafts. ammonia strips `data-cx-html` but
// keeps `class`, so `div.cx-html-block` re-claims it on reopen.
// Unlike the others it is editable (typo fixes keep inline styles); structural changes belong to
// whoever authored the HTML.
export const HtmlBlock = createAtomicBlock({
  name: "htmlBlock",
  tagName: "div",
  marker: "data-cx-html",
  className: HTML_BLOCK_CLASS,
  editable: true,
});
