import { useCallback, useEffect, useMemo, useState } from "react";
import { Pencil, PenLine, Plus, Trash2, X } from "lucide-react";
import { api } from "@/lib/tauri";
import type {
  Account,
  SendAsAddress,
  SignatureAccountConfig,
  SignatureContext,
  SignaturePreset,
} from "@/types/email";
import { cn } from "@/lib/utils";

const CONTEXT_ROWS: { context: SignatureContext; label: string; hint: string }[] = [
  { context: "new", label: "New emails", hint: "Fresh threads and outreach" },
  { context: "reply", label: "Replies & forwards", hint: "In-thread responses" },
  { context: "styled", label: "Styled HTML", hint: "Designed rich/card layouts" },
];

const INHERIT_VALUE = "__inherit__";
const NONE_VALUE = "__none__";

function looksLikeHtml(input: string): boolean {
  return /<[a-z][a-z0-9-]*(\s[^>]*)?>/i.test(input);
}

function escapeHtml(text: string): string {
  return text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function normalizeSignatureInput(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed) return "";
  if (looksLikeHtml(trimmed)) return trimmed;
  const paragraphs = trimmed.split(/\r?\n\r?\n+/);
  return paragraphs
    .map((p) => `<p>${escapeHtml(p).replace(/\r?\n/g, "<br>")}</p>`)
    .join("");
}

function buildPreviewSrcDoc(rawHtml: string): string {
  const body = normalizeSignatureInput(rawHtml);
  return `<!doctype html><html><head><meta charset="utf-8"><style>
    body { margin: 0; padding: 8px 10px; font-family: -apple-system, BlinkMacSystemFont, sans-serif; font-size: 12px; line-height: 1.45; color: #1f2328; background: #ffffff; }
    p { margin: 0 0 4px 0; }
    p:last-child { margin-bottom: 0; }
    img { max-width: 100%; height: auto; }
  </style></head><body>${body}</body></html>`;
}

