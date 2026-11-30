import { describe, expect, it } from "vitest";
import { accountNames, cardChoice, cardScopes, cleanDomains, envFill, looksLikeEnv, scopeKey, splitVault, vaultMatch } from "./secrets";
import type { AccountInfo, SecretInfo } from "./types";

const secret = (name: string, extra: Partial<SecretInfo> = {}): SecretInfo => ({
  name,
  scope: { kind: "bot", id: "b1" },
  storage: "saved",
  keychain: false,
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
    keychain: false,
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
  const card = { fields: [{ name: "GH_TOKEN", domains: ["github.com"] }, { name: "API_KEY", domains: ["api.example.com"] }] };
  it("is a one-off for this bot when 보관 is off, whatever else was picked", () => {
    expect(cardChoice(card, { keep: false, keychain: true, scope: "all" })).toEqual({
      scope: "bot",
      storage: "memory",
      keychain: false,
      domains: [["github.com"], ["api.example.com"]],
    });
  });
  it("keeps it in Crew, with a Keychain copy when asked", () => {
    expect(cardChoice(card, { keep: true, keychain: false, scope: "group" })).toMatchObject({ storage: "saved", keychain: false, scope: "group" });
    expect(cardChoice(card, { keep: true, keychain: true, scope: "all" })).toMatchObject({ storage: "saved", keychain: true });
  });
  it("offers a group only when the bot is in one", () => {
    expect(cardScopes({ group: null })).toEqual(["bot", "all"]);
    expect(cardScopes({ group: "g1" })).toEqual(["bot", "group", "all"]);
  });
});

describe("envFill", () => {
  const clip = `# deploy\nexport GH_TOKEN="ghp_abc"\nAPI_KEY='sk_live_1'  # prod\nSENTRY_DSN=https://x@y/2\n`;
  it("reads .env lines into the rows that asked, and counts the rest", () => {
    expect(envFill(clip, ["GH_TOKEN", "API_KEY"])).toEqual({
      values: ["ghp_abc", "sk_live_1"],
      filled: ["GH_TOKEN", "API_KEY"],
      skipped: 1,
    });
  });
  it("leaves a row the text does not name", () => {
    expect(envFill("GH_TOKEN=x", ["API_KEY", "GH_TOKEN"]).values).toEqual([undefined, "x"]);
  });
  it("tells .env text from a plain value", () => {
    expect(looksLikeEnv("API_KEY=1")).toBe(true);
    expect(looksLikeEnv("  export A_B = 2")).toBe(true);
    expect(looksLikeEnv("sk_live_abc=")).toBe(true);
    expect(looksLikeEnv("hunter2")).toBe(false);
    expect(looksLikeEnv("=nope")).toBe(false);
  });
});
