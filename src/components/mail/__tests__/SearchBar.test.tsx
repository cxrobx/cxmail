import { describe, it, expect, vi, beforeEach } from 'vitest';
import { act, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import SearchBar from '@/components/mail/SearchBar';
import { useMailStore } from '@/stores/mailStore';
import { useUIStore } from '@/stores/uiStore';
import { useAccountStore } from '@/stores/accountStore';
import { useMailPreferences } from '@/stores/mailPreferences';
import { api } from '@/lib/tauri';
import type { Account, SearchResult } from '@/types/email';

// Mock the tauri api module
vi.mock('@/lib/tauri', () => ({
  api: {
    intelligence: { answer: vi.fn() },
    messages: {
      aiSearch: vi.fn(),
      search: vi.fn(),
      searchContacts: vi.fn(),
      searchWithFilters: vi.fn(),
      serverSearch: vi.fn(),
    },
  },
}));

const sampleResult: SearchResult = {
  account_id: 'acc-1',
  folder_name: 'INBOX',
  uid: 7,
  subject: 'Budget review',
  from_name: 'Sarah',
  from_email: 'sarah@x.com',
  date: '2026-06-01T10:00:00Z',
  snippet: 'the budget numbers',
  is_read: true,
  has_attachments: false,
  score: 1,
};

function account(id: string, group: string | null, hidden = false): Account {
  return {
    id,
    email: `${id}@example.com`,
    display_name: null,
    provider: 'gmail',
    imap_host: 'imap.gmail.com',
    imap_port: 993,
    smtp_host: 'smtp.gmail.com',
    smtp_port: 587,
    imap_security: 'implicit',
    smtp_security: 'starttls',
    imap_username: null,
    smtp_username: null,
    color: null,
    is_active: true,
    sort_order: 0,
    group_name: group,
    notify_enabled: true,
    track_opens_enabled: false,
    hidden_from_aggregates: hidden,
    triage_enabled: false,
  campaign_sender: false,
  };
}

describe('SearchBar', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    useAccountStore.setState({
      accounts: [account('acc-visible', 'BUSINESS'), account('acc-hidden', 'BUSINESS', true)],
    });
    useMailStore.setState({
      isUnifiedInbox: true,
      specialView: null,
      selectedGroupId: null,
      selectedAccountId: null,
      selectedAccountGroup: null,
    });
    vi.mocked(api.messages.search).mockResolvedValue([]);
    vi.mocked(api.messages.searchContacts).mockResolvedValue([]);
    vi.mocked(api.messages.serverSearch).mockResolvedValue([]);
    vi.mocked(api.messages.aiSearch).mockResolvedValue({
      results: [],
      applied_filters: [],
      used_ai: false,
      ai_failed: false,
    });
    useMailStore.getState().clearSearch();
    useUIStore.setState({ recentSearches: [] });
  });

  it('renders the search input with the stable data attribute for the / shortcut', () => {
    render(<SearchBar />);
    const input = screen.getByPlaceholderText(/search emails/i);
    expect(input).toBeInTheDocument();
    expect(input).toHaveAttribute('type', 'text');
    expect(input).toHaveAttribute('data-search-input');
  });

  it('updates input value when typing', async () => {
    const user = userEvent.setup();
    render(<SearchBar />);

    const input = screen.getByPlaceholderText(/search emails/i);
    await user.type(input, 'hello');

    expect(input).toHaveValue('hello');
  });

  it('shows clear button when input has a value', async () => {
    const user = userEvent.setup();
    render(<SearchBar />);

    const input = screen.getByPlaceholderText(/search emails/i);
    await user.type(input, 'test');

    // The X clear button should appear
    const clearButton = screen.getByRole('button', { name: 'Clear search' });
    expect(clearButton).toBeInTheDocument();
  });

  it('clears input when clear button is clicked', async () => {
    const user = userEvent.setup();
    render(<SearchBar />);

    const input = screen.getByPlaceholderText(/search emails/i);
    await user.type(input, 'test');
    expect(input).toHaveValue('test');

    const clearButton = screen.getByRole('button', { name: 'Clear search' });
    await user.click(clearButton);

    expect(input).toHaveValue('');
  });

  it('shows local prefix-search results in the dropdown while typing', async () => {
    vi.mocked(api.messages.search).mockResolvedValue([sampleResult]);
    const user = userEvent.setup();
    render(<SearchBar />);

    await user.type(screen.getByPlaceholderText(/search emails/i), 'budg');

    await waitFor(() => {
      expect(screen.getByText('Budget review')).toBeInTheDocument();
    });
    expect(api.messages.search).toHaveBeenCalledWith(
      'budg',
      expect.objectContaining({ prefix: true }),
    );
    // The AI path must NOT fire per keystroke — Enter only.
    expect(api.messages.aiSearch).not.toHaveBeenCalled();
  });

  it('opens the active dropdown row with ArrowDown + Enter', async () => {
    vi.mocked(api.messages.search).mockResolvedValue([sampleResult]);
    const user = userEvent.setup();
    render(<SearchBar />);

    const input = screen.getByPlaceholderText(/search emails/i);
    await user.type(input, 'budg');
    await waitFor(() => {
      expect(screen.getByText('Budget review')).toBeInTheDocument();
    });

    await user.keyboard('{ArrowDown}{Enter}');

    const state = useMailStore.getState();
    expect(state.selectedMessageUid).toBe(7);
    expect(state.selectedMessageAccountId).toBe('acc-1');
    expect(state.selectedMessageFolder).toBe('INBOX');
    expect(state.searchQuery).toBe('budg');
  });

  it('saves a search that has run, with the accounts it covered, and removes it again', async () => {
    useMailPreferences.setState({ pins: [] });
    render(<SearchBar />);
    expect(screen.queryByRole('button', { name: 'Save search' })).toBeNull();

    act(() => useMailStore.getState().setSearchResults('budget', [], null, { scopeIds: ['b', 'a'] }));
    await userEvent.click(screen.getByRole('button', { name: 'Save search' }));
    expect(useMailPreferences.getState().pins).toEqual([
      { kind: 'search', query: 'budget', accounts: ['a', 'b'], group: null, label: 'budget' },
    ]);

    await userEvent.click(screen.getByRole('button', { name: 'Remove saved search' }));
    expect(useMailPreferences.getState().pins).toEqual([]);
    act(() => useMailStore.getState().clearSearch());
  });

  it('Enter without an active row commits via aiSearch and records a recent search', async () => {
    vi.mocked(api.messages.aiSearch).mockResolvedValue({
      results: Array.from({ length: 12 }, (_, i) => ({ ...sampleResult, uid: i + 1 })),
      applied_filters: [{ kind: 'keywords', value: 'budget' }],
      used_ai: true,
      ai_failed: false,
    });
    const user = userEvent.setup();
    render(<SearchBar />);

    const input = screen.getByPlaceholderText(/search emails/i);
    await user.type(input, 'budget');
    await user.keyboard('{Enter}');

    await waitFor(() => {
      expect(useMailStore.getState().searchQuery).toBe('budget');
    });
    expect(useMailStore.getState().searchResults).toHaveLength(12);
    expect(useMailStore.getState().searchFilters).toEqual([
      { kind: 'keywords', value: 'budget' },
    ]);
    expect(useUIStore.getState().recentSearches).toEqual(['budget']);
    // 12 local hits ≥ 10 → no automatic server fallback.
    expect(api.messages.serverSearch).not.toHaveBeenCalled();
  });

  it('kicks off the server-search fallback when local results are thin', async () => {
    vi.mocked(api.messages.aiSearch).mockResolvedValue({
      results: [sampleResult],
      applied_filters: [{ kind: 'keywords', value: 'rarething' }],
      used_ai: false,
      ai_failed: false,
    });
    const user = userEvent.setup();
    render(<SearchBar />);

    await user.type(screen.getByPlaceholderText(/search emails/i), 'rarething');
    await user.keyboard('{Enter}');

    await waitFor(() => {
      expect(api.messages.serverSearch).toHaveBeenCalled();
    });
  });

  it('shows keyword results while meaning search runs and keeps an opened message selected', async () => {
    type Response = Awaited<ReturnType<typeof api.messages.aiSearch>>;
    let finish!: (result: Response) => void;
    const full = new Promise<Response>((resolve) => { finish = resolve; });
    const preview: Response = {
      results: [sampleResult],
      applied_filters: [{ kind: 'keywords', value: 'budget' }],
      used_ai: false,
      ai_failed: false,
    };
    vi.mocked(api.messages.aiSearch).mockResolvedValueOnce(preview).mockReturnValueOnce(full);
    const user = userEvent.setup();
    render(<SearchBar />);
    await user.type(screen.getByRole('textbox', { name: 'Search emails' }), 'budget');
    await user.keyboard('{Enter}');
    await waitFor(() => expect(useMailStore.getState().searchResults).toEqual([sampleResult]));
    expect(api.messages.aiSearch).toHaveBeenNthCalledWith(1, 'budget', undefined, { keywordOnly: true });
    expect(api.messages.serverSearch).not.toHaveBeenCalled();
    act(() => useMailStore.getState().setSelectedMessage(7, 'acc-1', 'INBOX'));
    const meaningMatch = { ...sampleResult, uid: 8, semantic_match: true };
    await act(async () => finish({ ...preview, results: [sampleResult, meaningMatch] }));
    expect(useMailStore.getState().searchResults).toEqual([sampleResult, meaningMatch]);
    expect(useMailStore.getState().selectedMessageUid).toBe(7);
  });

  it('shows recent searches when focusing an empty input and re-runs on click', async () => {
    useUIStore.setState({ recentSearches: ['quarterly numbers'] });
    const user = userEvent.setup();
    render(<SearchBar />);

    await user.click(screen.getByPlaceholderText(/search emails/i));

    expect(screen.getByText('Recent searches')).toBeInTheDocument();
    await user.click(screen.getByText('quarterly numbers'));

    await waitFor(() => {
      expect(api.messages.aiSearch).toHaveBeenCalledWith('quarterly numbers', undefined);
    });
  });

  it('re-runs mail search in the selected account and reuses that scope for Ask Mail', async () => {
    vi.mocked(api.intelligence.answer).mockResolvedValue({ text: "A dated note [1]", sources: [] });
    const user = userEvent.setup();
    render(<SearchBar />);
    expect(screen.queryByRole('combobox', { name: 'Search scope' })).toBeNull();
    await user.click(screen.getByRole('button',{name:'Search filters'}));
    const scope = screen.getByRole('combobox', { name: 'Search scope' });
    expect(scope).toHaveDisplayValue('All visible accounts');
    await user.type(screen.getByRole('textbox', { name: 'Search emails' }), 'the renewal');
    await user.keyboard('{Enter}');
    await waitFor(() => expect(api.messages.aiSearch).toHaveBeenCalledWith('the renewal', undefined));

    await user.selectOptions(scope, 'acc-visible');
    await waitFor(() => expect(api.messages.aiSearch).toHaveBeenLastCalledWith('the renewal', ['acc-visible']));
    expect(useMailStore.getState().searchScopeIds).toEqual(['acc-visible']);
    await user.click(screen.getByRole('button', { name: 'Ask Mail' }));
    expect(api.intelligence.answer).toHaveBeenCalledWith('the renewal', ['acc-visible']);
  });

  it('combines sender, date and attachment filters without dropping the search terms', async () => {
    const user = userEvent.setup();
    render(<SearchBar />);
    await user.type(screen.getByRole('textbox', { name: 'Search emails' }), '"budget review"');
    await user.click(screen.getByRole('button', { name: 'From' }));
    await user.type(screen.getByRole('textbox', { name: 'Sender' }), 'Sam Smith');
    await user.click(screen.getByRole('button', { name: 'Apply' }));
    expect(api.messages.aiSearch).toHaveBeenLastCalledWith('"budget review" from:"Sam Smith"', undefined);

    await user.click(screen.getByRole('button', { name: 'Date' }));
    await user.type(screen.getByLabelText('From date'), '2026-11-01');
    await user.type(screen.getByLabelText('To date'), '2026-11-30');
    await user.click(screen.getByRole('button', { name: 'Apply' }));
    const datedQuery = '"budget review" from:"Sam Smith" after:2026-11-01 before:2026-11-30';
    expect(api.messages.aiSearch).toHaveBeenLastCalledWith(datedQuery, undefined);

    const attachments = screen.getByRole('button', { name: 'Has attachment' });
    await user.click(attachments);
    expect(attachments).toHaveAttribute('aria-pressed', 'true');
    expect(api.messages.aiSearch).toHaveBeenLastCalledWith(`${datedQuery} has:attachment`, undefined);
    await user.click(attachments);
    expect(attachments).toHaveAttribute('aria-pressed', 'false');
    expect(api.messages.aiSearch).toHaveBeenLastCalledWith(datedQuery, undefined);
  });
});

