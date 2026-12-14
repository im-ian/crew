/**
 * @vitest-environment happy-dom
 */
import { invoke } from "@tauri-apps/api/core";
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AgentInfo, ChoiceCard as ChoiceCardData } from "../types";
import { ChoiceCard } from "./ChatThread";
import { forgetSiteIcons } from "./SiteIcon";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async () => null),
  convertFileSrc: (path: string) => `asset://localhost${encodeURI(path)}`,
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

beforeEach(() => {
  forgetSiteIcons();
  vi.mocked(invoke).mockClear();
});
afterEach(() => {
  vi.useRealTimers();
  act(() => root?.unmount());
  host?.remove();
  document.body.innerHTML = "";
});

function card(over: Partial<ChoiceCardData> = {}, offerNew = true): ChoiceCardData {
  return {
    id: "acct-1",
    state: "pending",
    crew_only: true,
    title: "github.com 계정 고르기",
    questions: [
      {
        question: "github.com에서 쓸 계정",
        options: [
          { id: "A", label: "GITHUB_PW", description: "아이디 ada-lee · 개인" },
          { id: "B", label: "ACME_PW", description: "아이디 lee-acme · 회사" },
          ...(offerNew ? [{ id: "C", label: "새 계정 입력" }] : []),
        ],
      },
      {
        question: "다음에도 이 계정을 쓸까요?",
        options: [
          { id: "A", label: "이번만" },
          { id: "B", label: "이 봇은 앞으로 이 계정 쓰기" },
        ],
        when: [{ q: 0, any: ["GITHUB_PW", "ACME_PW"] }],
      },
    ],
    account: {
      site: "github.com",
      tool: "git",
      command: "git push origin main",
      accounts: [
        { user: "ada-lee", about: "개인", pass_name: "GITHUB_PW", used_at: 1_000 },
        { user: "lee-acme", about: "회사", pass_name: "ACME_PW", used_at: 2_000 },
      ],
      offer_new: offerNew,
      until: Date.now() + 4 * 60_000 + 32_000,
    },
    ...over,
  };
}

const rows = () => [...document.querySelectorAll<HTMLButtonElement>(".acct-row")];
const sendButton = () => document.querySelector<HTMLButtonElement>(".acct-send")!;

