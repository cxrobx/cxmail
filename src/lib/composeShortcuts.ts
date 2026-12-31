import { Extension } from "@tiptap/core";

/**
 * Extra shortcuts over StarterKit's. ⌘K is handled by the ComposeModal wrapper, since it opens
 * React UI and must work inside styled blocks.
 * Mirrored for styled HTML blocks by `nativeCommandForShortcut` in composeNodes.ts; change the two
 * together.
 */
export const ComposeShortcuts = Extension.create({
  name: "composeShortcuts",
  addKeyboardShortcuts() {
    return {
      // Gmail's strikethrough.
      "Mod-Shift-x": () => this.editor.commands.toggleStrike(),
      // Gmail's quote.
      "Mod-Shift-9": () => this.editor.commands.toggleBlockquote(),
      // Gmail's "remove formatting".
      "Mod-\\": () => this.editor.chain().focus().unsetAllMarks().run(),
    };
  },
});

/** ⌘K / Ctrl+K with no other modifier — the universal "insert link". */
export function isLinkShortcut(e: { key: string; metaKey: boolean; ctrlKey: boolean; shiftKey: boolean; altKey: boolean }): boolean {
  return (e.metaKey || e.ctrlKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "k";
}
