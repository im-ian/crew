/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { ChoiceCard as ChoiceCardData, SpawnSpec } from "../types";
import { ChoiceCard } from "./ChatThread";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (name: string) =>
    name === "list_models" ? { installed: true, models: ["haiku", "sonnet", "opus"], default: "sonnet" } : null,
  ),
  convertFileSrc: (path: string) => path,
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  document.body.innerHTML = "";
});

let ids = 0;
const spec = (name: string, over: Partial<SpawnSpec> = {}): SpawnSpec => ({
  name,
  task: `${name}의 일`,
  cli: "claude",
  model: "opus",
  effort: "high",
  shape: "circle",
  color: "#4da3ff",
  ...over,
});

function card(specs: SpawnSpec[], over: Partial<ChoiceCardData> = {}, picked?: string[]): ChoiceCardData {
  const letters = ["A", "B", "C", "D"];
  return {
    id: `spawn-${++ids}`,
    state: "pending",
    crew_only: true,
    questions: [
      {
        question: "어떤 서브 봇을 만들까요?",
        multi: true,
        options: [
          ...specs.map((spawn, i) => ({ id: letters[i], label: spawn.name, spawn })),
          { id: letters[specs.length], label: "아무도 만들지 않기", exclusive: true },
        ],
        selected: picked ?? [],
        spawn_facts: { group: "Crew", folder: "~/crew", idle_min: 30, keep_chat: true },
      },
    ],
    ...over,
  };
}

const onAnswer = vi.fn(async () => {});

async function mount(data: ChoiceCardData, onOpenAgent?: (id: string) => void) {
  onAnswer.mockClear();
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () =>
    root?.render(<ChoiceCard card={data} agents={[]} asker="lead" onAnswer={onAnswer} onOpenAgent={onOpenAgent} />),
  );
}

const all = (selector: string) => [...document.querySelectorAll<HTMLButtonElement>(selector)];
const press = async (el: Element | undefined) => {
  if (!el) throw new Error("nothing to press");
  await act(async () => (el as HTMLElement).click());
};
const send = () => document.querySelector<HTMLButtonElement>(".spawn-foot .acct-send")!;
const button = (words: string) => all("button").find((b) => b.textContent === words);
const radio = (words: string) => all("[role=radio]").find((b) => b.textContent?.startsWith(words));

describe("SpawnCard", () => {
  it("starts with every bot checked and sends the offer unchanged", async () => {
    await mount(card([spec("조사"), spec("정리")]));
    expect(all("[role=checkbox]").map((c) => c.getAttribute("aria-checked"))).toEqual(["true", "true"]);
    expect(send().textContent).toBe("2개 만들기");
    await press(send());
    expect(onAnswer).toHaveBeenCalledWith([["A", "B"]], [[]], [""], false, undefined, undefined, []);
  });

  it("sends only the picked bots, with the values the user changed", async () => {
    await mount(card([spec("조사"), spec("정리")]));
    await press(all("[role=checkbox]")[1]);
    await press(all(".spawn-open")[0]);
    await press(radio("sonnet"));
    expect(all(".spawn-chip.is-changed")).toHaveLength(1);
    await press(send());
    expect(onAnswer).toHaveBeenCalledWith([["A"]], [[]], [""], false, undefined, undefined, [
      { id: "A", model: "sonnet", effort: "high" },
    ]);
  });

  it("goes back to what was offered", async () => {
    await mount(card([spec("조사")]));
    await press(all(".spawn-open")[0]);
    await press(radio("haiku"));
    await press(button("제안한 값으로 되돌리기"));
    expect(all(".spawn-chip.is-changed")).toHaveLength(0);
    expect(button("제안한 값으로 되돌리기")).toBeUndefined();
  });

  it("cannot make with nothing picked, and can still refuse", async () => {
    await mount(card([spec("조사"), spec("정리")]));
    for (const box of all("[role=checkbox]")) await press(box);
    expect(send().disabled).toBe(true);
    expect(document.querySelector(".spawn-note")?.textContent).toBe("만들 봇을 골라 주세요.");
    await press(button("만들지 않기"));
    expect(onAnswer).toHaveBeenCalledWith([["C"]], [[]], [""], false, undefined, undefined, []);
  });

  it("has no checkbox for one bot, and no effort for an AI that takes none", async () => {
    await mount(card([spec("기록", { cli: "gemini", model: null, effort: null })]));
    expect(all("[role=checkbox]")).toHaveLength(0);
    expect(send().textContent).toBe("만들기");
    expect(document.querySelector(".spawn-effort")).toBeNull();
    await press(all(".spawn-open")[0]);
    expect(document.querySelector(".spawn-eff")).toBeNull();
  });

  it("shows the key only while the picked values start on it", async () => {
    await mount(card([spec("조사", { key: { model: "opus", effort: "high" } })]));
    expect(document.querySelector(".spawn-key")).not.toBeNull();
    await press(all(".spawn-open")[0]);
    await press(radio("haiku"));
    expect(document.querySelector(".spawn-key")).toBeNull();
  });

  it("after the answer shows one line per bot and opens only a made one", async () => {
    const opened = vi.fn();
    await mount(
      card(
        [
          spec("조사", { outcome: { kind: "made", id: "bot-1" } }),
          spec("정리", { outcome: { kind: "failed", why: "자리가 찼어요." } }),
          spec("기록", { outcome: { kind: "skipped" } }),
        ],
        { state: "answered" },
        ["A", "B"],
      ),
      opened,
    );
    const lines = all(".spawn-end");
    expect(lines).toHaveLength(3);
    expect(lines.map((l) => l.tagName)).toEqual(["BUTTON", "DIV", "DIV"]);
    expect(lines[1].textContent).toContain("자리가 찼어요.");
    expect(lines[2].textContent).toContain("고르지 않았어요.");
    expect(document.querySelector(".acct-title b")?.textContent).toBe("서브 봇 1개를 만들었어요.");
    await press(lines[0]);
    expect(opened).toHaveBeenCalledWith("bot-1");
  });

  it("says no one was made when the user refused", async () => {
    await mount(card([spec("조사")], { state: "answered" }, ["B"]));
    expect(document.querySelector(".acct-title b")?.textContent).toBe("서브 봇을 만들지 않았어요.");
    expect(all(".spawn-end")).toHaveLength(0);
  });
});
