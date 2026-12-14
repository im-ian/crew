/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { SecretCard as Card } from "../types";
import { SecretCard } from "./SecretCard";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

const secretAnswer = vi.fn(async (_args: unknown) => {});
const clip = { text: "", read: true };
vi.mock("../clipboard", () => ({
  readClipboard: async () => {
    if (!clip.read) throw new Error("refused");
    return clip.text;
  },
}));

vi.mock("../api", () => ({
  api: { secretAnswer: (args: unknown) => secretAnswer(args) },
  errMsg: (e: unknown) => String(e),
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

function mount(node: ReactNode) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(node));
}

beforeEach(() => {
  secretAnswer.mockClear();
  Object.assign(clip, { text: "", read: true });
});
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

const login: Card = {
  id: "c1",
  fields: [{ name: "GITHUB_PW", about: "GitHub 비밀번호", domains: ["github.com"] }],
  user: "GITHUB_ID",
  scope: "bot",
  group: "g1",
  storage: "memory",
  keychain: false,
  state: "pending",
};
const tokens: Card = {
  id: "c2",
  fields: [
    { name: "GH_TOKEN", domains: ["github.com"] },
    { name: "API_KEY", domains: ["api.example.com"] },
  ],
  scope: "bot",
  group: null,
  storage: "memory",
  keychain: false,
  state: "pending",
};
const fields = () => [...(host?.querySelectorAll<HTMLInputElement>(".secret-field input") ?? [])];

describe("SecretCard", () => {
  it("asks a login by 아이디 and 비밀번호, never by the names the bot uses", () => {
    mount(<SecretCard card={login} agentId="b1" messageId="m1" asker="구현" />);
    const text = host?.textContent ?? "";
    expect(text).toContain("github.com 로그인");
    expect(text).toContain("구현이 github.com에 쓰려고 요청했어요.");
    expect([...(host?.querySelectorAll(".secret-flabel") ?? [])].map((c) => c.textContent)).toEqual(["아이디", "비밀번호"]);
    expect(text).not.toContain("GITHUB_ID");
    expect(text).not.toContain("GITHUB_PW");
    expect(fields()[1]?.type).toBe("password");
  });

  it("sends a one-off for this bot when 보관 stays off", async () => {
    mount(<SecretCard card={login} agentId="b1" messageId="m1" asker="구현" />);
    const send = host?.querySelector<HTMLButtonElement>(".choice-submit");
    expect(send?.disabled).toBe(true);
    type(fields()[0], "ian");
    type(fields()[1], "hunter2-long");
    expect(send?.disabled).toBe(false);
    await act(async () => send?.click());
    expect(secretAnswer).toHaveBeenCalledWith({
      agent: "b1",
      messageId: "m1",
      values: ["hunter2-long"],
      userValue: "ian",
      scope: "bot",
      storage: "memory",
      keychain: false,
      domains: [["github.com"]],
      closed: false,
    });
  });

  it("opens who may use it and the Keychain copy when kept", async () => {
    mount(<SecretCard card={login} agentId="b1" messageId="m1" asker="구현" />);
    const fold = host?.querySelector(".secret-fold");
    expect(fold?.getAttribute("aria-hidden")).toBe("true");
    const [keep, keychain] = host?.querySelectorAll<HTMLInputElement>("input.switch") ?? [];
    act(() => keep.click());
    expect(fold?.getAttribute("aria-hidden")).toBe("false");
    const group = [...(host?.querySelectorAll<HTMLButtonElement>(".seg button") ?? [])].find((b) => b.textContent === "이 그룹");
    act(() => group?.click());
    act(() => keychain.click());
    type(fields()[0], "ian");
    type(fields()[1], "hunter2-long");
    await act(async () => host?.querySelector<HTMLButtonElement>(".choice-submit")?.click());
    expect(secretAnswer).toHaveBeenCalledWith(expect.objectContaining({ scope: "group", storage: "saved", keychain: true }));
  });

  it("shows each token row by its name and spreads pasted KEY=VALUE lines over them", () => {
    mount(<SecretCard card={tokens} agentId="b1" messageId="m1" asker="인프라" />);
    expect([...(host?.querySelectorAll(".secret-label code") ?? [])].map((c) => c.textContent)).toEqual(["GH_TOKEN", "API_KEY"]);
    const first = fields()[0];
    const paste = new Event("paste", { bubbles: true, cancelable: true }) as Event & { clipboardData: unknown };
    paste.clipboardData = { getData: () => 'export GH_TOKEN="ghp_abc"\nAPI_KEY=sk_1\nOTHER=x' };
    act(() => {
      first.dispatchEvent(paste);
    });
    expect(fields().map((f) => f.value)).toEqual(["ghp_abc", "sk_1"]);
    expect(host?.querySelector(".secret-pasted")?.textContent).toBe("GH_TOKEN API_KEY 입력됨 · 요청하지 않은 1개는 무시했어요");
    expect(host?.textContent).not.toContain("ghp_abc");
  });

  it("fills the rows from 클립보드에서 붙여넣기 and only reads the clipboard", async () => {
    clip.text = "GH_TOKEN=ghp_abc\nAPI_KEY=sk_1";
    mount(<SecretCard card={tokens} agentId="b1" messageId="m1" asker="인프라" />);
    await act(async () => host?.querySelector<HTMLButtonElement>(".secret-paste-bar button")?.click());
    expect(fields().map((f) => f.value)).toEqual(["ghp_abc", "sk_1"]);
    expect(host?.querySelector(".secret-pasted")?.textContent).toBe("GH_TOKEN API_KEY 입력됨");
  });

  it("falls back to ⌘V where the clipboard cannot be read", async () => {
    clip.read = false;
    mount(<SecretCard card={tokens} agentId="b1" messageId="m1" asker="인프라" />);
    await act(async () => host?.querySelector<HTMLButtonElement>(".secret-paste-bar button")?.click());
    expect(host?.querySelector(".secret-pasted")?.textContent).toContain("⌘V");
    expect(document.activeElement).toBe(fields()[0]);
  });

  it("closes the card without values when declined", async () => {
    mount(<SecretCard card={tokens} agentId="b1" messageId="m1" asker="인프라" />);
    await act(async () => host?.querySelector<HTMLButtonElement>(".secret-deny")?.click());
    expect(secretAnswer).not.toHaveBeenCalled();
    await act(async () => document.querySelector<HTMLButtonElement>(".close-card-actions .primary")?.click());
    expect(secretAnswer).toHaveBeenCalledWith(expect.objectContaining({ values: ["", ""], closed: true, userValue: null }));
  });

  it("sends the words left on closing", async () => {
    mount(<SecretCard card={{ ...tokens, id: "noted" }} agentId="b1" messageId="m1" asker="인프라" />);
    await act(async () => host?.querySelector<HTMLButtonElement>(".choice-x")?.click());
    const box = document.querySelector<HTMLTextAreaElement>(".close-card-note")!;
    const set = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!;
    act(() => {
      set.call(box, "토큰 없이 해 줘");
      box.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await act(async () => document.querySelector<HTMLButtonElement>(".close-card-actions .primary")?.click());
    expect(secretAnswer).toHaveBeenCalledWith(expect.objectContaining({ closed: true, note: "토큰 없이 해 줘" }));
  });

  it("offers no group when the bot is in none", () => {
    mount(<SecretCard card={tokens} agentId="b1" messageId="m1" asker="인프라" />);
    expect([...(host?.querySelectorAll(".seg button") ?? [])].map((b) => b.textContent)).toEqual(["이 봇만", "모든 봇"]);
  });

  it("says how it was kept once answered, and warns when too short to mask", () => {
    mount(
      <SecretCard
        card={{ ...login, state: "saved", storage: "saved", keychain: true, short: ["GITHUB_PW"] }}
        agentId="b1"
        messageId="m1"
        asker="구현"
      />,
    );
    const text = host?.textContent ?? "";
    expect(text).toContain("입력했어요 · Crew에 보관 · 키체인에도");
    expect(text).toContain("값이 짧아서 출력에서 가려지지 않아요.");
    expect(text).not.toContain("GITHUB_PW");
    expect(host?.querySelector("input")).toBeNull();
  });
});
