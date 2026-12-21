/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AccountInfo, AgentInfo, SecretInfo } from "../types";
import { SecretSettings } from "./SecretSettings";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

const account: AccountInfo = {
  key: "bot/b1/GITHUB_PW",
  domains: ["github.com"],
  scope: { kind: "bot", id: "b1" },
  keychain: false,
  user_name: "GITHUB_ID",
  user: "ian@acme.dev",
  pass_name: "GITHUB_PW",
};
const token: SecretInfo = {
  name: "API_KEY",
  scope: { kind: "all" },
  storage: "saved",
  keychain: true,
  domains: ["api.example.com"],
  created_at: 1,
  short: false,
};
const calls = {
  secretList: vi.fn(async () => ({
    secrets: [
      { ...token },
      { name: "GITHUB_PW", scope: account.scope, storage: "saved", keychain: false, domains: ["github.com"], created_at: 1, short: false, account: "GITHUB_PW" },
      { name: "GITHUB_ID", scope: account.scope, storage: "saved", keychain: false, domains: ["github.com"], created_at: 1, short: false, shown: "ian@acme.dev" },
    ] as SecretInfo[],
    accounts: [account],
  })),
  accountPickForget: vi.fn(async (_a: string, _s: string) => {}),
  accountPut: vi.fn(async (_a: unknown) => account),
  accountForget: vi.fn(async (_k: string) => {}),
  secretPut: vi.fn(async (_a: unknown) => token),
  secretForget: vi.fn(async (_n: string, _s: string) => {}),
};
vi.mock("../api", () => ({
  api: {
    secretList: () => calls.secretList(),
    accountPut: (a: unknown) => calls.accountPut(a),
    accountForget: (k: string) => calls.accountForget(k),
    accountPickForget: (a: string, s: string) => calls.accountPickForget(a, s),
    secretPut: (a: unknown) => calls.secretPut(a),
    secretForget: (n: string, s: string) => calls.secretForget(n, s),
    siteIcon: async () => null,
  },
  errMsg: (e: unknown) => String(e),
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;
const agents = [{ id: "b1", name: "구현" } as AgentInfo];

async function mount(node: ReactNode) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => root?.render(node));
}

beforeEach(() => Object.values(calls).forEach((f) => f.mockClear()));
afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  document.body.innerHTML = "";
});