export default function SignaturesSection() {
  const [accounts, setAccounts] = useState<Account[]>([]);
  const [accountId, setAccountId] = useState<string>("");
  const [addresses, setAddresses] = useState<SendAsAddress[]>([]);
  const [config, setConfig] = useState<SignatureAccountConfig>({ presets: [], defaults: [] });
  /** 0 = account default; positive = configured alias identity_id */
  const [scopeId, setScopeId] = useState<number>(0);

  const [editing, setEditing] = useState<{
    id: number | null;
    name: string;
    html: string;
  } | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    Promise.resolve(api.accounts.list())
      .then((list) => {
        const accts = Array.isArray(list) ? list : [];
        setAccounts(accts);
        setAccountId((current) => current || accts[0]?.id || "");
      })
      .catch((e) => console.error("Failed to load accounts:", e));
  }, []);

  const reload = useCallback(async (id: string) => {
    if (!id) return;
    const [addrs, cfg] = await Promise.all([
      typeof api.identities?.listSendAs === "function"
        ? Promise.resolve(api.identities.listSendAs(id)).catch(() => [] as SendAsAddress[])
        : Promise.resolve([] as SendAsAddress[]),
      typeof api.signatures?.list === "function"
        ? Promise.resolve(api.signatures.list(id)).catch(
            () => ({ presets: [], defaults: [] }) as SignatureAccountConfig,
          )
        : Promise.resolve({ presets: [], defaults: [] } as SignatureAccountConfig),
    ]);
    setAddresses(Array.isArray(addrs) ? addrs : []);
    setConfig(
      cfg && Array.isArray(cfg.presets) && Array.isArray(cfg.defaults)
        ? cfg
        : { presets: [], defaults: [] },
    );
  }, []);

  useEffect(() => {
    setScopeId(0);
    setEditing(null);
    setError(null);
    void reload(accountId);
  }, [accountId, reload]);

  const aliasScopes = useMemo(
    () => addresses.filter((a) => !a.is_primary && a.identity_id !== null),
    [addresses],
  );

  const presetsInScope = useMemo(
    () =>
      config.presets.filter((p) =>
        scopeId === 0 ? p.identity_id === null : p.identity_id === scopeId,
      ),
    [config.presets, scopeId],
  );

  // Presets selectable for defaults in the current scope:
  // account scope sees account presets; alias scope sees alias presets + account presets.
  const selectablePresets = useMemo(() => {
    if (scopeId === 0) return presetsInScope;
    const accountPresets = config.presets.filter((p) => p.identity_id === null);
    const seen = new Set(presetsInScope.map((p) => p.name.trim().toLowerCase()));
    return [
      ...presetsInScope,
      ...accountPresets.filter((p) => !seen.has(p.name.trim().toLowerCase())),
    ];
  }, [config.presets, presetsInScope, scopeId]);

  const presetById = useMemo(() => {
    const map = new Map<number, SignaturePreset>();
    for (const p of config.presets) map.set(p.id, p);
    return map;
  }, [config.presets]);

  const notifyChanged = useCallback((id: string) => {
    window.dispatchEvent(
      new CustomEvent("cxmail:signatures-changed", { detail: { accountId: id } }),
    );
  }, []);

  const getDefaultRow = useCallback(
    (identityId: number, context: SignatureContext) =>
      config.defaults.find((d) => d.identity_id === identityId && d.context === context),
    [config.defaults],
  );

  const accountDefaultLabel = useCallback(
    (context: SignatureContext): string => {
      const row = getDefaultRow(0, context);
      if (!row || row.signature_id === null) return "None";
      return presetById.get(row.signature_id)?.name ?? "None";
    },
    [getDefaultRow, presetById],
  );

  const defaultSelectValue = useCallback(
    (context: SignatureContext): string => {
      const row = getDefaultRow(scopeId, context);
      if (!row) {
        return scopeId > 0 ? INHERIT_VALUE : NONE_VALUE;
      }
      if (row.signature_id === null) return NONE_VALUE;
      return String(row.signature_id);
    },
    [getDefaultRow, scopeId],
  );

  const handleDefaultChange = useCallback(
    async (context: SignatureContext, rawValue: string) => {
      if (!accountId) return;
      setBusy(true);
      setError(null);
      try {
        if (rawValue === INHERIT_VALUE) {
          await api.signatures.setDefault({
            accountId,
            identityId: scopeId,
            context,
            signatureId: null,
            inherit: true,
          });
        } else {
          const signatureId = rawValue === NONE_VALUE ? null : Number(rawValue);
          await api.signatures.setDefault({
            accountId,
            identityId: scopeId,
            context,
            signatureId,
            inherit: false,
          });
        }
        await reload(accountId);
        notifyChanged(accountId);
      } catch (e) {
        setError(String(e));
      } finally {
        setBusy(false);
      }
    },
    [accountId, notifyChanged, reload, scopeId],
  );

  const handleSavePreset = useCallback(async () => {
    if (!accountId || !editing) return;
    const name = editing.name.trim();
    const html = normalizeSignatureInput(editing.html);
    if (!name) {
      setError("Signature name cannot be empty.");
      return;
    }
    if (!html) {
      setError("Signature content cannot be empty.");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const isFirstInScope =
        editing.id === null &&
        !config.defaults.some((d) => d.identity_id === scopeId) &&
        presetsInScope.length === 0;
      const saved = await api.signatures.upsert({
        id: editing.id,
        accountId,
        identityId: scopeId === 0 ? null : scopeId,
        name,
        html,
      });
      if (isFirstInScope) {
        await Promise.all([
          api.signatures.setDefault({
            accountId,
            identityId: scopeId,
            context: "new",
            signatureId: saved.id,
          }),
          api.signatures.setDefault({
            accountId,
            identityId: scopeId,
            context: "reply",
            signatureId: saved.id,
          }),
          api.signatures.setDefault({
            accountId,
            identityId: scopeId,
            context: "styled",
            signatureId: null,
          }),
        ]);
      }
      setEditing(null);
      await reload(accountId);
      notifyChanged(accountId);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }, [accountId, config.defaults, editing, notifyChanged, presetsInScope.length, reload, scopeId]);

  const handleDeletePreset = useCallback(
    async (preset: SignaturePreset) => {
      if (!accountId) return;
      setBusy(true);
      setError(null);
      try {
        await api.signatures.delete(preset.id);
        if (editing?.id === preset.id) setEditing(null);
        await reload(accountId);
        notifyChanged(accountId);
      } catch (e) {
        setError(String(e));
      } finally {
        setBusy(false);
      }
    },
    [accountId, editing?.id, notifyChanged, reload],
  );

  const badgesForPreset = useCallback(
    (presetId: number): string[] => {
      const labels: string[] = [];
      for (const row of CONTEXT_ROWS) {
        const def = getDefaultRow(scopeId, row.context);
        if (def?.signature_id === presetId) {
          labels.push(row.context);
        }
      }
      return labels;
    },
    [getDefaultRow, scopeId],
  );

  if (accounts.length === 0) return null;

  return (
    <section>
      <div className="mb-2 flex items-center justify-between">
        <h3 className="text-xs font-medium uppercase tracking-wider text-content-muted">
          Signatures
        </h3>
        {!editing && (
          <button
            type="button"
            onClick={() => {
              setError(null);
              setEditing({ id: null, name: "", html: "" });
            }}
            className="flex items-center gap-1 rounded px-1.5 py-0.5 text-[11px] text-content-secondary hover:bg-surface hover:text-content"
          >
            <Plus className="h-3 w-3" />
            Add
          </button>
        )}
      </div>

      {accounts.length > 1 && (
        <select
          aria-label="Signature account"
          value={accountId}
          onChange={(e) => setAccountId(e.target.value)}
          className="mb-2 w-full rounded-md border border-border bg-input px-2 py-1.5 text-xs text-content"
        >
          {accounts.map((a) => (
            <option key={a.id} value={a.id}>
              {a.email}
            </option>
          ))}
        </select>
      )}

      {aliasScopes.length > 0 && (
        <select
          aria-label="Signature scope"
          value={String(scopeId)}
          onChange={(e) => {
            setScopeId(Number(e.target.value));
            setEditing(null);
            setError(null);
          }}
          className="mb-2 w-full rounded-md border border-border bg-input px-2 py-1.5 text-xs text-content"
        >
          <option value="0">Account default (all addresses)</option>
          {aliasScopes.map((a) => (
            <option key={a.identity_id!} value={String(a.identity_id!)}>
              Alias: {a.email}
            </option>
          ))}
        </select>
      )}

      {/* Context defaults */}
      <div className="space-y-1.5 rounded-lg bg-surface p-2.5">
        {CONTEXT_ROWS.map(({ context, label, hint }) => (
          <label key={context} className="flex items-center justify-between gap-2 text-xs">
            <span className="min-w-0 truncate text-content" title={hint}>
              {label}
            </span>
            <select
              aria-label={`Default signature for ${label}`}
              disabled={busy}
              value={defaultSelectValue(context)}
              onChange={(e) => void handleDefaultChange(context, e.target.value)}
              className="w-40 shrink-0 rounded-md border border-border bg-input px-2 py-1 text-xs text-content"
            >
              {scopeId > 0 && (
                <option value={INHERIT_VALUE}>
                  Inherit ({accountDefaultLabel(context)})
                </option>
              )}
              <option value={NONE_VALUE}>None</option>
              {selectablePresets.map((p) => (
                <option key={p.id} value={String(p.id)}>
                  {p.name}
                  {scopeId > 0 && p.identity_id === null ? " (account)" : ""}
                </option>
              ))}
            </select>
          </label>
        ))}
        <p className="pt-1 text-[11px] leading-snug text-content-faint">
          Styled HTML emails (rich/card) default to None so designed layouts don&apos;t get a
          redundant footer.
        </p>
      </div>

      {/* Presets list */}
      {presetsInScope.length > 0 ? (
        <ul className="mt-2 space-y-1">
          {presetsInScope.map((preset) => {
            const badges = badgesForPreset(preset.id);
            return (
              <li
                key={preset.id}
                className="flex items-center gap-2 rounded-md bg-surface px-2 py-1.5 text-xs"
              >
                <PenLine className="h-3 w-3 shrink-0 text-content-faint" />
                <span className="min-w-0 flex-1 truncate text-content">{preset.name}</span>
                {badges.length > 0 && (
                  <span className="shrink-0 text-[10px] uppercase tracking-wide text-content-faint">
                    {badges.join(" · ")}
                  </span>
                )}
                <button
                  type="button"
                  onClick={() => {
                    setError(null);
                    setEditing({ id: preset.id, name: preset.name, html: preset.html });
                  }}
                  disabled={busy}
                  aria-label={`Edit ${preset.name}`}
                  className="shrink-0 rounded p-0.5 text-content-faint hover:text-content"
                >
                  <Pencil className="h-3 w-3" />
                </button>
                <button
                  type="button"
                  onClick={() => void handleDeletePreset(preset)}
                  disabled={busy}
                  aria-label={`Delete ${preset.name}`}
                  className="shrink-0 rounded p-0.5 text-content-faint hover:text-content"
                >
                  <Trash2 className="h-3 w-3" />
                </button>
              </li>
            );
          })}
        </ul>
      ) : (
        !editing && (
          <p className="mt-2 text-[11px] text-content-faint">
            No signatures saved for this {scopeId === 0 ? "account" : "alias"} yet.
          </p>
        )
      )}

      {/* Inline add / edit form */}
      {editing && (
        <div className="mt-2 space-y-2 rounded-lg border border-border bg-surface p-2.5">
          <div className="flex items-center justify-between">
            <span className="text-[11px] font-medium text-content-secondary">
              {editing.id === null ? "New signature" : `Edit "${editing.name}"`}
            </span>
            <button
              type="button"
              onClick={() => {
                setEditing(null);
                setError(null);
              }}
              aria-label="Cancel signature edit"
              className="rounded p-0.5 text-content-faint hover:text-content"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
          <input
            type="text"
            value={editing.name}
            onChange={(e) => {
              setEditing({ ...editing, name: e.target.value });
              setError(null);
            }}
            placeholder="Name (e.g. Full, Short)"
            aria-label="Signature name"
            className="w-full rounded-md border border-border bg-input px-2 py-1.5 text-xs text-content placeholder-content-faint outline-none focus:border-accent"
          />
          <textarea
            rows={4}
            value={editing.html}
            onChange={(e) => {
              setEditing({ ...editing, html: e.target.value });
              setError(null);
            }}
            placeholder={"Plain text or HTML...\nBest,\nAlex"}
            aria-label="Signature HTML or text"
            className="w-full resize-y rounded-md border border-border bg-input px-2 py-1.5 font-mono text-[11px] text-content placeholder-content-faint outline-none focus:border-accent"
          />
          {editing.html.trim() && (
            <div className="overflow-hidden rounded-md border border-border-subtle bg-white">
              <div className="border-b border-border-subtle bg-surface px-2 py-0.5 text-[10px] uppercase tracking-wider text-content-faint">
                Preview
              </div>
              <iframe
                title="Signature preview"
                sandbox=""
                srcDoc={buildPreviewSrcDoc(editing.html)}
                className="h-24 w-full border-0 bg-white"
              />
            </div>
          )}
          <div className="flex justify-end gap-1.5">
            <button
              type="button"
              onClick={() => {
                setEditing(null);
                setError(null);
              }}
              className="rounded-md px-2.5 py-1 text-xs text-content-secondary hover:text-content"
            >
              Cancel
            </button>
            <button
              type="button"
              onClick={() => void handleSavePreset()}
              disabled={busy || !editing.name.trim() || !editing.html.trim()}
              className={cn(
                "rounded-md bg-accent px-2.5 py-1 text-xs font-medium text-white hover:opacity-90",
                (busy || !editing.name.trim() || !editing.html.trim()) && "opacity-40",
              )}
            >
              Save
            </button>
          </div>
        </div>
      )}

      {error && <p className="mt-1.5 text-[11px] text-error">{error}</p>}
    </section>
  );
}