describe('SearchBar — accounts hidden from aggregates', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(api.messages.search).mockResolvedValue([]);
    vi.mocked(api.messages.searchContacts).mockResolvedValue([]);
    vi.mocked(api.messages.serverSearch).mockResolvedValue([]);
    vi.mocked(api.messages.aiSearch).mockResolvedValue({
      results: [],
      applied_filters: [],
      used_ai: false,
      ai_failed: false,
    });
    useMailStore.getState().clearSearch();
    useUIStore.setState({ recentSearches: [] });
    useAccountStore.setState({
      accounts: [account('acc-visible', 'BUSINESS'), account('acc-hidden', 'BUSINESS', true)],
    });
    // The view state persists across tests in this module; start each from All Inboxes.
    useMailStore.setState({
      isUnifiedInbox: true,
      specialView: null,
      selectedGroupId: null,
      selectedAccountId: null,
      selectedAccountGroup: null,
    });
  });

  it('inside the hidden account, searches THAT account — the one way its mail is reachable', async () => {
    useMailStore.setState({
      isUnifiedInbox: false,
      specialView: null,
      selectedGroupId: null,
      selectedAccountId: 'acc-hidden',
      selectedAccountGroup: null,
    });
    const user = userEvent.setup();
    render(<SearchBar />);

    await user.type(screen.getByPlaceholderText(/search emails/i), 'warm');
    await waitFor(() => {
      expect(api.messages.search).toHaveBeenCalledWith(
        'warm',
        expect.objectContaining({ accountIds: ['acc-hidden'] }),
      );
    });

    await user.keyboard('{Enter}');
    await waitFor(() => {
      expect(api.messages.aiSearch).toHaveBeenCalledWith('warm', ['acc-hidden']);
    });
    // The committed scope is stored so re-runs (chips, load-more, server
    // fallback) cannot silently widen back to visible-only.
    expect(useMailStore.getState().searchScopeIds).toEqual(['acc-hidden']);
    expect(useMailStore.getState().searchScopedToGroup).toBe(true);
  });

  it('in an account folder, searches the visible members only', async () => {
    useMailStore.setState({
      isUnifiedInbox: true,
      specialView: null,
      selectedGroupId: null,
      selectedAccountId: null,
      selectedAccountGroup: 'BUSINESS',
    });
    const user = userEvent.setup();
    render(<SearchBar />);

    await user.type(screen.getByPlaceholderText(/search emails/i), 'budget');
    await user.keyboard('{Enter}');

    await waitFor(() => {
      expect(api.messages.aiSearch).toHaveBeenCalledWith('budget', ['acc-visible']);
    });
  });

  it('in All Inboxes, stays unscoped — the backend reads that as every visible account', async () => {
    const user = userEvent.setup();
    render(<SearchBar />);

    await user.type(screen.getByPlaceholderText(/search emails/i), 'budget');
    await user.keyboard('{Enter}');

    await waitFor(() => {
      expect(api.messages.aiSearch).toHaveBeenCalledWith('budget', undefined);
    });
    expect(useMailStore.getState().searchScopeIds).toBeNull();
  });

  it('answers within the chosen account and opens the actual cited message', async () => {
    useMailStore.setState({ isUnifiedInbox: false, selectedAccountId: 'acc-hidden' });
    vi.mocked(api.intelligence.answer).mockResolvedValue({ text: 'Give fourteen days notice [1].', sources: [{ result: { ...sampleResult, account_id: 'acc-hidden', folder_name: 'Archive' }, source: 'Attachment 1: policy.pdf', text: 'Fourteen days', semantic: true }] });
    render(<SearchBar />);
    await userEvent.type(screen.getByPlaceholderText(/search emails/i), 'How much notice?');
    await userEvent.click(screen.getByRole('button', { name: 'Ask Mail' }));
    expect(api.intelligence.answer).toHaveBeenCalledWith('How much notice?', ['acc-hidden']);
    await userEvent.click(await screen.findByRole('button', { name: /\[1\].*policy.pdf/ }));
    expect(useMailStore.getState().selectedMessageAccountId).toBe('acc-hidden');
    expect(useMailStore.getState().selectedMessageFolder).toBe('Archive');
    expect(useMailStore.getState().selectedMessageUid).toBe(7);
  });

  it('shows an answer that cites nothing, flagged as unverified', async () => {
    vi.mocked(api.intelligence.answer).mockResolvedValue({ text: 'None of these messages give a date.', sources: [{ result: sampleResult, source: 'Email', text: 'Kickoff soon', semantic: false }], uncited: true });
    render(<SearchBar />);
    await userEvent.type(screen.getByPlaceholderText(/search emails/i), 'When is kickoff?');
    await userEvent.click(screen.getByRole('button', { name: 'Ask Mail' }));
    expect(await screen.findByText('None of these messages give a date.')).toBeInTheDocument();
    expect(screen.getByText(/doesn't cite any of the messages/)).toBeInTheDocument();
  });

  it('does not flag a cited answer', async () => {
    vi.mocked(api.intelligence.answer).mockResolvedValue({ text: 'Kickoff is Monday [1].', sources: [{ result: sampleResult, source: 'Email', text: 'Kickoff Monday', semantic: false }], uncited: false });
    render(<SearchBar />);
    await userEvent.type(screen.getByPlaceholderText(/search emails/i), 'When is kickoff?');
    await userEvent.click(screen.getByRole('button', { name: 'Ask Mail' }));
    const citation = await screen.findByRole('button', { name: 'Show evidence 1' });
    expect(citation.parentElement).toHaveTextContent('Kickoff is Monday [1].');
    await userEvent.click(citation);
    expect(screen.getByText('Kickoff Monday').closest('button')).toHaveFocus();
    expect(screen.queryByText(/doesn't cite any of the messages/)).not.toBeInTheDocument();
  });

  it('drops a late answer after changing account scope', async () => {
    let resolve!: (value: { text: string; sources: [] }) => void;
    vi.mocked(api.intelligence.answer).mockReturnValue(new Promise((r) => { resolve = r; }));
    render(<SearchBar />);
    await userEvent.type(screen.getByPlaceholderText(/search emails/i), 'What is the policy?');
    await userEvent.click(screen.getByRole('button', { name: 'Ask Mail' }));
    act(() => useMailStore.setState({ isUnifiedInbox: false, selectedAccountId: 'acc-hidden' }));
    await act(async () => resolve({ text: 'Stale answer from another account', sources: [] }));
    expect(screen.queryByText('Stale answer from another account')).not.toBeInTheDocument();
  });
});
