import type { Account, SendAsAddress } from "@/types/email";

/**
 * The composer picks an ADDRESS, not an account, since an account can own aliases.
 * Pure, so override and reply-default rules are testable. Matching which address received a
 * message stays in Rust (`db::identities::match_send_as`) so compose and MCP agree (gotcha #36).
 */

/** Lowercase + trim. Mirrors `db::identities::normalize_addr`. */
export function normalizeAddr(addr: string | null | undefined): string {
  return (addr ?? "").trim().toLowerCase();
}

export function sameAddress(a: string | null | undefined, b: string | null | undefined): boolean {
  const left = normalizeAddr(a);
  return left !== "" && left === normalizeAddr(b);
}

/**
 * The account's own address alone, used until `list_send_as` answers. Returning `[]` would blank
 * the From row on every open.
 */
export function primaryOnly(account: Account): SendAsAddress[] {
  return [
    {
      account_id: account.id,
      email: account.email,
      display_name: account.display_name ?? null,
      signature_html: null,
      is_primary: true,
      identity_id: null,
    },
  ];
}

/**
 * All picker addresses in account order, primary first. An account not yet in `byAccount`
 * contributes its primary so it never vanishes.
 */
export function fromOptions(
  accounts: Account[],
  byAccount: Record<string, SendAsAddress[] | undefined>,
): SendAsAddress[] {
  return accounts.flatMap((a) => {
    const list = byAccount[a.id];
    return list && list.length > 0 ? list : primaryOnly(a);
  });
}

/**
 * Precedence: the user's `overrideEmail`, then `replyDefaultEmail` (separate, so a late one can't
 * overwrite a choice), then the primary.
 * Values not in `options` are IGNORED, since the current account can't send as them and the
 * backend would refuse.
 */
export function resolveFrom(
  options: SendAsAddress[],
  accountId: string | undefined,
  overrideEmail: string | null,
  replyDefaultEmail: string | null,
): SendAsAddress | undefined {
  const forAccount = options.filter((o) => o.account_id === accountId);
  const pool = forAccount.length > 0 ? forAccount : options;
  const pick = (email: string | null) =>
    email ? pool.find((o) => sameAddress(o.email, email)) : undefined;
  return pick(overrideEmail) ?? pick(replyDefaultEmail) ?? pool.find((o) => o.is_primary) ?? pool[0];
}

/** `Name <addr>` when there is a name, the bare address otherwise. */
export function sendAsLabel(address: SendAsAddress | undefined): string {
  if (!address) return "";
  return address.display_name
    ? `${address.display_name} <${address.email}>`
    : address.email;
}

/**
 * Whether the From row is worth showing at all. One account with one address
 * is the pre-alias world and keeps the pre-alias chrome — a picker with a
 * single immovable entry is noise in a window that is already dense.
 */
export function shouldShowFromPicker(options: SendAsAddress[]): boolean {
  return options.length > 1;
}
