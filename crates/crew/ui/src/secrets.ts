// What the secret card and Settings › 시크릿 work out without the daemon:
// scope keys, accounts apart from other secrets, search, and the names an
// account's id and password go by. No value ever passes through here.
import type { AccountInfo, SecretCard, SecretInfo, SecretScope, SecretStorage } from "./types";

/** `bot/<id>`, `group/<id>`, or `all`: how the daemon names a scope. */
export function scopeKey(scope: SecretScope): string {
  return scope.kind === "all" ? "all" : `${scope.kind}/${scope.id}`;
}

/** The env-style name a bot asks by: `[A-Z_][A-Z0-9_]*`, up to 64 characters. */
export const SECRET_NAME = /^[A-Z_][A-Z0-9_]{0,63}$/;

/**
 * Accounts as they come, and every other secret: the id and password an
 * account holds are shown as the account, not twice.
 */
export function splitVault(
  secrets: SecretInfo[],
  accounts: AccountInfo[],
): { accounts: AccountInfo[]; others: SecretInfo[] } {
  const held = new Set(
    accounts.flatMap((a) => [`${scopeKey(a.scope)}/${a.user_name}`, `${scopeKey(a.scope)}/${a.pass_name}`]),
  );
  const others = secrets
    .filter((s) => !s.account && !held.has(`${scopeKey(s.scope)}/${s.name}`))
    .sort((a, b) => a.name.localeCompare(b.name));
  const sorted = [...accounts].sort((a, b) => (a.domains[0] ?? "").localeCompare(b.domains[0] ?? ""));
  return { accounts: sorted, others };
}

/** A row matches when the words typed appear in its site, id, names or note. */
export function vaultMatch(words: string, fields: (string | null | undefined)[]): boolean {
  const q = words.trim().toLowerCase();
  if (!q) return true;
  const hay = fields.filter(Boolean).join(" ").toLowerCase();
  return q.split(/\s+/).every((w) => hay.includes(w));
}

/** `github.com` → `GITHUB_ID` and `GITHUB_PW`: the names a new account goes by. */
export function accountNames(site: string): { user: string; pass: string } | null {
  const host = cleanDomains(site)[0];
  if (!host) return null;
  const parts = host.split(".");
  // `www.github.com` and `github.com` both read as GITHUB.
  const word = (parts.length > 2 && parts[0] === "www" ? parts[1] : parts[0]) || "";
  let base = word.toUpperCase().replace(/[^A-Z0-9]+/g, "_").replace(/^_+|_+$/g, "");
  if (!base) return null;
  if (/^[0-9]/.test(base)) base = "_" + base;
  base = base.slice(0, 60);
  return { user: `${base}_ID`, pass: `${base}_PW` };
}

/** Hosts from what was typed: commas or spaces between, a scheme or path dropped. */
export function cleanDomains(text: string): string[] {
  const out: string[] = [];
  for (const raw of text.split(/[\s,]+/)) {
    const host = raw
      .trim()
      .toLowerCase()
      .replace(/^[a-z][a-z0-9+.-]*:\/\//, "")
      .replace(/[/?#].*$/, "")
      .replace(/:\d+$/, "");
    if (host && !out.includes(host)) out.push(host);
  }
  return out;
}

/**
 * What a card sends besides the value. Not kept, it is this bot's alone and
 * gone when Crew restarts; kept, it goes where the card says.
 */
export function cardChoice(
  card: Pick<SecretCard, "domains">,
  pick: { keep: boolean; keychain: boolean; scope: SecretCard["scope"] },
): { scope: SecretCard["scope"]; storage: SecretStorage; domains: string[] } {
  return {
    scope: pick.keep ? pick.scope : "bot",
    storage: !pick.keep ? "memory" : pick.keychain ? "keychain" : "saved",
    domains: card.domains,
  };
}

/** The scopes a card offers: a group only when the bot is in one. */
export function cardScopes(card: Pick<SecretCard, "group">): SecretCard["scope"][] {
  return card.group ? ["bot", "group", "all"] : ["bot", "all"];
}
