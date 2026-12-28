/**
 * @vitest-environment happy-dom
 */
import { act, createRef, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import { skillMark } from "../skillLine";
import type { AgentInfo, Skill } from "../types";
import { Composer, type ComposerHandle } from "./Composer";
import { MdBody } from "./MdBody";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

vi.mock("../api", async (load) => {
  const real = await load<typeof import("../api")>();
  const skills: Skill[] = [
    { name: "daily", body: "오늘 한 일을 세 줄로 정리해 줘\n막힌 것도 적어" },
    { name: "tidy", body: "/compact" },
  ];
  return { ...real, api: { ...real.api, listSkills: vi.fn(async () => skills) } };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

beforeEach(() => {
  vi.stubGlobal("requestAnimationFrame", (fn: FrameRequestCallback) => {
    fn(0);
    return 0;
  });
});

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
  vi.unstubAllGlobals();
});

const bots = [{ id: "a", name: "개발자", status: "idle", cmd: [], cwd: "", routines: [] } as unknown as AgentInfo];

function mount(node: ReactNode) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root!.render(node));
}

function composer(onSend = vi.fn(async () => true), onEdit = vi.fn(async () => "saved" as const)) {
  const handle = createRef<ComposerHandle>();
  mount(
    <Composer ref={handle} agents={bots} selected="a" selectedKind="agent" placeholder="메시지" onSend={onSend} onEdit={onEdit} />,
  );
  return { box: document.querySelector<HTMLElement>(".composer-input")!, handle, onSend, onEdit };
}

/** `text` typed after what the box holds, the caret at its end. */
async function type(box: HTMLElement, text: string) {
  await act(async () => {
    box.focus();
    const node = document.createTextNode(text);
    box.append(node);
    const range = document.createRange();
    range.setStart(node, text.length);
    range.collapse(true);
    const sel = window.getSelection()!;
    sel.removeAllRanges();
    sel.addRange(range);
    box.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

async function pick(box: HTMLElement) {
  await act(async () => {
    box.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
  });
}

async function submit() {
  await act(async () => {
    document.querySelector("form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
  });
}

async function click(el: Element | null | undefined) {
  await act(async () => {
    el!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
  });
}

const chips = (in_: ParentNode) => Array.from(in_.querySelectorAll<HTMLElement>(".skill-chip"));
const shown = () => document.querySelector(".skill-body")?.textContent;
const button = (label: string) =>
  Array.from(document.querySelectorAll(".skill-body-dialog button")).find((b) => b.textContent === label);

describe("a skill picked in the box", () => {
  it("is one `/name` chip, and the send says which were picked", async () => {
    const { box, onSend } = composer();
    await type(box, "먼저 /dai");
    await pick(box);
    expect(chips(box).map((c) => c.textContent)).toEqual(["/daily"]);
    expect(box.textContent).not.toContain("세 줄");
    await type(box, "그리고 /dai");
    await pick(box);
    await submit();
    expect(onSend).toHaveBeenCalledWith("먼저 /daily 그리고 /daily", false, [
      expect.objectContaining({ name: "daily", at: 3 }),
      expect.objectContaining({ name: "daily", at: 14 }),
    ]);
  });

  it("leaves a `/name` typed by hand as words", async () => {
    const { box, onSend } = composer();
    await type(box, "/daily 라고 쳤어");
    await submit();
    expect(onSend).toHaveBeenCalledWith("/daily 라고 쳤어", false);
  });

  it("shows its text when pressed, and can be put back as words", async () => {
    const { box, onSend } = composer();
    await type(box, "/dai");
    await pick(box);
    await click(chips(box)[0]);
    expect(shown()).toBe("오늘 한 일을 세 줄로 정리해 줘\n막힌 것도 적어");
    await click(button(translate("ko", "composer.pastedExpand")));
    expect(chips(box)).toEqual([]);
    expect(document.querySelector(".skill-body")).toBeNull();
    await submit();
    expect(onSend).toHaveBeenCalledWith("오늘 한 일을 세 줄로 정리해 줘\n막힌 것도 적어", false);
  });

  it("stays a chip when the send is refused", async () => {
    const { box } = composer(vi.fn(async () => false));
    await type(box, "/dai");
    await pick(box);
    await submit();
    expect(chips(box).map((c) => c.dataset.skill)).toEqual(["daily"]);
  });

  it("comes back as a chip, with the line's own text, to change a waiting line", async () => {
    const { box, handle, onEdit } = composer();
    await act(async () => {
      handle.current!.edit("m1", `고쳐 ${skillMark("daily")}`, [], [{ name: "daily", at: 3, body: "보낼 때의 본문" }]);
    });
    expect(chips(box).map((c) => c.textContent)).toEqual(["/daily"]);
    await submit();
    expect(onEdit).toHaveBeenCalledWith("m1", "고쳐 /daily", [{ name: "daily", at: 3, body: "보낼 때의 본문" }]);
  });
});

describe("a sent line", () => {
  const skills = [{ name: "daily", at: 0, body: "보낸 때의 본문" }];

  it("draws the pick as a chip that opens the text it was sent with", async () => {
    mount(<MdBody text={`${skillMark("daily")} 부탁해, /daily 는 글`} agents={bots} skills={skills} />);
    expect(chips(host!).map((c) => c.textContent)).toEqual(["/daily"]);
    expect(host!.textContent).toContain("/daily 는 글");
    await click(chips(host!)[0]);
    expect(shown()).toBe("보낸 때의 본문");
    expect(button(translate("ko", "composer.pastedExpand"))).toBeUndefined();
  });

  it("reads as `/name` inside code", () => {
    const mark = skillMark("daily");
    mount(<MdBody text={`\`${mark}\`\n\n\`\`\`\n${mark}\n\`\`\``} agents={[]} skills={skills} />);
    expect(chips(host!)).toEqual([]);
    expect(host!.textContent).toMatch(/\/daily[\s\S]*\/daily/);
    expect(host!.textContent).not.toMatch(/[\uFDD0\uFDD1]/);
  });
});
