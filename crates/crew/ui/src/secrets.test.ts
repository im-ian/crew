import { describe, expect, it } from "vitest";
import { accountNames, cardChoice, cardScopes, cleanDomains, scopeKey, splitVault, vaultMatch } from "./secrets";
import type { AccountInfo, SecretInfo } from "./types";

const secret = (name: string, extra: Partial<SecretInfo> = {}): SecretInfo => ({
  name,
  scope: { kind: "bot", id: "b1" },
  storage: "saved",
  domains: [],
  created_at: 1,
  short: false,
  ...extra,
});

describe("scopeKey", () => {
  it("names a scope the way the daemon reads it", () => {
    expect(scopeKey({ kind: "bot", id: "b1" })).toBe("bot/b1");
    expect(scopeKey({ kind: "group", id: "g1" })).toBe("group/g1");
    expect(scopeKey({ kind: "all" })).toBe("all");
  });
});

describe("splitVault", () => {
  const account: AccountInfo = {
    key: "bot/b1/GITHUB_PW",
    domains: ["github.com"],
    scope: { kind: "bot", id: "b1" },
    storage: "saved",
    user_name: "GITHUB_ID",
    user: "ian",
    pass_name: "GITHUB_PW",
  };
  it("shows an account's id and password as the account, not twice", () => {
    const { accounts, others } = splitVault(
      [secret("GITHUB_PW", { account: "GITHUB_PW" }), secret("GITHUB_ID"), secret("API_KEY")],
      [account],
    );
    expect(accounts).toHaveLength(1);
    expect(others.map((s) => s.name)).toEqual(["API_KEY"]);
  });
  it("keeps the same name in another scope apart", () => {
    const { others } = splitVault([secret("GITHUB_ID", { scope: { kind: "all" } })], [account]);
    expect(others.map((s) => s.name)).toEqual(["GITHUB_ID"]);
  });
  it("sorts the rest by name", () => {
    const { others } = splitVault([secret("ZED"), secret("API_KEY")], []);
    expect(others.map((s) => s.name)).toEqual(["API_KEY", "ZED"]);
  });
});

describe("vaultMatch", () => {
  it("finds every word typed, in any field, any case", () => {
    expect(vaultMatch("git ian", ["github.com", "ian@acme.dev"])).toBe(true);
    expect(vaultMatch("GITHUB", ["github.com"])).toBe(true);
    expect(vaultMatch("gitlab", ["github.com", null])).toBe(false);
    expect(vaultMatch("  ", ["x"])).toBe(true);
  });
});

describe("accountNames", () => {
  it("makes the names from the site", () => {
    expect(accountNames("github.com")).toEqual({ user: "GITHUB_ID", pass: "GITHUB_PW" });
    expect(accountNames("https://www.github.com/login")).toEqual({ user: "GITHUB_ID", pass: "GITHUB_PW" });
    expect(accountNames("gitlab.acme.dev")).toEqual({ user: "GITLAB_ID", pass: "GITLAB_PW" });
    expect(accountNames("my-site.io")).toEqual({ user: "MY_SITE_ID", pass: "MY_SITE_PW" });
    expect(accountNames("1password.com")).toEqual({ user: "_1PASSWORD_ID", pass: "_1PASSWORD_PW" });
  });
  it("has none without a site", () => {
    expect(accountNames("")).toBeNull();
    expect(accountNames("   ")).toBeNull();
  });
});

describe("cleanDomains", () => {
  it("takes hosts from what was typed", () => {
    expect(cleanDomains("https://API.example.com/v1, github.com github.com:443 ")).toEqual([
      "api.example.com",
      "github.com",
    ]);
  });
});

describe("cardChoice", () => {
  const card = { domains: ["github.com"] };
  it("keeps nothing and lets only this bot use it when 보관 is off", () => {
    expect(cardChoice(card, { keep: false, keychain: true, scope: "all" })).toEqual({
      scope: "bot",
      storage: "memory",
      domains: ["github.com"],
    });
  });
  it("saves in Crew, or the Keychain when asked", () => {
    expect(cardChoice(card, { keep: true, keychain: false, scope: "group" }).storage).toBe("saved");
    expect(cardChoice(card, { keep: true, keychain: true, scope: "group" })).toMatchObject({
      scope: "group",
      storage: "keychain",
    });
  });
  it("offers a group only when the bot is in one", () => {
    expect(cardScopes({ group: null })).toEqual(["bot", "all"]);
    expect(cardScopes({ group: "g1" })).toEqual(["bot", "group", "all"]);
  });
});
