import { mailViews } from "@/lib/mailViews";
import { useEffect, useCallback } from "react";
import { navigableRows } from "./useVisibleRows";
import { useMailStore } from "@/stores/mailStore";
import { useUIStore } from "@/stores/uiStore";
import { useChatStore } from "@/stores/chatStore";
import { api } from "@/lib/tauri";
import { archiveMessage, deleteMessage } from "@/lib/messageActions";

interface ShortcutHandlers {
  onCommandPalette: () => void;
  onShortcutSheet: () => void;
  onToggleSidebar?: () => void;
  blocked?: boolean;
  chatOnly?: boolean;
}

export function useKeyboardShortcuts({ onCommandPalette, onShortcutSheet, onToggleSidebar, blocked, chatOnly }: ShortcutHandlers) {
  const {
    selectedAccountId,
    selectedFolder,
    selectedMessageUid,
    selectedMessageAccountId,
    selectedMessageFolder,
    setSelectedMessage,
    setComposing,
    toggleMessagePin,
    toggleMessageMute,
  } = useMailStore();
  const { toggleSidebar } = useUIStore();

  const handleKeyDown = useCallback(
    (e: KeyboardEvent) => {
      if (blocked || e.defaultPrevented || e.isComposing ||
          document.querySelector('[aria-modal="true"],[role="menu"][data-state="open"],dialog[open]')) return;
      if (chatOnly && !((e.metaKey || e.ctrlKey) && !e.shiftKey && e.key === "l")) return;
      const store = useMailStore.getState();
      const actionAccountId = selectedMessageAccountId ?? selectedAccountId;
      const actionFolder = selectedMessageFolder ?? selectedFolder ?? (selectedMessageAccountId ? "INBOX" : null);
      // Don't trigger in input/textarea/contenteditable
      const target = e.target as HTMLElement;
      const inEditable =
        target.tagName === "SELECT" ||
        target.tagName === "INPUT" ||
        target.tagName === "TEXTAREA" ||
        target.isContentEditable;
      if (inEditable) {
        // Only handle Cmd/Ctrl combos in inputs
        if (!e.metaKey && !e.ctrlKey) return;
        // The field already acted on it — ⌘K opening the compose link field,
        // ⌘\ clearing formatting. Don't also run the app-wide binding.
        if (e.defaultPrevented) return;
      }

      // Cmd+K / Cmd+P — command palette
      if ((e.metaKey || e.ctrlKey) && (e.key === "k" || e.key === "p")) {
        e.preventDefault();
        onCommandPalette();
        return;
      }

      // Cmd+N — compose
      if ((e.metaKey || e.ctrlKey) && e.key === "n") {
        e.preventDefault();
        setComposing(true);
        return;
      }

      // Cmd+\ — toggle sidebar
      if ((e.metaKey || e.ctrlKey) && e.key === "\\") {
        e.preventDefault();
        (onToggleSidebar ?? toggleSidebar)();
        return;
      }

      // Cmd+L — toggle Chat. Above the typing guard so it also
      // closes the panel from inside its own input.
      if ((e.metaKey || e.ctrlKey) && !e.shiftKey && e.key === "l") {
        e.preventDefault();
        useChatStore.getState().toggle();
        return;
      }

      // Past here every binding is a message action. While typing, a held ⌘
      // must not reach them: ⌘S starred the selected message, ⌘M muted it and
      // jumped to the next, ⌘J changed the selection under a reply.
      if (inEditable || store.isComposing || store.inlineComposeTarget || e.altKey) return;
      if ((e.metaKey || e.ctrlKey) && !e.shiftKey && /^[1-9]$/.test(e.key)) {
        const entry = mailViews[Number(e.key)-2];
        if (e.key === "1" || entry) {
          e.preventDefault();
          if (entry) store.setSpecialView(entry.view);
          else store.setUnifiedInbox();
        }
        return;
      }
      if ((e.metaKey || e.ctrlKey) && e.key !== "e") return;

      // / — focus search (stable data attribute, not the placeholder text —
      // matching on placeholder broke silently when the copy changed)
      if (e.key === "/" && !e.metaKey && !e.ctrlKey) {
        e.preventDefault();
        const searchInput = document.querySelector<HTMLInputElement>(
          "[data-search-input]"
        );
        searchInput?.focus();
        return;
      }

      // c — compose
      if (e.key === "c" && !e.metaKey && !e.ctrlKey) {
        e.preventDefault();
        setComposing(true);
        return;
      }

      const messages = navigableRows(store);
      const selectedMessage = messages.find(row => row.uid === selectedMessageUid &&
        (row.account_id ?? selectedAccountId) === actionAccountId &&
        (row.folder_name ?? selectedFolder ?? "INBOX") === actionFolder);
      // j/k — navigate messages
      if (e.key === "j" || e.key === "k") {
        e.preventDefault();
        if (!messages.length) return;
        const index = selectedMessage ? messages.indexOf(selectedMessage) : -1;
        const next = messages[Math.max(0, Math.min(messages.length - 1, index + (e.key === "j" ? 1 : -1)))];
        setSelectedMessage(next.uid, next.account_id ?? selectedAccountId, next.folder_name ?? selectedFolder ?? "INBOX");
        return;
      }

      // Archive and Trash share the same Undo window as the reader and list.
      if (actionAccountId && actionFolder && selectedMessageUid !== null) {
        const context = { accountId: actionAccountId, folder: actionFolder, uid: selectedMessageUid };
        if (e.key === "e" && !e.repeat && (e.metaKey || e.ctrlKey)) {
          e.preventDefault();
          archiveMessage(context);
          return;
        }
        if (e.key === "#" && !e.repeat) {
          e.preventDefault();
          deleteMessage(context);
          return;
        }
      }

      // r — reply to message
      if (e.key === "r" && !e.metaKey && !e.ctrlKey && selectedMessageUid) {
        e.preventDefault();
        window.dispatchEvent(new CustomEvent("cxmail:compose-reply"));
        return;
      }

      // s — toggle star
      if (e.key === "s" && actionAccountId && actionFolder && selectedMessageUid) {
        e.preventDefault();
        if (selectedMessage?.is_flagged !== undefined) {
          api.messages
            .toggleStar(
              actionAccountId,
              actionFolder,
              selectedMessageUid,
              !selectedMessage.is_flagged,
            )
            .catch(console.error);
        }
        return;
      }

      // p — toggle pin. Bare key only: ⌘P belongs to the palette branch above
      // (which returns first), and this guard keeps that contract explicit.
      if (e.key === "p" && !e.metaKey && !e.ctrlKey && actionAccountId && actionFolder && selectedMessageUid) {
        e.preventDefault();
        if (selectedMessage?.is_pinned !== undefined) {
          api.messages
            .togglePin(
              actionAccountId,
              actionFolder,
              selectedMessageUid,
              !selectedMessage.is_pinned,
            )
            .catch(console.error);
          toggleMessagePin(selectedMessageUid, actionAccountId);
        }
        return;
      }

      // m — toggle mute
      if (e.key === "m" && actionAccountId && actionFolder && selectedMessageUid) {
        e.preventDefault();
        api.messages
          .toggleMute(actionAccountId, actionFolder, selectedMessageUid, true)
          .catch(console.error);
        toggleMessageMute(selectedMessageUid, actionAccountId);
        const idx = selectedMessage ? messages.indexOf(selectedMessage) : -1;
        const next = messages[idx + 1] ?? messages[idx - 1];
        setSelectedMessage(next?.uid ?? null, next?.account_id, next?.folder_name);
        return;
      }

      // ? — shortcut cheatsheet
      if (e.key === "?" && !e.metaKey && !e.ctrlKey) {
        e.preventDefault();
        onShortcutSheet();
        return;
      }

      // Escape — deselect message
      if (e.key === "Escape") {
        setSelectedMessage(null);
        return;
      }
    },
    [
      selectedAccountId,
      selectedFolder,
      selectedMessageUid,
      selectedMessageAccountId,
      selectedMessageFolder,
        setSelectedMessage,
      setComposing,
      toggleSidebar,
      toggleMessagePin,
      toggleMessageMute,
      blocked, chatOnly,
      onToggleSidebar,
      onCommandPalette,
      onShortcutSheet,
    ]
  );

  useEffect(() => {
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [handleKeyDown]);
}
