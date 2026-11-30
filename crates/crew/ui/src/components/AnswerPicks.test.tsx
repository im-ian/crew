/**
 * @vitest-environment happy-dom
 */
import { act, useState, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AgentInfo, ChoiceField, ChoiceOption, Group } from "../types";
import { BotField, FolderField, OptionSearch, OrderField, readBots, writeBots } from "./AnswerPicks";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) => translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});
vi.mock("./Avatar", () => ({ Avatar: () => <span className="face" /> }));
const web = { on: false };
vi.mock("../web", () => ({ isWeb: () => web.on }));
const pickFolder = vi.fn(async (_p?: string) => "/Users/me/work/crew");
vi.mock("../api", () => ({ api: { pickFolder: (p?: string) => pickFolder(p) } }));
vi.mock("../answerFiles", () => ({ uploadAnswerFiles: vi.fn() }));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;
let last = "";
function mount(node: ReactNode) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(node));
}
afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  document.body.innerHTML = "";
  last = "";
  web.on = false;
});
const q = <T extends Element>(sel: string) => document.querySelector<T>(sel);
const all = <T extends Element>(sel: string) => [...document.querySelectorAll<T>(sel)];
function type(input: HTMLInputElement | null, value: string) {
  const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
  act(() => {
    set?.call(input, value);
    input?.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

const agents = [
  { id: "b-lead", name: "설계자", cwd: "/Users/me/work/crew" },
  { id: "b-dbg", name: "디버거", cwd: "/Users/me/work/crew" },
  { id: "b-ui", name: "디자이너", cwd: "/Users/me/work/site" },
] as AgentInfo[];
const groups = [{ id: "g1", name: "Crew", collapsed: false, items: ["b-lead", "b-dbg"], lead: "b-lead" }] as Group[];

describe("order", () => {
  function Harness({ field }: { field: ChoiceField }) {
    const [v, setV] = useState("");
    last = v;
    return <OrderField field={field} value={v} onChange={setV} />;
  }
  it("moves a row with its arrows and answers the items in order", () => {
    mount(<Harness field={{ id: "o", label: "순서", kind: "order", items: ["A", "B", "C"] }} />);
    act(() => q<HTMLButtonElement>('[aria-label="C 위로"]')?.click());
    expect(last).toBe("A\nC\nB");
    expect(all(".answer-order-text").map((x) => x.textContent)).toEqual(["A", "C", "B"]);
    expect(q<HTMLButtonElement>('[aria-label="A 위로"]')?.disabled).toBe(true);
  });
});

describe("bots", () => {
  function Harness({ field }: { field: ChoiceField }) {
    const [v, setV] = useState("");
    last = v;
    return <BotField field={field} value={v} agents={agents} groups={groups} onChange={setV} />;
  }
  it("picks bots and a group from the roster, answering id (name)", () => {
    mount(<Harness field={{ id: "b", label: "리뷰어", kind: "bot", many: true, groups: true }} />);
    act(() => q<HTMLInputElement>(".answer-pickbox input")?.focus());
    act(() => q<HTMLInputElement>(".answer-pickbox input")?.dispatchEvent(new FocusEvent("focusin", { bubbles: true })));
    act(() => all<HTMLButtonElement>(".mention-item").find((b) => b.textContent?.includes("설계자"))?.click());
    act(() => all<HTMLButtonElement>(".mention-item").find((b) => b.textContent?.includes("Crew"))?.click());
    expect(last).toBe("b-lead (설계자), group:g1 (Crew)");
    expect(q(".lead-mark")).not.toBeNull();
    type(q<HTMLInputElement>(".answer-pickbox input"), "디버");
    expect(all(".mention-item").map((b) => b.textContent)).toEqual(["디버거"]);
  });
  it("reads its own answer back", () => {
    const picks = readBots("b-lead (설계자), group:g1 (Crew)");
    expect(picks).toEqual([
      { id: "b-lead", name: "설계자", group: false },
      { id: "g1", name: "Crew", group: true },
    ]);
    expect(writeBots(picks)).toBe("b-lead (설계자), group:g1 (Crew)");
  });
});

describe("folder", () => {
  function Harness() {
    const [v, setV] = useState("");
    last = v;
    return <FolderField field={{ id: "p", label: "폴더", kind: "folder" }} value={v} agents={agents} onChange={setV} />;
  }
  it("opens Finder's folder window on a desktop", async () => {
    mount(<Harness />);
    await act(async () => q<HTMLButtonElement>(".answer-folder button")?.click());
    expect(pickFolder).toHaveBeenCalledWith("폴더");
    expect(last).toBe("/Users/me/work/crew");
  });
  it("offers the folders bots work in, or a typed path, on a phone", () => {
    web.on = true;
    mount(<Harness />);
    expect(all(".answer-recent b").map((b) => b.textContent)).toEqual(["crew", "site"]);
    act(() => all<HTMLButtonElement>(".answer-recent button")[1].click());
    expect(last).toBe("/Users/me/work/site");
    type(q<HTMLInputElement>(".answer-line"), "work/x");
    expect(q(".answer-say")?.textContent).toBe("/로 시작하는 절대 경로를 써 주세요.");
    expect(last).toBe("");
  });
});

describe("many options", () => {
  const options: ChoiceOption[] = ["강남구", "강동구", "강북구", "서초구", "서대문구", "송파구", "마포구"].map((l, i) => ({ id: String(i), label: l }));
  it("searches the list and toggles picks as chips", () => {
    const picked: string[] = [];
    mount(<OptionSearch options={options} selected={["3"]} multi label="지역" onToggle={(id) => picked.push(id)} />);
    expect(q<HTMLInputElement>(".answer-pickbox input")?.placeholder).toBe("7개 중에서 검색");
    type(q<HTMLInputElement>(".answer-pickbox input"), "서");
    expect(all(".mention-item .mention-name").map((x) => x.textContent)).toEqual(["서초구", "서대문구"]);
    act(() => all<HTMLButtonElement>(".mention-item")[1].click());
    expect(picked).toEqual(["4"]);
    expect(q(".answer-tag")?.textContent).toContain("서초구");
  });
});