describe("AccountCard", () => {
  it("draws the account card instead of the question card, with ids and no password", async () => {
    await mount(<ChoiceCard card={card()} agents={agents} asker="b1" onAnswer={vi.fn()} />);
    const el = document.querySelector(".choice-card.acct.is-pending")!;
    expect(el).not.toBeNull();
    expect(el.querySelector(".acct-title b")?.textContent).toBe("github.com 계정 고르기");
    expect(el.querySelector(".acct-title code")?.textContent).toBe("git push origin main");
    expect(el.querySelector(".acct-title > span")?.textContent).toBe("구현이 git push origin main에 쓸 계정을 물어요");
    expect(rows().map((r) => r.querySelector("b")?.textContent)).toEqual(["ada-lee", "lee-acme", "새 계정 입력"]);
    expect(rows()[0].textContent).toContain("개인");
    expect(rows()[0].querySelector(".acct-var")?.textContent).toBe("GITHUB_PW");
    expect(el.querySelector(".acct-kt em")?.textContent).toBe("설정 › 시크릿에서 바꿀 수 있어요");
    // No option letters or plain question rows from the generic card.
    expect(el.querySelector(".choice-list")).toBeNull();
  });

  it("starts on the account used last and sends it for this time only", async () => {
    const onAnswer = vi.fn();
    await mount(<ChoiceCard card={card()} agents={agents} asker="b1" onAnswer={onAnswer} />);
    expect(rows()[1].getAttribute("aria-checked")).toBe("true");
    act(() => rows()[0].click());
    expect(rows()[0].getAttribute("aria-checked")).toBe("true");
    expect(sendButton().textContent).toBe("이 계정으로");
    await act(async () => sendButton().click());
    expect(onAnswer).toHaveBeenCalledTimes(1);
    const [answers, values, others, closed] = onAnswer.mock.calls[0];
    expect(answers).toEqual([["A"], ["A"]]);
    expect(values).toEqual([[], []]);
    expect(others).toEqual(["", ""]);
    expect(closed).toBe(false);
  });

  it("sends the keep option when 'from now on' is checked", async () => {
    const onAnswer = vi.fn();
    await mount(<ChoiceCard card={card()} agents={agents} asker="b1" onAnswer={onAnswer} />);
    const box = document.querySelector<HTMLInputElement>(".acct-keep input")!;
    act(() => box.click());
    await act(async () => sendButton().click());
    expect(onAnswer.mock.calls[0][0]).toEqual([["B"], ["B"]]);
  });

  it("a new account turns the keep row off and sends no second answer", async () => {
    const onAnswer = vi.fn();
    await mount(<ChoiceCard card={card()} agents={agents} asker="b1" onAnswer={onAnswer} />);
    act(() => document.querySelector<HTMLInputElement>(".acct-keep input")!.click());
    act(() => rows()[2].click());
    expect(document.querySelector(".acct-keep")?.classList.contains("is-off")).toBe(true);
    expect(document.querySelector<HTMLInputElement>(".acct-keep input")!.disabled).toBe(true);
    expect(sendButton().textContent).toBe("새 계정 적기");
    await act(async () => sendButton().click());
    expect(onAnswer.mock.calls[0][0]).toEqual([["C"], []]);
  });

  it("counts down, then says the command stopped waiting and still takes a pick", async () => {
    vi.useFakeTimers({ toFake: ["Date", "setInterval", "clearInterval"] });
    vi.setSystemTime(1_000_000);
    const onAnswer = vi.fn();
    await mount(<ChoiceCard card={card({ account: { ...card().account!, until: 1_000_000 + 4 * 60_000 + 32_000 } })} agents={agents} asker="b1" onAnswer={onAnswer} />);
    expect(document.querySelector(".acct-wait")?.textContent).toBe("4:32 남음");
    act(() => vi.advanceTimersByTime(2_000));
    expect(document.querySelector(".acct-wait")?.textContent).toBe("4:30 남음");
    act(() => vi.advanceTimersByTime(5 * 60_000));
    const wait = document.querySelector(".acct-wait")!;
    expect(wait.classList.contains("is-late")).toBe(true);
    expect(wait.textContent).toBe("기다리던 명령은 끝났어요 · 고르면 구현에게 전해져요");
    expect(sendButton().disabled).toBe(false);
    await act(async () => sendButton().click());
    expect(onAnswer).toHaveBeenCalledTimes(1);
  });

  it("asks for the site's icon with the host alone", async () => {
    await mount(<ChoiceCard card={card()} agents={agents} asker="b1" onAnswer={vi.fn()} />);
    const asks = vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === "site_icon");
    expect(asks.length).toBeGreaterThan(0);
    for (const [, args] of asks) expect(args).toEqual({ host: "github.com" });
  });

  it("shows the site's icon when it comes, its letter until then", async () => {
    vi.mocked(invoke).mockImplementation(async (cmd: string) =>
      cmd === "site_icon" ? "data:image/png;base64,iVBORw0KGgo=" : null,
    );
    await mount(<ChoiceCard card={card()} agents={agents} asker="b1" onAnswer={vi.fn()} />);
    await act(async () => {});
    const tile = document.querySelector(".acct-head .vault-tile")!;
    expect(tile.classList.contains("is-icon")).toBe(true);
    expect(tile.querySelector("img")?.getAttribute("src")).toBe("data:image/png;base64,iVBORw0KGgo=");
    vi.mocked(invoke).mockImplementation(async () => null);
  });

  it("closes through the close dialog, with the words left", async () => {
    const onAnswer = vi.fn();
    await mount(<ChoiceCard card={card()} agents={agents} asker="b1" onAnswer={onAnswer} />);
    act(() => document.querySelector<HTMLButtonElement>(".acct-x")!.click());
    const box = document.querySelector<HTMLTextAreaElement>("textarea.close-card-note")!;
    expect(box).not.toBeNull();
    act(() => {
      const set = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!;
      set.call(box, "회사 계정은 다음에");
      box.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await act(async () => document.querySelector<HTMLButtonElement>(".close-card-actions .primary")!.click());
    expect(onAnswer).toHaveBeenCalledTimes(1);
    const call = onAnswer.mock.calls[0];
    expect(call[0]).toEqual([[], []]);
    expect(call[3]).toBe(true);
    expect(call[5]).toBe("회사 계정은 다음에");
  });

  it("folds an answered card to one line with the account and the keep pill", async () => {
    const answered = card({ state: "answered" });
    answered.questions[0].selected = ["B"];
    answered.questions[1].selected = ["B"];
    await mount(<ChoiceCard card={answered} agents={agents} asker="b1" onAnswer={vi.fn()} />);
    const done = document.querySelector(".choice-card.acct.is-answered .acct-done")!;
    expect(done.querySelector("b")?.textContent).toBe("lee-acme · 회사");
    expect(done.querySelector(".acct-pill")?.textContent).toBe("앞으로 이 계정");
    expect(done.querySelector(".acct-state")?.textContent).toBe("고름");
    expect(document.querySelector(".acct-row")).toBeNull();
  });

  it("an answer for this time only has no pill", async () => {
    const answered = card({ state: "answered" });
    answered.questions[0].selected = ["A"];
    answered.questions[1].selected = ["A"];
    await mount(<ChoiceCard card={answered} agents={agents} asker="b1" />);
    expect(document.querySelector(".acct-pill")).toBeNull();
    expect(document.querySelector(".acct-done b")?.textContent).toBe("ada-lee · 개인");
  });

  it("a closed card is one line that says it was closed", async () => {
    await mount(<ChoiceCard card={card({ state: "closed" })} agents={agents} asker="b1" />);
    const el = document.querySelector(".choice-card.acct.is-closed")!;
    expect(el.querySelector("b")?.textContent).toBe("github.com 계정 고르기");
    expect(el.querySelector(".acct-state")?.textContent).toBe("닫힘");
    expect(el.querySelector(".acct-x")).toBeNull();
  });

  it("a sign-in card says so and offers no command", async () => {
    await mount(
      <ChoiceCard
        card={card({ account: { ...card().account!, tool: "login", command: null } })}
        agents={agents}
        asker="b1"
        onAnswer={vi.fn()}
      />,
    );
    expect(document.querySelector(".acct-title > span")?.textContent).toBe("구현이 github.com에 로그인하려고 해요");
  });
});
