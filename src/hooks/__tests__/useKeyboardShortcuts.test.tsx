import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { act, renderHook } from '@testing-library/react';
import { useKeyboardShortcuts } from '@/hooks/useKeyboardShortcuts';
import { messageSelectionKey, useMailStore } from '@/stores/mailStore';
import { useUIStore } from '@/stores/uiStore';
import { api } from '@/lib/tauri';
import { queueMessageAction } from '@/lib/messageActions';

vi.mock('@/lib/tauri', () => ({
  api: {
    messages: {
      archive: vi.fn(() => Promise.resolve()),
      toggleStar: vi.fn(() => Promise.resolve()),
      toggleMute: vi.fn(() => Promise.resolve()),
      togglePin: vi.fn(() => Promise.resolve()),
      delete: vi.fn(() => Promise.resolve()),
      move: vi.fn(() => Promise.resolve()),
      choose: vi.fn(() => Promise.resolve([[7, 70]])),
    },
    system: { logClientError: vi.fn() },
  },
}));

const msg = { uid: 7, account_id: 'a', folder_name: 'INBOX', is_flagged: false, is_pinned: false };

let editable: HTMLDivElement;
beforeEach(() => {
  useMailStore.setState({
    selectedAccountId: 'a', selectedFolder: 'INBOX', selectedMessageUid: 7,
    selectedMessageAccountId: 'a', messages: [msg, { ...msg, uid: 8 }] as never,
    selectedMessageFolder: null, searchQuery: null, searchResults: [],
    pendingMessageActionKeys: new Set(),
  });
  useUIStore.setState({ toasts: [] });
  editable = document.createElement('div');
  editable.contentEditable = 'true';
  // jsdom does not implement isContentEditable.
  Object.defineProperty(editable, 'isContentEditable', { value: true });
  document.body.appendChild(editable);
});
afterEach(() => {
  editable.remove();
  vi.clearAllMocks();
  vi.useRealTimers();
});

describe('archive and trash shortcuts', () => {
  it('keeps the source mail in place when Undo cancels a keyboard archive', async () => {
    vi.useFakeTimers();
    setup();
    act(() => { press(document.body, { key: 'e', metaKey: true }); });
    const key = messageSelectionKey('a', 7, 'INBOX');
    expect(useMailStore.getState().pendingMessageActionKeys.has(key)).toBe(true);
    expect(useMailStore.getState().selectedMessageUid).toBe(8);
    expect(api.messages.archive).not.toHaveBeenCalled();

    const undo = useUIStore.getState().toasts[0].action;
    expect(undo?.label).toBe('Undo');
    act(() => undo?.onClick());
    await act(async () => { await vi.advanceTimersByTimeAsync(5000); });
    expect(useMailStore.getState().pendingMessageActionKeys.has(key)).toBe(false);
    expect(useMailStore.getState().messages[0].uid).toBe(7);
    expect(api.messages.archive).not.toHaveBeenCalled();
  });

  it('uses the selected search result folder even if the notification is dismissed', async () => {
    vi.useFakeTimers();
    useMailStore.getState().setSearchResults('report', []);
    useMailStore.getState().setSelectedMessage(7, 'a', 'Projects');
    setup();
    act(() => { press(document.body, { key: '#', shiftKey: true }); });
    const toast = useUIStore.getState().toasts[0];
    act(() => useUIStore.getState().removeToast(toast.id));
    await act(async () => { await vi.advanceTimersByTimeAsync(5000); });
    expect(api.messages.delete).toHaveBeenCalledExactlyOnceWith('a', 'Projects', [7], [[7, 70]]);
    expect(useMailStore.getState().messages[0].uid).toBe(7);
  });

  // Which emails were picked is settled at the key press. Asked after the Undo,
  // the folder may have started again and the UID be somebody else's.
  it('ties the action to the folder as it was when the key was pressed', async () => {
    vi.useFakeTimers();
    setup();
    act(() => { press(document.body, { key: 'e', metaKey: true }); });
    expect(api.messages.choose).toHaveBeenCalledExactlyOnceWith('a', 'INBOX', [7]);
    vi.mocked(api.messages.choose).mockResolvedValue([[7, 90]]);
    await act(async () => { await vi.advanceTimersByTimeAsync(5000); });
    expect(api.messages.archive).toHaveBeenCalledExactlyOnceWith('a', 'INBOX', [7], [[7, 70]]);
    vi.mocked(api.messages.choose).mockResolvedValue([[7, 70]]);
  });

  it('and so does moving back to the Inbox', async () => {
    vi.useFakeTimers();
    queueMessageAction({ accountId: 'a', folder: 'Archive' }, [{ uid: 7 } as never], 'inbox');
    await act(async () => { await vi.advanceTimersByTimeAsync(5000); });
    expect(api.messages.move).toHaveBeenCalledExactlyOnceWith('a', 'Archive', [7], 'INBOX', [[7, 70]]);
  });

  it('moves nothing when the picked email is no longer stored', async () => {
    vi.useFakeTimers();
    vi.mocked(api.messages.choose).mockRejectedValueOnce(new Error('reloaded'));
    setup();
    act(() => { press(document.body, { key: 'e', metaKey: true }); });
    await act(async () => { await vi.advanceTimersByTimeAsync(5000); });
    expect(api.messages.archive).not.toHaveBeenCalled();
    expect(useMailStore.getState().pendingMessageActionKeys.size).toBe(0);
    expect(useUIStore.getState().toasts.map((t) => t.message).join()).toContain('Couldn’t archive');
  });
});

