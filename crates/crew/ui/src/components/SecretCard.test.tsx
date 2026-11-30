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

beforeEach(() => secretAnswer.mockClear());
afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  document.body.innerHTML = "";
});

function type(input: Element | null, value: string) {
  if (!(input instanceof HTMLInputElement)) throw new Error("no field");
  const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
  act(() => {
    set?.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

const login: Card = {
  id: "c1",
  name: "GITHUB_PW",
  about: "GitHub 비밀번호",
  user: "GITHUB_ID",
  domains: ["github.com"],
  scope: "bot",
  group: "g1",
  storage: "memory",
  state: "pending",
};

describe("SecretCard", () => {
  it("shows the names, never a value, and who asked for which site", () => {
    mount(<SecretCard card={login} agentId="b1" messageId="m1" asker="구현" />);
    const text = host?.textContent ?? "";
    expect(text).toContain("github.com 로그인");
    expect(text).toContain("구현이 github.com에 쓰려고 요청했어요.");
    expect([...(host?.querySelectorAll(".secret-label code") ?? [])].map((c) => c.textContent)).toEqual([
      "GITHUB_ID",
      "GITHUB_PW",
    ]);
    expect(host?.querySelector<HTMLInputElement>(".secret-field:last-child input")?.type).toBe("password");
  });

  it("sends nothing kept and this bot only when 보관 stays off", async () => {
    mount(<SecretCard card={login} agentId="b1" messageId="m1" asker="구현" />);
    const send = host?.querySelector<HTMLButtonElement>(".choice-submit");
    expect(send?.disabled).toBe(true);
    const [userField, passField] = host?.querySelectorAll(".secret-field input") ?? [];
    type(userField, "ian");
    type(passField, "hunter2-long");
    expect(send?.disabled).toBe(false);
    await act(async () => send?.click());
    expect(secretAnswer).toHaveBeenCalledWith({
      agent: "b1",
      messageId: "m1",
      value: "hunter2-long",
      userValue: "ian",
      scope: "bot",
      storage: "memory",
      domains: ["github.com"],
      closed: false,
    });
  });

  it("opens who may use it and the Keychain when kept", async () => {
    mount(<SecretCard card={login} agentId="b1" messageId="m1" asker="구현" />);
    const fold = host?.querySelector(".secret-fold");
    expect(fold?.getAttribute("aria-hidden")).toBe("true");
    const [keep, keychain] = host?.querySelectorAll<HTMLInputElement>("input.switch") ?? [];
    act(() => keep.click());
    expect(fold?.getAttribute("aria-hidden")).toBe("false");
    const group = [...(host?.querySelectorAll<HTMLButtonElement>(".seg button") ?? [])].find(
      (b) => b.textContent === "이 그룹",
    );
    act(() => group?.click());
    act(() => keychain.click());
    const [userField, passField] = host?.querySelectorAll(".secret-field input") ?? [];
    type(userField, "ian");
    type(passField, "hunter2-long");
    await act(async () => host?.querySelector<HTMLButtonElement>(".choice-submit")?.click());
    expect(secretAnswer).toHaveBeenCalledWith(expect.objectContaining({ scope: "group", storage: "keychain" }));
  });

  it("closes the card without a value when declined", async () => {
    mount(<SecretCard card={{ ...login, user: null }} agentId="b1" messageId="m1" asker="구현" />);
    await act(async () => host?.querySelector<HTMLButtonElement>(".secret-deny")?.click());
    expect(secretAnswer).toHaveBeenCalledWith(expect.objectContaining({ value: "", closed: true, userValue: null }));
  });

  it("offers no group when the bot is in none", () => {
    mount(<SecretCard card={{ ...login, group: null }} agentId="b1" messageId="m1" asker="구현" />);
    const labels = [...(host?.querySelectorAll(".seg button") ?? [])].map((b) => b.textContent);
    expect(labels).toEqual(["이 봇만", "모든 봇"]);
  });

  it("says how it was kept once answered, and warns when too short to mask", () => {
    mount(
      <SecretCard
        card={{ ...login, state: "saved", storage: "keychain", short: true }}
        agentId="b1"
        messageId="m1"
        asker="구현"
      />,
    );
    const text = host?.textContent ?? "";
    expect(text).toContain("입력했어요 · 키체인");
    expect(text).toContain("값이 짧아서 출력에서 가려지지 않아요.");
    expect(host?.querySelector("input")).toBeNull();
  });
});