function type(input: Element | null | undefined, value: string) {
  if (!(input instanceof HTMLInputElement)) throw new Error("no field");
  const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
  act(() => {
    set?.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
}
const rows = () => [...document.querySelectorAll(".vault-row")].map((r) => r.querySelector("b")?.textContent);
const button = (label: string) =>
  [...document.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent?.trim() === label);

describe("SecretSettings", () => {
  it("lists an account once and the other secrets by name", async () => {
    await mount(<SecretSettings agents={agents} groups={[]} />);
    expect(rows()).toEqual(["github.com", "API_KEY"]);
    expect(document.querySelector(".vault-row span span")?.textContent).toBe("ian@acme.dev");
    expect(document.body.textContent).not.toContain("hunter");
  });

  it("filters by tab and by search", async () => {
    await mount(<SecretSettings agents={agents} groups={[]} />);
    act(() => button("환경 값 1")?.click());
    expect(rows()).toEqual(["API_KEY"]);
    act(() => button("전체 2")?.click());
    type(document.querySelector(".vault-search input"), "ian");
    expect(rows()).toEqual(["github.com"]);
    type(document.querySelector(".vault-search input"), "zzz");
    expect(document.querySelector(".vault-none")?.textContent).toContain("'zzz' 검색 결과가 없어요");
  });

  it("opens an account as a table, and edits it in place keeping the password", async () => {
    await mount(<SecretSettings agents={agents} groups={[]} />);
    act(() => document.querySelector<HTMLButtonElement>(".vault-row")?.click());
    const dialog = document.querySelector(".vm-dialog");
    expect(dialog?.getAttribute("data-mode")).toBe("view");
    expect(dialog?.textContent).toContain("봇 · 구현");
    expect(dialog?.textContent).not.toContain("GITHUB_PW");
    expect(dialog?.textContent).toContain("저장 위치Crew에 보관");
    act(() => button("편집")?.click());
    expect(dialog?.getAttribute("data-mode")).toBe("edit");
    type(dialog?.querySelector('input[aria-label="사용자 이름"]'), "ian@new.dev");
    await act(async () => button("저장")?.click());
    expect(calls.accountPut).toHaveBeenCalledWith({
      old: "bot/b1/GITHUB_PW",
      domains: ["github.com"],
      about: null,
      scope: "bot/b1",
      keychain: false,
      user: "ian@new.dev",
      pass: null,
    });
    expect(dialog?.getAttribute("data-mode")).toBe("view");
  });

  it("turns the Keychain copy on from its words, in the shared switch row", async () => {
    await mount(<SecretSettings agents={agents} groups={[]} />);
    act(() => document.querySelector<HTMLButtonElement>(".vault-row")?.click());
    act(() => button("편집")?.click());
    const label = document.querySelector<HTMLLabelElement>(".vm-dialog .settings-notify > label.field")!;
    expect(label.textContent).toBe("맥 키체인에도 저장");
    act(() => label.click());
    await act(async () => button("저장")?.click());
    expect(calls.accountPut).toHaveBeenCalledWith(expect.objectContaining({ keychain: true }));
  });

  it("adds an account named from its site", async () => {
    await mount(<SecretSettings agents={agents} groups={[]} />);
    act(() => button("새 항목")?.click());
    act(() => button("계정")?.click());
    const dialog = document.querySelector(".vm-dialog");
    type(dialog?.querySelector('input[aria-label="웹사이트"]'), "gitlab.acme.dev");
    expect(dialog?.textContent).not.toContain("GITLAB_ID");
    type(dialog?.querySelector('input[aria-label="사용자 이름"]'), "deploy-bot");
    type(dialog?.querySelector('input[aria-label="비밀번호"]'), "s3cret-pass");
    await act(async () => button("추가")?.click());
    expect(calls.accountPut).toHaveBeenCalledWith(
      expect.objectContaining({ old: null, domains: ["gitlab.acme.dev"], user: "deploy-bot", pass: "s3cret-pass", scope: "all", keychain: false }),
    );
  });

  it("refuses a name a bot could not ask by", async () => {
    await mount(<SecretSettings agents={agents} groups={[]} />);
    act(() => button("새 항목")?.click());
    act(() => button("환경 값")?.click());
    const dialog = document.querySelector(".vm-dialog");
    type(dialog?.querySelector('input[aria-label="이름"]'), "1bad");
    type(dialog?.querySelector('input[aria-label="값"]'), "value-123");
    await act(async () => button("추가")?.click());
    expect(calls.secretPut).not.toHaveBeenCalled();
    expect(dialog?.textContent).toContain("이름은 대문자");
  });

  it("lists a kept account pick as bot → id, and forgetting it takes back only the pick", async () => {
    const list = await calls.secretList();
    calls.secretList.mockClear();
    const kept = { ...list, picks: [{ agent: "b1", site: "github.com", account: account.key }] };
    calls.secretList.mockImplementationOnce(async () => kept);
    await mount(<SecretSettings agents={agents} groups={[]} />);
    const picks = document.querySelector(".vault-picks")!;
    expect(picks.querySelector("h3")?.textContent).toBe("봇마다 정해 둔 계정");
    expect(picks.textContent).toContain("구현 → ian@acme.dev");
    expect(picks.textContent).toContain("github.com");
    // Says the account stays, and the button does not read as a delete.
    expect(picks.textContent).toContain("계정과 비밀번호는 그대로 남아요");
    const remove = picks.querySelector<HTMLButtonElement>("button")!;
    expect(remove.textContent).toBe("기억 해제");
    expect(remove.getAttribute("aria-label")).toBe("구현의 github.com 계정 기억 해제");
    await act(async () => remove.click());
    expect(calls.accountPickForget).toHaveBeenCalledWith("b1", "github.com");
    // Only the pick goes: no secret or account is deleted or written.
    expect(calls.accountForget).not.toHaveBeenCalled();
    expect(calls.secretForget).not.toHaveBeenCalled();
    expect(calls.accountPut).not.toHaveBeenCalled();
    expect(calls.secretPut).not.toHaveBeenCalled();
    // The account itself is still listed.
    expect(document.querySelector(".vault-list")?.textContent).toContain("ian@acme.dev");
    expect(calls.secretList).toHaveBeenCalledTimes(2);
    expect(document.querySelector(".vault-picks")).toBeNull();
  });

  it("has no ⋯ menu", async () => {
    await mount(<SecretSettings agents={agents} groups={[]} />);
    expect(document.querySelector(".vault-more")).toBeNull();
  });

  it("moves an env value to another scope without asking for the value again", async () => {
    await mount(<SecretSettings agents={agents} groups={[]} />);
    act(() => document.querySelectorAll<HTMLButtonElement>(".vault-row")[1]?.click());
    act(() => button("편집")?.click());
    act(() => [...document.querySelectorAll<HTMLButtonElement>(".vm-scope .seg button")].find((b) => b.textContent === "봇")?.click());
    await act(async () => button("저장")?.click());
    expect(calls.secretPut).toHaveBeenCalledWith(
      expect.objectContaining({ name: "API_KEY", scope: "bot/b1", oldScope: "all", value: null }),
    );
    expect(calls.secretForget).not.toHaveBeenCalled();
  });

  it("asks in a dialog before deleting, and Escape or Cancel leaves it", async () => {
    await mount(<SecretSettings agents={agents} groups={[]} />);
    act(() => document.querySelectorAll<HTMLButtonElement>(".vault-row")[1]?.click());
    const asked = () => document.querySelector(".confirm-over .dialog");
    act(() => button("삭제")?.click());
    expect(asked()?.textContent).toContain("비밀 값을 삭제할까요?");
    expect(asked()?.textContent).toContain("API_KEY");
    act(() => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    });
    expect(asked()).toBeNull();
    act(() => button("삭제")?.click());
    expect(calls.secretForget).not.toHaveBeenCalled();
    await act(async () => asked()?.querySelector<HTMLButtonElement>("button.danger")?.click());
    expect(calls.secretForget).toHaveBeenCalledWith("API_KEY", "all");
  });
});