function press(target: EventTarget, init: KeyboardEventInit, preventFirst = false) {
  const evt = new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init });
  // Stand in for a closer handler (the compose editor) claiming the key.
  if (preventFirst) target.addEventListener('keydown', (e) => e.preventDefault(), { once: true });
  target.dispatchEvent(evt);
  return evt;
}

function setup() {
  const onCommandPalette = vi.fn();
  renderHook(() => useKeyboardShortcuts({ onCommandPalette, onShortcutSheet: vi.fn() }));
  return { onCommandPalette };
}

describe('useKeyboardShortcuts while typing', () => {
  it('does not run message actions on held-⌘ letters', () => {
    setup();
    press(editable, { key: 's', metaKey: true });
    press(editable, { key: 'm', metaKey: true });
    press(editable, { key: 'j', metaKey: true });
    expect(api.messages.toggleStar).not.toHaveBeenCalled();
    expect(api.messages.toggleMute).not.toHaveBeenCalled();
    expect(useMailStore.getState().selectedMessageUid).toBe(7);
  });

  it('leaves ⌘K to the editor once it has claimed it, and opens the palette otherwise', () => {
    const { onCommandPalette } = setup();
    press(editable, { key: 'k', metaKey: true }, true);
    expect(onCommandPalette).not.toHaveBeenCalled();
    press(editable, { key: 'k', metaKey: true });
    expect(onCommandPalette).toHaveBeenCalledTimes(1);
  });

  it('still runs bare-key message actions outside an editable', () => {
    setup();
    press(document.body, { key: 's' });
    expect(api.messages.toggleStar).toHaveBeenCalledTimes(1);
  });
});

it('keeps keyboard selection and read status scoped to the exact search hit',()=>{
  const sent={...msg,folder_name:'Sent',is_read:false};
  useMailStore.setState({
    searchQuery:'proof', searchResults:[{...msg,is_read:false},{...msg,uid:9},sent] as never,
    pendingMessageActionKeys:new Set([messageSelectionKey('a',9,'INBOX')])
  });
  setup();
  act(()=>{press(document.body,{key:'j'})});
  expect(useMailStore.getState().selectedMessageFolder).toBe('Sent');
  act(()=>useMailStore.getState().markMessageRead(7,'a','Sent'));
  expect(useMailStore.getState().searchResults.map(row=>row.is_read)).toEqual([false,undefined,true]);
  act(()=>{press(document.body,{key:'k'})});
  expect(useMailStore.getState().selectedMessageFolder).toBe('INBOX');
});
