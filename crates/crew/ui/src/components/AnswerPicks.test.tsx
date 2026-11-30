/**
 * @vitest-environment happy-dom
 */
import { act, useState, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { AgentInfo, ChoiceField, ChoiceOption, Group } from "../types";
import { BotField, FolderField, OptionPick, OrderField, readBots, writeBots } from "./AnswerPicks";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) => translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});
vi.mock("./Avatar", () => ({ Avatar: () => <span className="face" /> }));
const groupsHere: Group[] = [{ id: "g1", name: "Crew", collapsed: false, items: ["agent:b-lead", "agent:b-dbg"], lead: "b-lead" }];
vi.mock("../BotLabelContext", () => ({
  useBotLabel: () => (a: { name?: string; id: string }) => a.name || a.id,
  useLabelGroups: () => groupsHere,
}));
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
const key = (el: Element | null, k: string) =>
  act(() => {
    el?.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true }));
  });
function type(input: HTMLInputElement | null, value: string) {
  const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
  act(() => {
    set?.call(input, value);
    input?.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

const agents = [
  { id: "b-lead", name: "설계자" },
  { id: "b-dbg", name: "디버거" },
  { id: "b-ui", name: "디자이너" },
] as AgentInfo[];

describe("order", () => {
  function Harness({ field }: { field: ChoiceField }) {
    const [v, setV] = useState("");
    last = v;
    return <OrderField field={field} value={v} onChange={setV} />;
  }
  const field: ChoiceField = { id: "o", label: "순서", kind: "order", items: ["A", "B", "C"] };
  it("puts the grip last in each row", () => {
    mount(<Harness field={field} />);
    const row = q(".answer-order-row");
    expect(row?.lastElementChild?.className).toBe("answer-order-grip");
    expect([...(row?.children || [])].map((c) => c.className)).toEqual(["answer-order-n", "answer-order-text", "answer-order-move", "answer-order-grip"]);
  });
  it("moves a row with its arrows and with the grip's arrow keys, answering the items in order", () => {
    mount(<Harness field={field} />);
    act(() => q<HTMLButtonElement>('[aria-label="C 위로"]')?.click());
    expect(last).toBe("A\nC\nB");
    key(all(".answer-order-grip")[0], "ArrowDown");
    expect(last).toBe("C\nA\nB");
    expect(all(".answer-order-text").map((x) => x.textContent)).toEqual(["C", "A", "B"]);
    expect(q<HTMLButtonElement>('[aria-label="C 위로"]')?.disabled).toBe(true);
  });
});

describe("bots", () => {
  function Harness({ field }: { field: ChoiceField }) {
    const [v, setV] = useState("");
    last = v;
    return <BotField field={field} value={v} agents={agents} groups={groupsHere} onChange={setV} />;
  }
  it("picks from the composer's mention list and shows mention chips", () => {
    mount(<Harness field={{ id: "b", label: "리뷰어", kind: "bot", many: true, groups: true }} />);
    act(() => q<HTMLInputElement>(".answer-pickbox input")?.dispatchEvent(new FocusEvent("focusin", { bubbles: true })));
    expect(q(".mention-menu.answer-menu")).not.toBeNull();
    expect(q(".lead-mark")).not.toBeNull();
    const row = all<HTMLButtonElement>(".mention-item").find((b) => b.textContent?.includes("설계자"));
    act(() => row?.dispatchEvent(new MouseEvent("mousedown", { bubbles: true })));
    expect(last).toBe("b-lead (설계자)");
    expect(q(".mention-chip")?.textContent).toContain("설계자");
    // The picked bot leaves the list; Enter picks the first of the rest.
    const input = q<HTMLInputElement>(".answer-pickbox input");
    type(input, "Cre");
    key(input, "Enter");
    expect(last).toBe("b-lead (설계자), group:g1 (Crew)");
    key(input, "Backspace");
    expect(last).toBe("b-lead (설계자)");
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
    return <FolderField field={{ id: "p", label: "작업 폴더", kind: "folder" }} id="p" value={v} onChange={setV} />;
  }
  it("is the group folder's FolderPick, opening Finder with the field's label", async () => {
    mount(<Harness />);
    expect(q(".path-pick")).not.toBeNull();
    await act(async () => all<HTMLButtonElement>(".path-pick button").find((b) => b.textContent === "폴더 선택")?.click());
    expect(pickFolder).toHaveBeenCalledWith("작업 폴더");
    expect(last).toBe("/Users/me/work/crew");
  });
  it("takes a typed path on a phone", () => {
    web.on = true;
    mount(<Harness />);
    type(q<HTMLInputElement>(".path-pick input"), "/Users/me/site");
    expect(last).toBe("/Users/me/site");
  });
});

describe("many options", () => {
  const options: ChoiceOption[] = ["강남구", "강동구", "강북구", "서초구", "서대문구", "송파구", "마포구"].map((l, i) => ({ id: String(i), label: l }));
  it("opens the app's select sheet with a search, several checked, and stays open", () => {
    const picked: string[] = [];
    mount(<OptionPick options={options} selected={["3"]} multi label="지역" onToggle={(id: string) => picked.push(id)} />);
    expect(q(".answer-trigger-value")?.textContent).toBe("서초구");
    act(() => q<HTMLButtonElement>(".select-trigger")?.click());
    expect(q(".select-sheet")).not.toBeNull();
    type(q<HTMLInputElement>(".select-search"), "서");
    expect(all(".select-row-label").map((x) => x.textContent)).toEqual(["서초구", "서대문구"]);
    act(() => all<HTMLButtonElement>(".select-row")[1].click());
    expect(picked).toEqual(["4"]);
    expect(q(".select-sheet")).not.toBeNull();
  });
});
