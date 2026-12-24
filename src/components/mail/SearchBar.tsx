import { pinKey, searchPin, useMailPreferences } from "@/stores/mailPreferences";
import AnswerEvidence from "./AnswerEvidence";
import { useState, useCallback, useRef, useEffect, useMemo } from "react";
import { api } from "@/lib/tauri";
import { useMailStore } from "@/stores/mailStore";
import { useAccountStore } from "@/stores/accountStore";
import { useUIStore } from "@/stores/uiStore";
import { filtersFromChips, runServerSearch, searchOperator, searchTokens } from "@/lib/searchFilters";
import { searchScopeIds } from "@/lib/searchScope";
import type { AppliedFilter, ContactResult, SearchResult, MailAnswer } from "@/types/email";
import { X, Loader2, Sparkles, Clock, User, Search, Check, ChevronDown, SlidersHorizontal, Pin as PinIcon } from "lucide-react";

/** Trailing `from:partial` / `to:partial` token, for contact autocomplete. */
function trailingContactToken(input: string): { op: string; partial: string } | null {
  const m = /(?:^|\s)(from|to):([^\s"]*)$/i.exec(input);
  if (!m) return null;
  return { op: m[1].toLowerCase(), partial: m[2] };
}

type DropdownItem =
  | { type: "recent"; query: string }
  | { type: "contact"; contact: ContactResult; op: string }
  | { type: "result"; result: SearchResult };

function isAttachmentOperator(token: string): boolean {
  return /^has:(?:"attachments?"|attachments?)$/i.test(token);
}

function hasOperators(query: string): boolean {
  return searchTokens(query).some((token) =>
    /^(?:from|to|cc|in|folder|has|is|filename|attachment|larger|bigger|smaller|after|since|before|until|subject):/i.test(token),
  );
}

function lastOperatorValue(tokens: string[], operator: RegExp): string {
  const token = [...tokens].reverse().find((value) => operator.test(value));
  return token?.slice(token.indexOf(":") + 1).replaceAll('"', "") ?? "";
}

const afterOperator = /^(?:after|since):/i;
const beforeOperator = /^(?:before|until):/i;
const fromOperator = /^from:/i;

export default function SearchBar() {
  const [query, setQuery] = useState("");
  const [dropdownResults, setDropdownResults] = useState<SearchResult[]>([]);
  const [contactSuggestions, setContactSuggestions] = useState<ContactResult[]>([]);
  const [contactOp, setContactOp] = useState("from");
  const [isSearching, setIsSearching] = useState(false);
  const [showDropdown, setShowDropdown] = useState(false);
  const [showTools,setShowTools] = useState(false);
  const searchRoot=useRef<HTMLDivElement>(null);
  const [activeIndex, setActiveIndex] = useState(-1);
  const { setSearchResults, clearSearch, setSelectedMessage, searchQuery } = useMailStore();
  const selectedAccountGroup = useMailStore((s) => s.selectedAccountGroup);
  const isUnifiedInbox = useMailStore((s) => s.isUnifiedInbox);
  const specialView = useMailStore((s) => s.specialView);
  const selectedGroupId = useMailStore((s) => s.selectedGroupId);
  const selectedAccountId = useMailStore((s) => s.selectedAccountId);
  const selectedFolder = useMailStore((s) => s.selectedFolder);
  const committedScopeIds = useMailStore((s) => s.searchScopeIds);
  const accounts = useAccountStore((s) => s.accounts);
  const recentSearches = useUIStore((s) => s.recentSearches);
  const addRecentSearch = useUIStore((s) => s.addRecentSearch);
  const debounceRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const [answer, setAnswer] = useState<MailAnswer | null>(null);
  const [answerBusy, setAnswerBusy] = useState(false);
  const [answerError, setAnswerError] = useState("");
  const [semanticWarning, setSemanticWarning] = useState("");
  const [searchError, setSearchError] = useState("");
  const [scopeOverride, setScopeOverride] = useState<{ mailbox: string; scope: string }>();
  const scopeReplay = useRef<string | null>(null);
  const [filter, setFilter] = useState<"from" | "date" | null>(null);
  const [from, setFrom] = useState("");
  const [after, setAfter] = useState("");
  const [before, setBefore] = useState("");
  const generation = useRef(0);

  const mailboxKey = JSON.stringify([selectedAccountId, selectedFolder, selectedAccountGroup, selectedGroupId, isUnifiedInbox, specialView]);
  useEffect(()=>{
    if (!showTools) return;
    // Wait for the click. On pointerdown the inbox tabs would move out from
    // under the pointer as this extra line collapses.
    const outside=(event:Event)=>{
      if (!searchRoot.current?.contains(event.target as Node) && !query && !filter) setShowTools(false);
    };
    document.addEventListener("click",outside);
    return ()=>document.removeEventListener("click",outside);
  },[showTools,query,filter]);
  useEffect(()=>{
    setShowTools(false);
    setFilter(null);
  },[mailboxKey]);
  const defaultIds = useMemo(
    () =>
      searchScopeIds(accounts, {
        isUnifiedInbox,
        specialView,
        selectedGroupId,
        selectedAccountId,
        selectedAccountGroup,
      }),
    [accounts, isUnifiedInbox, specialView, selectedGroupId, selectedAccountId, selectedAccountGroup],
  );
  const defaultScope = selectedAccountGroup ? "group" : defaultIds?.[0] ?? "all";
  const override = scopeOverride?.mailbox === mailboxKey ? scopeOverride.scope : undefined;
  const scope = override && (override === "all" || override === "group" || accounts.some((a) => a.id === override))
    ? override
    : defaultScope;
  const scopeIds = useMemo(
    () => scope === "group" ? defaultIds : scope === "all" ? undefined : [scope],
    [scope, defaultIds],
  );
  const scoped = scopeIds !== undefined;
  const contextKey = JSON.stringify([mailboxKey, scope, scopeIds]);
  const latestContext = useRef(contextKey);
  latestContext.current = contextKey;
  useEffect(() => () => { generation.current++; if (debounceRef.current) clearTimeout(debounceRef.current); }, []);

  // Keep command-palette searches and edited result chips in sync with the field.
  useEffect(() => {
    setQuery(searchQuery ?? "");
    if (searchQuery) {
      setShowTools(true);
      if (JSON.stringify(committedScopeIds) !== JSON.stringify(scopeIds ?? null)) {
        const committedScope = committedScopeIds === null ? "all"
          : committedScopeIds.length === 1 ? committedScopeIds[0] : "group";
        setScopeOverride({ mailbox: mailboxKey, scope: committedScope });
      }
    } else {
      setDropdownResults([]);
      setContactSuggestions([]);
      setShowDropdown(false);
      setActiveIndex(-1);
    }
  }, [searchQuery, committedScopeIds]);

  const items: DropdownItem[] = useMemo(() => {
    if (query.length < 2) {
      return recentSearches.map((q) => ({ type: "recent" as const, query: q }));
    }
    return [
      ...contactSuggestions.map((contact) => ({ type: "contact" as const, contact, op: contactOp })),
      ...dropdownResults.slice(0, 8).map((result) => ({ type: "result" as const, result })),
    ];
  }, [query, recentSearches, contactSuggestions, contactOp, dropdownResults]);

  // Debounced LOCAL search for the dropdown preview — cheap FTS with prefix
  // matching; the AI parse only runs on Enter.
  const handleInputChange = (value: string) => {
    const request = ++generation.current;
    const context = contextKey;
    setAnswer(null); setAnswerBusy(false); setAnswerError(""); setSemanticWarning(""); setSearchError("");
    setQuery(value);
    setActiveIndex(-1);
    setDropdownResults([]);
    setContactSuggestions([]);
    setShowDropdown(false);
    setIsSearching(false);
    if (debounceRef.current) clearTimeout(debounceRef.current);
    if (value.length < 2) {
      setDropdownResults([]);
      setContactSuggestions([]);
      setShowDropdown(value.length === 0 && recentSearches.length > 0);
      return;
    }
    debounceRef.current = setTimeout(async () => {
      setIsSearching(true);
      const token = trailingContactToken(value);
      const [results, contacts] = await Promise.all([
        // The prefix endpoint treats operators as keywords. Only committed
        // results can honor their constraints.
        hasOperators(value)
          ? Promise.resolve([] as SearchResult[])
          : api.messages.search(value, { prefix: true, accountIds: scopeIds }).catch(() => [] as SearchResult[]),
        token && token.partial.length >= 1
          ? api.messages.searchContacts(token.partial).catch(() => [] as ContactResult[])
          : Promise.resolve([] as ContactResult[]),
      ]);
      if (request !== generation.current || context !== latestContext.current) return;
      setDropdownResults(results);
      setContactSuggestions(contacts.slice(0, 4));
      if (token) setContactOp(token.op);
      setShowDropdown(true);
      setIsSearching(false);
    }, 250);
  };

  // Enter commits: deterministic operator parse + optional LLM on the backend,
  // chips come back as applied_filters. Thin local results kick off the IMAP
  // server-side fallback in the background.
  const commitSearch = useCallback(
    async (q: string) => {
      const request = ++generation.current;
      const context = contextKey;
      if (debounceRef.current) clearTimeout(debounceRef.current);
      setShowDropdown(false);
      setActiveIndex(-1);
      setIsSearching(true);
      setSearchError("");
      setAnswer(null); setAnswerBusy(false); setAnswerError(""); setSemanticWarning("");
      addRecentSearch(q);
      let committedFilters: AppliedFilter[] | null = null;
      let finished = false;
      let previewFilters: AppliedFilter[] | undefined;
      const isCurrent = () => request === generation.current && context === latestContext.current;
      const stillOwnsPreview = () => !previewFilters || (
        useMailStore.getState().searchQuery === q &&
        useMailStore.getState().searchFilters === previewFilters
      );
      void api.messages.aiSearch(q, scopeIds, { keywordOnly: true }).then((preview) => {
        if (finished || !isCurrent() || preview.results.length === 0) return;
        previewFilters = preview.applied_filters;
        setSearchResults(q, preview.results, previewFilters, { scopedToGroup: scoped, scopeIds });
      }).catch(() => { /* The full request owns error reporting. */ });
      try {
        const resp = await api.messages.aiSearch(q, scopeIds);
        finished = true;
        if (!isCurrent()) return;
        if (!stillOwnsPreview()) { setIsSearching(false); return; }
        setSemanticWarning(resp.semantic_warning ? "Meaning search is unavailable. Showing keyword and document matches." : "");
        committedFilters = resp.applied_filters;
        setSearchResults(q, resp.results, resp.applied_filters, {
          aiFallback: resp.ai_failed,
          scopedToGroup: scoped,
          scopeIds,
          preserveSelection: !!previewFilters,
        });
        if (resp.results.length < 10) {
          void runServerSearch(q, filtersFromChips(resp.applied_filters), scopeIds);
        }
      } catch {
        finished = true;
        if (!isCurrent()) return;
        if (previewFilters) {
          if (stillOwnsPreview()) setSemanticWarning("Showing keyword and document matches. Press Return to retry meaning search.");
          setIsSearching(false);
          return;
        }
        if (hasOperators(q)) {
          if (request === generation.current && context === latestContext.current) {
            setSearchError("Couldn’t apply the search filters. Press Return to try again.");
            setIsSearching(false);
          }
          return;
        }
        try {
          const res = await api.messages.search(q, { accountIds: scopeIds });
          if (request !== generation.current || context !== latestContext.current) return;
          committedFilters = [{ kind: "keywords", value: q }];
          setSearchResults(q, res, committedFilters, {
            aiFallback: true,
            scopedToGroup: scoped,
            scopeIds,
          });
          if (res.length < 10) {
            void runServerSearch(q, filtersFromChips(committedFilters), scopeIds);
          }
        } catch {
          if (request === generation.current && context === latestContext.current) {
            setSearchError("Couldn’t search mail. Press Return to try again.");
          }
        }
      }
      if (request === generation.current && context === latestContext.current) setIsSearching(false);
    },
    [addRecentSearch, scopeIds, scoped, setSearchResults, contextKey],
  );

  useEffect(() => {
    generation.current++;
    setAnswer(null); setAnswerBusy(false); setAnswerError(""); setSemanticWarning(""); setSearchError("");
    setShowDropdown(false); setDropdownResults([]); setContactSuggestions([]); setIsSearching(false);
    setActiveIndex(-1);
    setFilter(null);
    if (debounceRef.current) clearTimeout(debounceRef.current);
    const replay = scopeReplay.current;
    scopeReplay.current = null;
    if (replay) void commitSearch(replay);
  }, [contextKey, commitSearch]);

  // Offered once a search has run, for that search and the accounts it covered.
  const searchedIds = useMailStore((s) => s.searchScopeIds);
  const savable = searchQuery ? searchPin(searchQuery, { searchScopeIds: searchedIds, selectedAccountGroup }) : null;
  const savableKey = savable && pinKey(savable);
  const isSaved = useMailPreferences((s) => s.pins.some((p) => pinKey(p) === savableKey));

  const pinnedSearch = useMailPreferences(s => s.pending);
  useEffect(() => {
    if (!pinnedSearch || useMailPreferences.getState().pending !== pinnedSearch) return;
    const target = pinnedSearch.group ? "group" : pinnedSearch.accounts?.[0] ?? "all";
    if (scope !== target) {
      setScopeOverride({mailbox:mailboxKey, scope:target});
      return;
    }
    useMailPreferences.setState({pending:null});
    if (JSON.stringify(scopeIds ? [...scopeIds].sort() : null) !== JSON.stringify(pinnedSearch.accounts)) {
      setSearchError("The saved scope changed. Review the accounts before searching.");
      return;
    }
    setQuery(pinnedSearch.query);
    void commitSearch(pinnedSearch.query);
  }, [pinnedSearch, scope, scopeIds, mailboxKey, commitSearch]);

  const changeScope = (next: string) => {
    if (next === scope) return;
    generation.current++;
    setScopeOverride({ mailbox: mailboxKey, scope: next });
    if (searchQuery) {
      scopeReplay.current = query.trim() || searchQuery;
      const nextIds = next === "group" ? defaultIds : next === "all" ? undefined : [next];
      setSearchResults(scopeReplay.current, [], null, { scopedToGroup: nextIds !== undefined, scopeIds: nextIds });
    }
  };

  const ask = async () => {
    if (!query.trim()) return;
    const request = ++generation.current;
    const context = contextKey;
    if (debounceRef.current) clearTimeout(debounceRef.current);
    setShowDropdown(false); setIsSearching(false); setAnswerBusy(true); setAnswerError(""); setAnswer(null);
    try {
      const result = await api.intelligence.answer(query, scopeIds);
      if (request === generation.current && context === latestContext.current) setAnswer(result);
    } catch (e) { if (request === generation.current && context === latestContext.current) setAnswerError(String(e)); }
    finally { if (request === generation.current && context === latestContext.current) setAnswerBusy(false); }
  };

  const openResult = (result: SearchResult) => {
    // Promote the dropdown preview to the full search-results view so the
    // left column filters down to the matches and highlights the clicked row.
    setSearchResults(query, dropdownResults, [{ kind: "keywords", value: query }], {
      scopedToGroup: scoped,
      scopeIds,
    });
    setSelectedMessage(result.uid, result.account_id, result.folder_name);
    setShowDropdown(false);
  };

  const activateItem = (item: DropdownItem) => {
    if (item.type === "recent") {
      setQuery(item.query);
      void commitSearch(item.query);
    } else if (item.type === "contact") {
      // Replace the trailing from:/to: token with the picked contact.
      const replaced = query.replace(/(from|to):[^\s"]*$/i, `${item.op}:${item.contact.email} `);
      setQuery(replaced);
      setContactSuggestions([]);
      setActiveIndex(-1);
      inputRef.current?.focus();
      handleInputChange(replaced);
    } else {
      openResult(item.result);
    }
  };

  const handleKeyDown = async (e: React.KeyboardEvent) => {
    if (e.key === "ArrowDown" && items.length > 0) {
      e.preventDefault();
      setShowDropdown(true);
      setActiveIndex((i) => (i + 1) % items.length);
      return;
    }
    if (e.key === "ArrowUp" && items.length > 0) {
      e.preventDefault();
      setActiveIndex((i) => (i <= 0 ? items.length - 1 : i - 1));
      return;
    }
    if (e.key === "Enter") {
      e.preventDefault();
      if (showDropdown && activeIndex >= 0 && activeIndex < items.length) {
        activateItem(items[activeIndex]);
        return;
      }
      if (query.trim()) {
        await commitSearch(query.trim());
      }
      return;
    }
    if (e.key === "Escape") {
      if (showDropdown) {
        setShowDropdown(false);
        setActiveIndex(-1);
      } else {
        handleClear();
        inputRef.current?.blur();
      }
    }
  };

  const handleClear = () => {
    generation.current++;
    setAnswer(null); setAnswerBusy(false); setAnswerError(""); setSemanticWarning(""); setSearchError(""); setIsSearching(false);
    if (debounceRef.current) clearTimeout(debounceRef.current);
    setQuery("");
    setDropdownResults([]);
    setContactSuggestions([]);
    setShowDropdown(false);
    setActiveIndex(-1);
    setFilter(null);
    clearSearch();
  };

  const tokens = searchTokens(query);
  const senderToken = lastOperatorValue(tokens, fromOperator);
  const hasDate = tokens.some((token) => afterOperator.test(token) || beforeOperator.test(token));
  const hasAttachment = tokens.some(isAttachmentOperator);
  const applyFilter = (keep: (token: string) => boolean, additions: string[]) => {
    const next = [...tokens.filter(keep), ...additions].join(" ");
    setFilter(null);
    inputRef.current?.focus();
    if (next) {
      setQuery(next);
      void commitSearch(next);
    } else {
      handleClear();
    }
  };
  const filterClass = (active: boolean) =>
    `flex shrink-0 items-center gap-1 rounded-md border border-border-subtle px-1.5 py-1 text-[11px] hover:bg-elevated ${active ? "text-accent" : "text-content-secondary"}`;

  const showRecent = query.length < 2 && recentSearches.length > 0;

  return (
    <div ref={searchRoot} className="relative shrink-0 px-3 py-2">
      <div className="flex items-center gap-2 rounded-md bg-surface px-2 py-1.5">
        {isSearching ? (
          <Loader2 className="h-3.5 w-3.5 shrink-0 animate-spin text-content-muted" />
        ) : (
          <Search className="h-3.5 w-3.5 shrink-0 text-content-muted" />
        )}
        <input
          ref={inputRef}
          type="text"
          data-search-input
          value={query}
          onChange={(e) => handleInputChange(e.target.value)}
          onKeyDown={handleKeyDown}
          onFocus={() => {
            setShowTools(true);
            if (dropdownResults.length > 0 && !searchQuery) setShowDropdown(true);
            else if (showRecent && !searchQuery) setShowDropdown(true);
          }}
          onBlur={() => setTimeout(() => setShowDropdown(false), 200)}
          placeholder="Search emails…"
          aria-label="Search emails"
          className="min-w-0 flex-1 bg-transparent text-sm text-content placeholder-content-muted outline-none"
        />
        <button type="button" aria-label="Search filters" title="Search filters" aria-expanded={showTools}
          onClick={()=>{setShowTools(!showTools);setFilter(null);setShowDropdown(false)}}
          className="rounded p-1 text-content-secondary hover:bg-elevated aria-expanded:text-accent">
          <SlidersHorizontal size={14}/>
        </button>
        <button onClick={() => void ask()} disabled={!query.trim() || answerBusy} title="Answer a question using messages in this search scope" className="flex shrink-0 items-center gap-1 rounded border-l border-border-subtle px-1.5 py-1 text-[11px] font-medium text-accent hover:bg-elevated disabled:opacity-50">
          <Sparkles className="h-3 w-3" aria-hidden="true" />
          {answerBusy ? "Thinking…" : "Ask Mail"}
        </button>
        {savable && (
          <button type="button" aria-pressed={isSaved}
            aria-label={isSaved ? "Remove saved search" : "Save search"}
            title={isSaved ? "Remove from Pinned" : "Save this search under Pinned"}
            onClick={() => useMailPreferences.getState().toggle(savable)}
            className="shrink-0 rounded p-1 text-content-secondary hover:bg-elevated aria-pressed:text-accent">
            <PinIcon size={14} className={isSaved ? "fill-current" : ""} />
          </button>
        )}
        {query && (
          <button aria-label="Clear search" onClick={handleClear} className="text-content-muted hover:text-content">
            <X className="h-3.5 w-3.5" />
          </button>
        )}
      </div>
      {showTools && <div className="mt-1.5 flex flex-wrap items-center gap-1">
        <label className="relative flex max-w-full min-w-0 items-center text-xs text-content">
          <select
            aria-label="Search scope"
            value={scope}
            onChange={(event) => changeScope(event.target.value)}
            className="max-w-full min-w-0 appearance-none truncate rounded-md bg-surface py-1 pr-5 pl-1.5"
          >
            <option value="all">All visible accounts</option>
            {selectedAccountGroup && <option value="group">{selectedAccountGroup}</option>}
            {accounts.map((account) => (
              <option key={account.id} value={account.id}>
                {account.email}{account.hidden_from_aggregates ? " (hidden)" : ""}
              </option>
            ))}
          </select>
          <ChevronDown className="pointer-events-none absolute right-1 h-3 w-3" aria-hidden="true" />
        </label>
        <button type="button" aria-expanded={filter === "from"} className={filterClass(!!senderToken)}
          onClick={() => { setFrom(senderToken); setFilter(filter === "from" ? null : "from"); }}>
          {senderToken && <Check className="h-3 w-3" aria-hidden="true" />}From
        </button>
        <button type="button" aria-expanded={filter === "date"} className={filterClass(hasDate)}
          onClick={() => {
            setAfter(lastOperatorValue(tokens, afterOperator).replaceAll("/", "-"));
            setBefore(lastOperatorValue(tokens, beforeOperator).replaceAll("/", "-"));
            setFilter(filter === "date" ? null : "date");
          }}>
          {hasDate && <Check className="h-3 w-3" aria-hidden="true" />}Date
        </button>
        <button type="button" aria-pressed={hasAttachment} className={filterClass(hasAttachment)}
          onClick={() => applyFilter((token) => !isAttachmentOperator(token), hasAttachment ? [] : ["has:attachment"])}>
          {hasAttachment && <Check className="h-3 w-3" aria-hidden="true" />}Has attachment
        </button>
      </div>}
      {filter && (
        <form
          className="mt-1.5 flex flex-wrap items-end gap-1.5 rounded-md bg-surface p-1.5 text-xs text-content"
          onKeyDown={(event) => {
            if (event.key === "Escape") {
              event.stopPropagation();
              setFilter(null);
              inputRef.current?.focus();
            }
          }}
          onSubmit={(event) => {
            event.preventDefault();
            if (filter === "from") {
              const sender = from.trim().replaceAll('"', "");
              applyFilter((token) => !fromOperator.test(token), sender ? [searchOperator("from", sender)] : []);
            } else {
              applyFilter((token) => !afterOperator.test(token) && !beforeOperator.test(token),
                [after && `after:${after}`, before && `before:${before}`].filter(Boolean));
            }
          }}
        >
          {filter === "from" ? (
            <label className="flex min-w-24 flex-1 flex-col gap-1">
              Sender
              <input autoFocus value={from} onChange={(event) => setFrom(event.target.value)}
                placeholder="Name or email" className="rounded bg-base px-1.5 py-1" />
            </label>
          ) : (
            <>
              <label className="flex flex-col gap-1">
                From date
                <input autoFocus type="date" value={after} max={before || undefined}
                  onChange={(event) => setAfter(event.target.value)} className="rounded bg-base px-1.5 py-1" />
              </label>
              <label className="flex flex-col gap-1">
                To date
                <input type="date" value={before} min={after || undefined}
                  onChange={(event) => setBefore(event.target.value)} className="rounded bg-base px-1.5 py-1" />
              </label>
            </>
          )}
          <button className="rounded bg-elevated px-2 py-1 text-accent" type="submit">Apply</button>
          <button type="button" className="rounded p-1 text-content-muted hover:text-content" aria-label="Close filters"
            onClick={() => setFilter(null)}>
            <X className="h-3.5 w-3.5" />
          </button>
        </form>
      )}
      {searchError && <p role="alert" className="mt-2 text-xs text-red-400">{searchError}</p>}
      {semanticWarning && <p role="status" className="mt-2 text-[11px] text-content-muted" title="Check Mail intelligence in Settings">{semanticWarning}</p>}
      {answerError && <p role="alert" className="mt-2 text-xs text-red-400">{answerError}</p>}
      {answer && (
        <div className="mt-2 max-h-80 overflow-auto rounded-lg border border-border-subtle bg-surface p-3">
          <div className="mb-2 flex items-center justify-between text-xs font-medium text-content">Answer from your mail<button aria-label="Close mail answer" onClick={() => setAnswer(null)} className="text-content-muted"><X className="h-3.5 w-3.5" /></button></div>
          <AnswerEvidence answer={answer} onOpen={(result) =>
            setSelectedMessage(result.uid, result.account_id, result.folder_name)
          } />
        </div>
      )}

      {showDropdown && items.length > 0 && (
        <div className="absolute left-3 right-3 top-full z-50 mt-1 max-h-[300px] overflow-auto rounded-md border border-border bg-surface-solid py-1 shadow-lg">
          <div className="px-3 py-1.5 text-xs text-content-muted">
            {showRecent
              ? "Recent searches"
              : `Press Enter for full results · ${dropdownResults.length} found`}
          </div>
          {items.map((item, i) => {
            const isActive = i === activeIndex;
            const rowClass = `flex w-full flex-col gap-0.5 px-3 py-2 text-left hover:bg-elevated ${
              isActive ? "bg-elevated" : ""
            }`;
            if (item.type === "recent") {
              return (
                <button
                  key={`recent-${item.query}`}
                  onMouseDown={(e) => {
                    e.preventDefault();
                    activateItem(item);
                  }}
                  className={`${rowClass} flex-row items-center gap-2`}
                >
                  <Clock className="h-3 w-3 shrink-0 text-content-muted" />
                  <span className="truncate text-sm text-content">{item.query}</span>
                </button>
              );
            }
            if (item.type === "contact") {
              return (
                <button
                  key={`contact-${item.contact.email}`}
                  onMouseDown={(e) => {
                    e.preventDefault();
                    activateItem(item);
                  }}
                  className={`${rowClass} flex-row items-center gap-2`}
                >
                  <User className="h-3 w-3 shrink-0 text-accent" />
                  <span className="truncate text-sm text-content">
                    {item.op}:{item.contact.email}
                  </span>
                  {item.contact.name && (
                    <span className="truncate text-xs text-content-muted">{item.contact.name}</span>
                  )}
                </button>
              );
            }
            const r = item.result;
            return (
              <button
                key={`${r.account_id}-${r.folder_name}-${r.uid}`}
                onMouseDown={(e) => {
                  e.preventDefault();
                  activateItem(item);
                }}
                className={rowClass}
              >
                <span className="truncate text-sm text-content">
                  {r.subject || "(no subject)"}
                </span>
                <span className="text-xs text-content-muted">
                  {r.from_name || r.from_email} &middot; {r.folder_name}
                </span>
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}
