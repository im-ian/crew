/**
 * @vitest-environment happy-dom
 */
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { FILE_DROP } from "../answerFiles";
import { translate } from "../i18n";
import type { ChoiceCard as ChoiceCardData } from "../types";
import { AnswerEnterContext } from "../answerEnter";
import { ChoiceCard } from "./ChatThread";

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
let fileClick: ReturnType<typeof vi.spyOn> | undefined;

function mount(node: ReactNode) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(node));
}

afterEach(() => {
  fileClick?.mockRestore();
  fileClick = undefined;
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
});

function pending(questions: ChoiceCardData["questions"]): ChoiceCardData {
  return { id: "ask-1", state: "pending", questions };
}

/** Counts clicks on the hidden file input, which is what opens the picker. */
function watchFileInput() {
  fileClick = vi.spyOn(HTMLInputElement.prototype, "click").mockImplementation(() => {});
  return fileClick;
}

function click(selector: string) {
  act(() => {
    host!.querySelector<HTMLElement>(selector)!.click();
  });
}

/** Opens the head's ⋯ menu and presses the item with these words. */
function menu(words: string) {
  click(".choice-more");
  const row = [...document.querySelectorAll<HTMLElement>(".snooze-row")].find((el) => el.textContent === words)!;
  act(() => row.click());
}

describe("closing a question card", () => {
  const two = [{ question: "어느 쪽?", options: [{ id: "A", label: "첫째" }, { id: "B", label: "둘째" }] }];
  const box = () => document.querySelector<HTMLTextAreaElement>(".close-card-note");
  const press = (key: string, more: KeyboardEventInit = {}) =>
    act(() => {
      box()!.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...more }));
    });
  const write = (value: string) => {
    const set = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!;
    act(() => {
      set.call(box(), value);
      box()!.dispatchEvent(new Event("input", { bubbles: true }));
    });
  };
  const open = (id: string) => {
    const onAnswer = vi.fn();
    mount(<ChoiceCard card={{ ...pending(two), id }} agents={[]} asker={null} onAnswer={onAnswer} />);
    click(".choice-x");
    return onAnswer;
  };

  it("asks first, with the focus in an empty box, and Escape sends nothing", () => {
    const onAnswer = open("close-1");
    expect(document.activeElement).toBe(box());
    expect(onAnswer).not.toHaveBeenCalled();
    press("Escape");
    expect(box()).toBeNull();
    expect(onAnswer).not.toHaveBeenCalled();
  });

  it("closes with the words on ⌘Enter, once, and a key typed there picks nothing", () => {
    const onAnswer = open("close-2");
    write("  그냥 되돌려 줘  ");
    press("1");
    expect(host!.querySelector(".is-picked, [aria-pressed='true'], [aria-checked='true']")).toBeNull();
    press("Enter");
    expect(onAnswer).not.toHaveBeenCalled();
    press("Enter", { metaKey: true });
    expect(box()).toBeNull();
    expect(onAnswer).toHaveBeenCalledTimes(1);
    expect(onAnswer.mock.calls[0][3]).toBe(true);
    expect(onAnswer.mock.calls[0][5]).toBe("그냥 되돌려 줘");
  });

  it("shows one faint line under the title saying what the box is for", () => {
    open("close-0");
    const dialog = box()!.closest(".dialog")!;
    expect(dialog.querySelector("h3")?.textContent).toBe("카드 닫기");
    const sub = dialog.querySelector("p.close-card-sub");
    expect(sub?.textContent).toBe("카드를 닫는 이유를 설명할 수 있어요.");
    expect(sub?.previousElementSibling?.classList.contains("dialog-head")).toBe(true);
    expect(box()!.previousElementSibling).toBe(sub);
  });

  it("closes with no words when left empty", () => {
    const onAnswer = open("close-3");
    act(() => document.querySelector<HTMLButtonElement>(".close-card-actions .primary")!.click());
    expect(onAnswer.mock.calls[0][3]).toBe(true);
    expect(onAnswer.mock.calls[0][5]).toBe("");
  });

  it("opens again with the words when the close does not go", async () => {
    const onAnswer = vi.fn(async () => {
      throw new Error("no daemon");
    });
    mount(<ChoiceCard card={{ ...pending(two), id: "close-4" }} agents={[]} asker={null} onAnswer={onAnswer} />);
    click(".choice-x");
    write("남길 말");
    await act(async () => document.querySelector<HTMLButtonElement>(".close-card-actions .primary")!.click());
    expect(box()?.value).toBe("남길 말");
  });

  it("opens the close dialog from a stacked card, on the question and on the summary", () => {
    const onAnswer = vi.fn();
    mount(
      <ChoiceCard
        card={{
          ...pending([
            { question: "어느 쪽?", options: [{ id: "a", label: "왼쪽" }] },
            { question: "언제?", options: [{ id: "t", label: "오늘" }] },
          ]),
          id: "close-stack",
        }}
        agents={[]}
        asker={null}
        onAnswer={onAnswer}
      />,
    );
    const frontX = () => host!.querySelector<HTMLButtonElement>(".choice-q:not(.is-away) .choice-x")!;
    act(() => frontX().click());
    expect(box()).not.toBeNull();
    expect(box()!.closest(".dialog")!.querySelector("h3")?.textContent).toBe("카드 닫기");
    expect(onAnswer).not.toHaveBeenCalled();
    act(() => document.querySelector<HTMLButtonElement>(".close-card-actions .ghost")!.click());
    expect(box()).toBeNull();
    click(".choice-step.is-next");
    click(".choice-step.is-next");
    expect(host!.querySelector(".choice-q:not(.is-away) .choice-title")?.textContent).toBe("이렇게 보낼게요.");
    act(() => frontX().click());
    expect(box()).not.toBeNull();
    expect(onAnswer).not.toHaveBeenCalled();
  });
});

describe("a question card's file attach", () => {
  it("opens the picker from the + on 직접 입력, not from the row", () => {
    const spy = watchFileInput();
    mount(
      <ChoiceCard
        card={pending([{ question: "어느 쪽?", options: [{ id: "A", label: "첫째" }] }])}
        agents={[]}
        asker={null}
        onAnswer={() => {}}
      />,
    );
    const row = host!.querySelector(".choice-direct")!;
    expect(row.tagName).toBe("DIV");
    expect(row.querySelector(".choice-other-input")?.getAttribute("data-placeholder")).toBe("직접 입력");
    click(".choice-other-input");
    click(".choice-direct");
    expect(document.activeElement).toBe(row.querySelector(".choice-other-input"));
    expect(spy).not.toHaveBeenCalled();
    click(".choice-direct .choice-attach");
    expect(spy).toHaveBeenCalledTimes(1);
  });

  it("sends a one-question card with a text box by 보내기, on the right like any card", () => {
    mount(
      <ChoiceCard
        card={pending([{ question: "메모", options: [], fields: [{ id: "note", label: "메모" }] }])}
        agents={[]}
        asker={null}
        onAnswer={() => {}}
      />,
    );
    expect(host!.querySelector(".choice-submit")!.textContent).toContain("보내기");
    expect(host!.querySelector(".choice-foot.is-form")).toBeNull();
  });

  it("opens the picker from the + on a typed field, not from the field", () => {
    const spy = watchFileInput();
    mount(
      <ChoiceCard
        card={pending([{ question: "메모", options: [], fields: [{ id: "note", label: "메모" }] }])}
        agents={[]}
        asker={null}
        onAnswer={() => {}}
      />,
    );
    click(".choice-field-label");
    click(".choice-field .mention-field");
    expect(spy).not.toHaveBeenCalled();
    click(".choice-field .choice-attach");
    expect(spy).toHaveBeenCalledTimes(1);
  });
});

describe("a question card its bot took back", () => {
  const closedByBot = (reason: string): ChoiceCardData => ({
    id: "ask-1",
    state: "closed",
    closed_by_bot: { reason },
    questions: [{ question: "어느 쪽?", options: [{ id: "A", label: "첫째" }] }],
  });

  const line = () => host!.querySelector(".choice-closed-line")?.textContent;

  it("is closed, takes no answer, and says the bot closed it and why", () => {
    const onAnswer = vi.fn();
    mount(<ChoiceCard card={closedByBot("구현이 답을 줘서 해결됨")} agents={[]} asker={null} onAnswer={onAnswer} />);
    const card = host!.querySelector(".choice-card")!;
    expect(card.classList.contains("is-closed")).toBe(true);
    expect(line()).toBe("봇이 닫았어요. 구현이 답을 줘서 해결됨");
    // Nothing to submit, nothing to close, no free-text row.
    expect(host!.querySelector(".choice-submit")).toBeNull();
    expect(host!.querySelector(".choice-close")).toBeNull();
    expect(host!.querySelector(".choice-other-input")).toBeNull();
    expect(onAnswer).not.toHaveBeenCalled();
  });

  it("says only that the bot closed it when it gave no reason", () => {
    mount(<ChoiceCard card={closedByBot("")} agents={[]} asker={null} onAnswer={() => {}} />);
    expect(line()).toBe("봇이 닫았어요.");
  });

  it("says the user closed it, with the words they left", () => {
    const card: ChoiceCardData = { ...closedByBot(""), closed_by_bot: undefined, closed_by_user: true, close_note: "작업 무시" };
    mount(<ChoiceCard card={card} agents={[]} asker={null} onAnswer={() => {}} />);
    expect(line()).toBe("카드를 닫았어요. 작업 무시");
    expect(host!.querySelector(".choice-closed-said")?.textContent).toBe("작업 무시");
  });

  it("says only that the user closed it when they left no words", () => {
    const card: ChoiceCardData = { ...closedByBot(""), closed_by_bot: undefined, closed_by_user: true };
    mount(<ChoiceCard card={card} agents={[]} asker={null} onAnswer={() => {}} />);
    expect(line()).toBe("카드를 닫았어요.");
  });

  it("says the card was closed when neither the user nor the bot closed it", () => {
    const card: ChoiceCardData = { ...closedByBot(""), closed_by_bot: undefined };
    mount(<ChoiceCard card={card} agents={[]} asker={null} onAnswer={() => {}} />);
    expect(line()).toBe("카드가 닫혔어요.");
  });

  const two: ChoiceCardData["questions"] = [
    { question: "어느 쪽?", options: [{ id: "A", label: "첫째" }] },
    { question: "같이 할까요?", options: [{ id: "Y", label: "네" }] },
  ];

  it("says it was closed once, on the card's last line, not in its heads", () => {
    for (const title of ["사이드 채팅 · 정하기", undefined]) {
      const card: ChoiceCardData = { id: "ask-t", state: "closed", closed_by_user: true, title, questions: two };
      mount(<ChoiceCard card={card} agents={[]} asker={null} onAnswer={() => {}} />);
      const lines = host!.querySelectorAll(".choice-closed-line");
      expect(lines).toHaveLength(1);
      expect(host!.querySelector(".choice-card")!.lastElementChild?.querySelector(".choice-closed-line")).toBe(lines[0]);
      expect(lines[0].closest(".choice-q, .choice-card-head")).toBeNull();
      act(() => root?.unmount());
      host?.remove();
      root = undefined;
      host = undefined;
    }
  });

  it("dims every closed card's questions and options, not only one its bot closed", () => {
    const css = readFileSync(resolve(__dirname, "../styles.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
    const rule = /([^{}]+)\{([^}]*)\}/g;
    const dimmed = new Set<string>();
    for (const [, sel, body] of css.matchAll(rule)) {
      if (!/opacity:\s*0\.\d+/.test(body)) continue;
      for (const one of sel.split(",")) dimmed.add(one.trim());
    }
    for (const part of ["choice-title", "choice-list", "choice-fields", "choice-hint"]) {
      expect(dimmed.has(`.choice-card.is-closed .${part}`)).toBe(true);
    }
    // The card's own name and the line saying who closed it stay readable.
    expect([...dimmed].some((sel) => /is-closed.*(choice-card-head|choice-closed-line)/.test(sel))).toBe(false);
    expect([...dimmed].some((sel) => sel.startsWith(".choice-card.is-closed:has"))).toBe(false);
  });
});

describe("question card keys", () => {
  // Each test its own card id: an open card keeps a draft under its id.
  let n = 0;
  const own = (c: ChoiceCardData): ChoiceCardData => ({ ...c, id: `keys-${++n}` });
  const two0 = pending([
    { question: "어느 방식?", options: [{ id: "a", label: "다듬기" }, { id: "b", label: "새로 짜기" }, { id: "c", label: "그대로" }] },
    { question: "언제?", options: [{ id: "t", label: "오늘 오후" }, { id: "m", label: "내일 아침" }] },
  ]);
  const two = () => own(two0);
  function press(code: string, key: string, at?: Element | null, shiftKey = false) {
    const target = at ?? host!.querySelector(".choice-card")!;
    act(() => {
      target.dispatchEvent(new KeyboardEvent("keydown", { code, key, shiftKey, bubbles: true, cancelable: true }));
    });
  }
  const front = () => host!.querySelector(".choice-q:not(.is-away)")!;
  const on = () => [...front().querySelectorAll(".choice-option.is-on .choice-label")].map((el) => el.textContent);

  it("picks by letter or number, goes on with Enter, and sends from the summary", () => {
    const onAnswer = vi.fn();
    mount(<ChoiceCard card={two()} agents={[]} asker={null} onAnswer={onAnswer} />);
    // A single pick goes on to the next question by itself.
    press("KeyB", "ㅠ");
    expect(front().querySelector(".choice-title")?.textContent).toBe("언제?");
    press("Tab", "Tab", null, true);
    expect(on()).toEqual(["새로 짜기"]);
    press("Digit3", "3");
    expect(front().querySelector(".choice-title")?.textContent).toBe("언제?");
    press("KeyA", "a");
    expect(front().querySelector(".choice-summary")).not.toBeNull();
    press("Tab", "Tab", null, true);
    expect(on()).toEqual(["오늘 오후"]);
    press("Tab", "Tab");
    press("Enter", "Enter");
    expect(onAnswer).toHaveBeenCalledTimes(1);
    expect(onAnswer.mock.calls[0][0]).toEqual([["c"], ["t"]]);
  });

  it("leaves keys alone inside a text box, and Esc there returns to the card", () => {
    mount(<ChoiceCard card={two()} agents={[]} asker={null} onAnswer={vi.fn()} />);
    const box = front().querySelector<HTMLElement>(".choice-other-input")!;
    press("KeyB", "b", box);
    expect(on()).toEqual([]);
    press("Escape", "Escape", box);
    expect(document.activeElement).toBe(host!.querySelector(".choice-card"));
  });

  it("shows a multi pick's labels whole, with a check box in the badge's place", () => {
    mount(<ChoiceCard card={own(pending([{ question: "배포?", multi: true, options: [{ id: "y", label: "네" }, { id: "n", label: "아니요" }] }]))} agents={[]} asker={null} onAnswer={vi.fn()} />);
    press("Digit2", "2");
    expect(host!.querySelectorAll(".choice-badge").length).toBe(0);
    expect([...host!.querySelectorAll(".choice-option.is-on")].map((el) => el.querySelector(".choice-label")?.textContent)).toEqual(["아니요"]);
    expect(host!.querySelectorAll(".choice-option.is-on .choice-box svg").length).toBe(1);
  });

  it("goes to the typed answer with a slash", () => {
    mount(<ChoiceCard card={two()} agents={[]} asker={null} onAnswer={vi.fn()} />);
    press("Slash", "/");
    expect(document.activeElement?.classList.contains("choice-other-input")).toBe(true);
  });

  // The sheet, its big picture and the pickers are drawn on the page's body,
  // but React hands their keys on to the card that opened them.
  describe("with a window of its own open", () => {
    const many = () =>
      own(
        pending([
          {
            question: "어떤 모양을 넣을까요?",
            multi: true,
            options: Array.from({ length: 8 }, (_, i) => ({ id: `o${i}`, label: `모양 ${i}` })),
            images: [{ path: "/h/1.png", w: 600, h: 800 }],
          },
          { question: "언제?", options: [{ id: "t", label: "오늘" }, { id: "m", label: "내일" }] },
        ]),
      );
    const page = (sel: string) => document.querySelector<HTMLElement>(sel);
    const title = () => front().querySelector(".choice-title")?.textContent;
    const picked = () => front().querySelectorAll(".answer-chip").length;
    /** The key at `at`, and whether the browser still gets to act on it. */
    function key(at: Element, code: string, k: string) {
      const e = new KeyboardEvent("keydown", { code, key: k, bubbles: true, cancelable: true });
      act(() => {
        at.dispatchEvent(e);
      });
      return !e.defaultPrevented;
    }
    function openSheet(card = many()) {
      mount(<ChoiceCard card={card} agents={[]} asker={null} onAnswer={vi.fn()} />);
      click(".choice-q:not(.is-away) .select-trigger");
      expect(page(".select-sheet")).not.toBeNull();
    }

    it("leaves letters, numbers and / to the choice sheet", () => {
      openSheet();
      for (const sel of [".select-row", ".select-lede .choice-all", ".select-foot .primary"]) {
        const at = page(sel)!;
        act(() => at.focus());
        for (const [code, k] of [["Digit2", "2"], ["KeyB", "b"], ["Slash", "/"]]) {
          expect([sel, k, key(at, code, k)]).toEqual([sel, k, true]);
          expect(document.activeElement).toBe(at);
          expect([title(), picked()]).toEqual(["어떤 모양을 넣을까요?", 0]);
        }
      }
      expect(page(".select-sheet")).not.toBeNull();
    });

    it.each([1, 2])("leaves them to a picture opened big from the sheet, on a card of %i", (count) => {
      const card = many();
      openSheet({ ...card, questions: card.questions.slice(0, count) });
      act(() => page(".sheet-pictures button.choice-media")!.click());
      const close = page(".img-preview button")!;
      act(() => close.focus());
      for (const [code, k] of [["Digit2", "2"], ["KeyB", "b"], ["Slash", "/"], ["Tab", "Tab"]]) {
        key(close, code, k);
        expect([title(), picked()]).toEqual(["어떤 모양을 넣을까요?", 0]);
      }
    });

    it("leaves them to a picture opened big from a card of one question", () => {
      const onAnswer = vi.fn();
      const q = { question: "어느 쪽?", multi: true, options: [{ id: "a", label: "왼쪽" }, { id: "b", label: "오른쪽" }], images: [{ path: "/h/1.png" }] };
      mount(<ChoiceCard card={own(pending([q]))} agents={[]} asker={null} onAnswer={onAnswer} />);
      click("button.choice-media");
      const close = page(".img-preview button")!;
      key(close, "Digit2", "2");
      expect(host!.querySelectorAll(".choice-option.is-on")).toHaveLength(0);
    });

    it("leaves them to a day picker", () => {
      const q = {
        question: "언제 배포할까요?",
        options: [{ id: "a", label: "정한 날" }, { id: "b", label: "나중에" }],
        multi: true,
        fields: [{ id: "d", label: "날짜", kind: "date" as const, value: "" }],
      };
      mount(<ChoiceCard card={own(pending([q, two0.questions[1]]))} agents={[]} asker={null} onAnswer={vi.fn()} />);
      click(".choice-q:not(.is-away) .answer-trigger");
      const day = page(".picker-layer button:not(:disabled)")!;
      act(() => day.focus());
      for (const [code, k] of [["Digit2", "2"], ["KeyB", "b"], ["Slash", "/"]]) {
        expect([k, key(day, code, k)]).toEqual([k, true]);
        expect(document.activeElement).toBe(day);
        expect(title()).toMatch(/^언제 배포할까요\?/);
        expect(on()).toEqual([]);
      }
      key(day, "Tab", "Tab");
      expect(title()).toMatch(/^언제 배포할까요\?/);
      expect(page(".picker-layer")!.contains(document.activeElement)).toBe(true);
    });

    it("walks the sheet with Tab to its done button and round, and back with Shift", () => {
      openSheet();
      const rows = [...document.querySelectorAll<HTMLElement>(".select-row")];
      const done = page(".select-foot .primary")!;
      act(() => rows[6].focus());
      const tab = (shiftKey = false) => {
        press("Tab", "Tab", document.activeElement, shiftKey);
        return document.activeElement;
      };
      expect(tab()).toBe(rows[7]);
      // 모두 지우기 is off with nothing picked, and is passed over.
      expect(tab()).toBe(done);
      expect(page(".select-sheet")!.contains(tab())).toBe(true);
      expect(tab(true)).toBe(done);
      expect(tab(true)).toBe(rows[7]);
      expect([title(), picked()]).toEqual(["어떤 모양을 넣을까요?", 0]);
    });

    // A click on a button in the Mac app leaves the focus on the card itself.
    it("keeps the card still when the focus stayed on it, and Tab goes into the sheet", () => {
      openSheet();
      const card = host!.querySelector<HTMLElement>(".choice-card")!;
      act(() => card.focus());
      for (const [code, k] of [["Digit2", "2"], ["KeyB", "b"], ["Slash", "/"]]) {
        key(card, code, k);
        expect([title(), picked()]).toEqual(["어떤 모양을 넣을까요?", 0]);
        expect(document.activeElement).toBe(card);
      }
      key(card, "Tab", "Tab");
      expect(title()).toBe("어떤 모양을 넣을까요?");
      expect(page(".select-sheet")!.contains(document.activeElement)).toBe(true);
    });

    // And a click on a row there leaves it on the page.
    it("goes into the sheet with Tab from the page itself, and only while it is open", () => {
      openSheet();
      act(() => (document.activeElement as HTMLElement | null)?.blur());
      expect(key(document.body, "Tab", "Tab")).toBe(false);
      expect(page(".select-sheet")!.contains(document.activeElement)).toBe(true);
      act(() => page(".select-foot .primary")!.click());
      expect(key(document.body, "Tab", "Tab")).toBe(true);
    });

    it("gives the keys back to the card once the sheet shuts", () => {
      openSheet();
      act(() => page(".select-foot .primary")!.click());
      expect(page(".select-sheet")).toBeNull();
      press("Digit2", "2");
      expect(picked()).toBe(1);
      press("Tab", "Tab");
      expect(title()).toBe("언제?");
    });

    it("does not turn the card for a sideways swipe over the sheet", () => {
      openSheet();
      act(() => {
        page(".select-list")!.dispatchEvent(new WheelEvent("wheel", { deltaX: 400, bubbles: true, cancelable: true }));
      });
      expect(title()).toBe("어떤 모양을 넣을까요?");
    });

    describe("and a file", () => {
      const file = (name = "보고서.txt") => new File(["x"], name, { type: "text/plain" });
      const chips = () => [...host!.querySelectorAll(".choice-file-chip .attach-name")].map((el) => el.textContent);
      const uploads = () =>
        vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === "save_upload").map(([, args]) => (args as { name: string }).name);
      beforeEach(() => {
        vi.mocked(invoke).mockClear();
        vi.mocked(invoke).mockImplementation(async (cmd) => (cmd === "save_upload" ? "/h/uploads/a.txt" : null));
      });
      afterEach(() => {
        vi.mocked(invoke).mockImplementation(async () => null);
      });
      /** A paste or a drag's step at `at`. An upload it starts is still under way. */
      async function carry(at: Element, type: "paste" | "dragover" | "drop", files = [file()]) {
        const e = new Event(type, { bubbles: true, cancelable: true });
        const data = { files, types: files.length ? ["Files"] : ["text/plain"], getData: () => "모양", dropEffect: "copy" };
        Object.defineProperty(e, type === "paste" ? "clipboardData" : "dataTransfer", { value: data });
        await act(async () => {
          at.dispatchEvent(e);
        });
        return { taken: e.defaultPrevented, effect: data.dropEffect };
      }
      /** The card's files, once the uploads that bring them are done. */
      const attached = (names: string[]) =>
        vi.waitFor(
          async () => {
            await act(async () => {
              await new Promise((done) => setTimeout(done, 0));
            });
            expect(chips()).toEqual(names);
          },
          { timeout: 4000, interval: 10 },
        );
      /**
       * Nothing before this was attached. No chip yet proves nothing, as an
       * upload may still be under way. So a file the card does take goes in
       * last: once it shows, an earlier one would show too.
       */
      async function onlyTakes(at: Element) {
        expect((await carry(at, "paste", [file("확인용.txt")])).taken).toBe(true);
        await attached(["확인용.txt"]);
        expect(uploads()).toEqual(["확인용.txt"]);
      }
      const shutSheet = () => act(() => page(".select-foot .primary")!.click());
      /** A file dropped from Finder on the Mac app, as the composer hands it over. */
      const fromFinder = (at: Element) =>
        act(() => {
          at.dispatchEvent(new CustomEvent(FILE_DROP, { detail: ["/h/a.txt"], bubbles: true }));
        });
      const dayCard = () =>
        own(pending([{ question: "언제?", options: [], fields: [{ id: "d", label: "날짜", kind: "date" as const, value: "" }] }]));

      it("does not attach what is pasted in the sheet, and leaves its words to the search", async () => {
        openSheet();
        const search = page(".select-search")!;
        expect((await carry(search, "paste")).taken).toBe(false);
        expect((await carry(search, "paste", [])).taken).toBe(false);
        shutSheet();
        await onlyTakes(front());
      });

      it("does not attach what is dropped on the sheet, and does not let the browser open it", async () => {
        openSheet();
        for (const sel of [".select-search", ".select-row", ".modal"]) {
          // Refused while it is dragged there, and caught should it land.
          expect([sel, await carry(page(sel)!, "dragover")]).toEqual([sel, { taken: true, effect: "none" }]);
          expect([sel, (await carry(page(sel)!, "drop")).taken]).toEqual([sel, true]);
        }
        // A drag of words is not a file's.
        expect((await carry(page(".select-search")!, "dragover", [])).taken).toBe(false);
        expect((await carry(page(".select-search")!, "drop", [])).taken).toBe(false);
        shutSheet();
        await onlyTakes(front());
      });

      it("does not attach to the card itself while its day picker is open", async () => {
        mount(<ChoiceCard card={dayCard()} agents={[]} asker={null} onAnswer={vi.fn()} />);
        click(".answer-trigger");
        const q = host!.querySelector(".choice-q")!;
        for (const at of [page(".picker-layer")!, q]) {
          await carry(at, "paste");
          expect(await carry(at, "dragover")).toEqual({ taken: true, effect: "none" });
          expect((await carry(at, "drop")).taken).toBe(true);
        }
        fromFinder(q);
        click(".answer-trigger");
        expect(page(".picker-layer")).toBeNull();
        await onlyTakes(q);
      });

      it("attaches as before with nothing open, and again once the sheet shuts", async () => {
        openSheet();
        shutSheet();
        const q = front();
        expect((await carry(q, "paste")).taken).toBe(true);
        await attached(["보고서.txt"]);
        expect(await carry(q, "dragover")).toEqual({ taken: true, effect: "copy" });
        expect((await carry(q, "drop")).taken).toBe(true);
        await attached(["보고서.txt", "보고서.txt"]);
        fromFinder(q);
        expect(chips()).toEqual(["보고서.txt", "보고서.txt", "a.txt"]);
        expect((await carry(q, "paste", [])).taken).toBe(false);
      });
    });

    it("keeps its key hints while the sheet's search has the focus", () => {
      openSheet();
      act(() => page(".select-search")!.focus());
      expect(host!.querySelector(".choice-card")!.classList.contains("is-typing")).toBe(false);
    });
  });
});

describe("a typed answer beside the options", () => {
  let n = 0;
  const own = (multi = false): ChoiceCardData =>
    pending([{ question: "어느 쪽?", multi, options: [{ id: "a", label: "다듬기" }, { id: "b", label: "새로 짜기" }] }]);
  const withId = (c: ChoiceCardData) => ({ ...c, id: `typed-${++n}` });
  const typed = () => host!.querySelector<HTMLElement>(".choice-other-input")!;
  function type(text: string) {
    act(() => {
      const box = typed();
      box.focus();
      box.textContent = text;
      box.dispatchEvent(new InputEvent("input", { bubbles: true }));
    });
  }
  const options = () => [...host!.querySelectorAll<HTMLElement>(".choice-option:not(.choice-other)")];

  it("is not sent when an option is picked on a single question, which goes at once", () => {
    const onAnswer = vi.fn();
    mount(<ChoiceCard card={withId(own())} agents={[]} asker={null} onAnswer={onAnswer} />);
    type("셋 다 아님");
    // An option goes at once, and the typed words stay home.
    act(() => options()[1].click());
    expect(onAnswer).toHaveBeenCalledTimes(1);
    expect(onAnswer.mock.calls[0][0]).toEqual([["b"]]);
    expect(onAnswer.mock.calls[0][2]).toEqual([""]);
  });

  it("is the answer once typed, and its arrow sends it", () => {
    const onAnswer = vi.fn();
    mount(<ChoiceCard card={withId(own())} agents={[]} asker={null} onAnswer={onAnswer} />);
    type("셋 다 아님");
    expect(host!.querySelector(".choice-direct")?.classList.contains("is-on")).toBe(true);
    expect(options().some((o) => o.classList.contains("is-on"))).toBe(false);
    click(".choice-direct-send");
    expect(onAnswer.mock.calls[0][0]).toEqual([[]]);
    expect(onAnswer.mock.calls[0][2]).toEqual(["셋 다 아님"]);
  });

  it("stays chosen beside the options on a multi question", () => {
    const onAnswer = vi.fn();
    mount(<ChoiceCard card={withId(own(true))} agents={[]} asker={null} onAnswer={onAnswer} />);
    type("하나 더");
    act(() => options()[0].click());
    expect(host!.querySelector(".choice-direct")?.classList.contains("is-on")).toBe(true);
    click(".choice-submit");
    expect(onAnswer.mock.calls[0][0]).toEqual([["a"]]);
    expect(onAnswer.mock.calls[0][2]).toEqual(["하나 더"]);
  });

  it("survives the card being drawn again", async () => {
    const card = withId(own());
    mount(<ChoiceCard card={card} agents={[]} asker={null} onAnswer={vi.fn()} />);
    type("셋 다 아님");
    act(() => options()[1].click());
    act(() => root?.unmount());
    root = createRoot(host!);
    // The box draws its text a microtask after the commit.
    await act(async () => {
      root?.render(<ChoiceCard card={card} agents={[]} asker={null} onAnswer={vi.fn()} />);
      await Promise.resolve();
    });
    expect(typed().textContent).toBe("셋 다 아님");
    expect(options()[1].classList.contains("is-on")).toBe(true);
  });
});

describe("a sent answer on its way", () => {
  let n = 0;
  const sent = (over: Partial<ChoiceCardData>): ChoiceCardData => ({
    id: `way-${++n}`,
    state: "answered",
    questions: [
      { question: "어느 쪽?", options: [{ id: "a", label: "다듬기" }, { id: "b", label: "새로 짜기" }], selected: ["b"] },
    ],
    ...over,
  });
  const bots = [{ id: "bot-1", name: "설계자" }] as unknown as Parameters<typeof ChoiceCard>[0]["agents"];
  const status = () => host!.querySelector(".choice-status")?.textContent || "";

  it("counts down while held, and undo asks the daemon", () => {
    const onUndo = vi.fn();
    mount(<ChoiceCard card={sent({ delivery: "held", held_until: Date.now() + 8000 })} agents={bots} asker="bot-1" onAnswer={vi.fn()} onUndo={onUndo} />);
    expect(status()).toContain("8초 안에 내용을 수정할 수 있어요");
    click(".choice-status-btn");
    expect(onUndo).toHaveBeenCalledTimes(1);
  });

  it("keeps 수정 off after the take-back succeeds", async () => {
    let release!: () => void;
    const onUndo = () => new Promise<void>((done) => {
      release = done;
    });
    mount(<ChoiceCard card={sent({ delivery: "held", held_until: Date.now() + 8000 })} agents={bots} asker="bot-1" onAnswer={vi.fn()} onUndo={onUndo} />);
    const undo = host!.querySelector<HTMLButtonElement>(".choice-status-btn")!;
    act(() => undo.click());
    expect(undo.disabled).toBe(true);
    await act(async () => release());
    expect(undo.disabled).toBe(true);
  });

  it("turns 수정 back on when the take-back fails", async () => {
    const onUndo = () => Promise.reject(new Error("disk full"));
    mount(<ChoiceCard card={sent({ delivery: "held", held_until: Date.now() + 8000 })} agents={bots} asker="bot-1" onAnswer={vi.fn()} onUndo={onUndo} />);
    const undo = host!.querySelector<HTMLButtonElement>(".choice-status-btn")!;
    await act(async () => {
      undo.click();
    });
    expect(undo.disabled).toBe(false);
  });

  it("opens again with what was sent while it waits in line, and sends the change", () => {
    const onAnswer = vi.fn();
    mount(<ChoiceCard card={sent({ delivery: "queued", answer_row: "r1" })} agents={bots} asker="bot-1" onAnswer={onAnswer} answerWaiting />);
    expect(status()).toContain("진행 중인 작업이 완료되면 질문 카드를 확인할게요.");
    expect(host!.querySelector(".choice-status-btn")?.textContent).toBe("수정");
    click(".choice-status-btn");
    expect(host!.querySelector(".choice-option.is-on .choice-label")?.textContent).toBe("새로 짜기");
    expect(host!.querySelector(".choice-x")).toBeNull();
    click(".choice-option:not(.choice-other)");
    const submit = host!.querySelector<HTMLButtonElement>(".choice-submit")!;
    expect(submit.textContent).toBe("고친 답 보내기");
    click(".choice-submit");
    expect(onAnswer.mock.calls[0][0]).toEqual([["a"]]);
  });

  it("says Enter in the empty box sends it now, only on the card that Enter sends", () => {
    const card = sent({ delivery: "queued", answer_row: "r1" });
    const wait = (target: string | null) => (
      <AnswerEnterContext.Provider value={target}>
        <ChoiceCard card={card} agents={bots} asker="bot-1" onAnswer={vi.fn()} answerWaiting />
      </AnswerEnterContext.Provider>
    );
    mount(wait("r1"));
    expect(status()).toContain("입력칸이 비어 있을 때 엔터를 누르면 바로 보내요.");
    act(() => root?.render(wait("r2")));
    expect(status()).toContain("진행 중인 작업이 완료되면");
    expect(status()).not.toContain("엔터");
    act(() => root?.render(wait(null)));
    expect(status()).not.toContain("엔터");
  });

  it("keeps it as it was", () => {
    mount(<ChoiceCard card={sent({ delivery: "queued", answer_row: "r1" })} agents={bots} asker="bot-1" onAnswer={vi.fn()} answerWaiting />);
    click(".choice-status-btn");
    click(".choice-status-btn.is-plain");
    expect(status()).toContain("진행 중인 작업이 완료되면");
  });

  it("says read only after it was seen on its way", () => {
    mount(<ChoiceCard card={sent({ delivery: "read" })} agents={bots} asker="bot-1" onAnswer={vi.fn()} />);
    expect(host!.querySelector(".choice-status")).toBeNull();
    const card = sent({ delivery: "held", held_until: Date.now() + 5000 });
    act(() => root?.render(<ChoiceCard card={card} agents={bots} asker="bot-1" onAnswer={vi.fn()} />));
    act(() => root?.render(<ChoiceCard card={{ ...card, delivery: "read", held_until: undefined }} agents={bots} asker="bot-1" onAnswer={vi.fn()} />));
    expect(status()).toContain("설계자에게 전달했어요.");
  });
});

describe("a question card's title", () => {
  const titled = (id: string, state: ChoiceCardData["state"] = "pending"): ChoiceCardData => ({
    id,
    state,
    title: "AI 한도 소진 표시 정하기",
    about: "한도가 **다 찬** 봇을 어떻게 보일지 정해요.",
    questions: [
      { question: "어디에?", options: [{ id: "a", label: "목록" }, { id: "b", label: "머리" }], selected: state === "answered" ? ["a"] : [] },
      { question: "언제?", options: [{ id: "t", label: "바로" }, { id: "m", label: "나중에" }], selected: state === "answered" ? ["t"] : [] },
    ],
  });
  const head = () => host!.querySelector(".choice-card-title")?.textContent;
  const about = () => host!.querySelector(".choice-about");

  it("rides over every step of a stack, with the step, and the background once", () => {
    mount(<ChoiceCard card={titled("title-1")} agents={[]} asker={null} onAnswer={vi.fn()} />);
    expect(head()).toBe("AI 한도 소진 표시 정하기 · 2개 질문 중 1");
    expect(about()?.textContent).toContain("다 찬");
    click(".choice-step.is-next");
    expect(head()).toBe("AI 한도 소진 표시 정하기 · 2개 질문 중 2");
    expect(about()).toBeNull();
    click(".choice-step.is-next");
    expect(head()).toBe("AI 한도 소진 표시 정하기 · 확인");
  });

  it("stays on the answered card", () => {
    mount(<ChoiceCard card={titled("title-2", "answered")} agents={[]} asker={null} />);
    expect(head()).toBe("AI 한도 소진 표시 정하기");
    expect(about()).not.toBeNull();
  });
});

describe("a question card's follow-ups", () => {
  const branch = (id: string): ChoiceCardData => ({
    id,
    state: "pending",
    questions: [
      { question: "지금 배포할까요?", options: [{ id: "y", label: "네" }, { id: "n", label: "아니요" }] },
      { question: "어느 서버?", options: [{ id: "dev", label: "dev" }, { id: "prod", label: "prod" }], when: [{ q: 0, any: ["네"] }] },
      { question: "왜요?", options: [{ id: "qa", label: "QA 중" }, { id: "late", label: "늦어서" }], when: [{ q: 0, any: ["아니요"] }] },
    ],
  });
  const front = () => host!.querySelector(".choice-q:not(.is-away)")!;
  const dots = () => [...host!.querySelectorAll(".choice-dot")].map((d) => d.className.replace("choice-dot", "").trim());
  // A tap right after a turn is ignored for a moment (a double tap), so the
  // test's clock moves on between taps.
  beforeEach(() => vi.useFakeTimers({ toFake: ["Date"] }));
  afterEach(() => vi.useRealTimers());
  const pick = (label: string) =>
    act(() => {
      vi.advanceTimersByTime(1000);
      [...front().querySelectorAll<HTMLElement>(".choice-option")].find((el) => el.textContent?.includes(label))!.click();
    });

  it("steps only through the path, with a dashed dot while more may come", () => {
    mount(<ChoiceCard card={branch("branch-1")} agents={[]} asker={null} onAnswer={vi.fn()} />);
    expect(host!.querySelectorAll(".choice-steps > .choice-q")).toHaveLength(2);
    expect(dots()).toEqual(["is-here", "is-maybe"]);
    // More may come: on to the next, not yet to the review.
    expect(host!.querySelector(".choice-step.is-next")?.textContent).toBe("다음");
    expect(host!.querySelector(".choice-dot.is-maybe")?.getAttribute("title")).toBe("답에 따라 질문이 더 나올 수 있어요.");
    // A single pick goes on to the next question by itself.
    pick("네");
    expect(dots()).toEqual(["is-done", "is-here is-new"]);
    expect(front().querySelector(".choice-title")?.textContent).toBe("어느 서버?");
    expect(front().querySelector(".choice-why")?.textContent).toBe("1번에서 ‘네’ 선택 시 이어지는 질문이에요.");
  });

  it("has a dot a question, none for the review page, and fills them all there", () => {
    const two: ChoiceCardData = {
      id: "dots-1",
      state: "pending",
      questions: [
        { question: "하나?", options: [{ id: "a", label: "가" }, { id: "b", label: "나" }] },
        { question: "둘?", options: [{ id: "c", label: "다" }, { id: "d", label: "라" }] },
      ],
    };
    mount(<ChoiceCard card={two} agents={[]} asker={null} onAnswer={vi.fn()} />);
    expect(dots()).toEqual(["is-here", ""]);
    expect([...host!.querySelectorAll(".choice-dot")].map((d) => d.getAttribute("aria-label"))).toEqual([
      "2개 중 1번째 질문",
      "2개 중 2번째 질문",
    ]);
    pick("가");
    pick("다");
    // The review page: its title says where it is, and the dots are all full.
    expect(front().querySelector(".choice-title")?.textContent).toBe("이렇게 보낼게요.");
    expect(dots()).toEqual(["is-done", "is-done"]);
    expect(host!.querySelector(".choice-dot.is-summary")).toBeNull();
    expect(host!.querySelector(".choice-dot[aria-current]")).toBeNull();
  });

  it("lets go of a follow-up's answer when an earlier pick takes it off the path", () => {
    const onAnswer = vi.fn();
    mount(<ChoiceCard card={branch("branch-2")} agents={[]} asker={null} onAnswer={onAnswer} />);
    pick("네");
    pick("prod");
    click(".choice-dot");
    pick("아니요");
    expect(front().querySelector(".choice-title")?.textContent).toBe("왜요?");
    pick("QA 중");
    expect([...host!.querySelectorAll(".choice-sum-q")].map((el) => el.textContent)).toEqual(["지금 배포할까요?", "왜요?"]);
    click(".choice-submit");
    expect(onAnswer).toHaveBeenCalledTimes(1);
    expect(onAnswer.mock.calls[0][0]).toEqual([["n"], [], ["qa"]]);
  });
});

describe("a question card's required answers", () => {
  const form = (id: string): ChoiceCardData => ({
    id,
    state: "pending",
    questions: [
      {
        question: "배포 정보를 알려 주세요",
        options: [],
        fields: [
          { id: "b", label: "브랜치", value: "" },
          { id: "w", label: "배포 시각", value: "" },
          { id: "m", label: "메모", value: "", optional: true },
        ],
      },
    ],
  });
  const labels = () => [...host!.querySelectorAll(".choice-field-label")].map((el) => el.textContent);

  it("marks * only when the card mixes required and optional", () => {
    mount(<ChoiceCard card={form("req-1")} agents={[]} asker={null} onAnswer={vi.fn()} />);
    expect(labels()).toEqual(["브랜치*필수", "배포 시각*필수", "메모(선택)"]);
    act(() => root?.unmount());
    mount(
      <ChoiceCard
        card={{ id: "req-2", state: "pending", questions: [{ question: "어느 쪽?", options: [{ id: "a", label: "왼쪽" }] }, { question: "언제?", options: [{ id: "t", label: "오늘" }] }] }}
        agents={[]}
        asker={null}
        onAnswer={vi.fn()}
      />,
    );
    expect(host!.querySelector(".choice-req, .choice-opt")).toBeNull();
  });

  it("looks ready while a required field is empty, asks, and marks the gap if cancelled", () => {
    const onAnswer = vi.fn();
    mount(<ChoiceCard card={form("req-3")} agents={[]} asker={null} onAnswer={onAnswer} />);
    const send = host!.querySelector<HTMLButtonElement>(".choice-submit")!;
    expect(send.disabled).toBe(false);
    expect(send.getAttribute("aria-disabled")).toBeNull();
    expect(host!.querySelector(".choice-left")?.textContent).toBe("1개의 질문이 남았어요.");
    expect(host!.querySelector(".choice-need")).toBeNull();
    click(".choice-submit");
    expect(onAnswer).not.toHaveBeenCalled();
    const dialog = document.querySelector(".dialog.empty-required")!;
    expect(dialog.querySelector("h3")?.textContent).toBe("필수 질문이 비어 있어요.");
    expect(dialog.querySelector("p")?.textContent).toBe("필수 질문을 입력하지 않았어요. 그래도 보낼까요?");
    expect(dialog.querySelector(".primary")?.textContent).toBe("보내기");
    expect(host!.querySelector(".choice-need")).toBeNull();
    act(() => dialog.querySelector<HTMLButtonElement>(".ghost")!.click());
    expect(document.querySelector(".dialog")).toBeNull();
    const marked = [...host!.querySelectorAll(".choice-field.is-need")];
    expect(marked).toHaveLength(2);
    expect(marked[0].querySelector(".choice-need")?.textContent).toBe("필수 항목이에요.");
    expect(marked[0].classList.contains("is-shake")).toBe(true);
    expect(document.activeElement).toBe(marked[0].querySelector(".choice-input"));
    expect(host!.querySelector(".choice-left")?.classList.contains("is-bad")).toBe(true);
  });

  it("reads a question with one of its two fields filled as not done, on the review page too", () => {
    const card = (id: string): ChoiceCardData => ({
      id,
      state: "pending",
      questions: [
        { question: "어느 쪽?", options: [{ id: "a", label: "왼쪽" }, { id: "b", label: "오른쪽" }] },
        { ...form(id).questions[0], fields: form(id).questions[0].fields!.map((f, i) => (i === 0 ? { ...f, value: "main" } : f)) },
      ],
    });
    mount(<ChoiceCard card={card("req-half")} agents={[]} asker={null} onAnswer={vi.fn()} />);
    act(() => host!.querySelector<HTMLElement>(".choice-option")!.click());
    const dots = () => [...host!.querySelectorAll(".choice-dot")].map((d) => d.classList.contains("is-done"));
    expect(dots()).toEqual([true, false]);
    click(".choice-step.is-next");
    expect(host!.querySelector(".choice-left")?.textContent).toBe("1개의 질문이 남았어요.");
    expect(dots()).toEqual([true, false]);
    const rows = [...host!.querySelectorAll(".choice-sum-row")];
    expect(rows.map((r) => r.classList.contains("is-missing"))).toEqual([false, true]);
    // What is there still reads, with what is not.
    expect(rows[1].querySelector(".choice-sum-a")?.textContent).toContain("브랜치: main");
    expect(rows[1].querySelector(".choice-sum-a")?.textContent).toContain("배포 시각");
    const box = host!.querySelectorAll<HTMLElement>(".choice-field .choice-input")[1];
    act(() => {
      box.textContent = "15시";
      box.dispatchEvent(new InputEvent("input", { bubbles: true }));
    });
    expect(dots()).toEqual([true, true]);
    expect(host!.querySelector(".choice-sum-row.is-missing, .choice-left")).toBeNull();
  });

  it("sends an empty required field when the user goes on", () => {
    const onAnswer = vi.fn();
    mount(<ChoiceCard card={form("req-3b")} agents={[]} asker={null} onAnswer={onAnswer} />);
    click(".choice-submit");
    act(() => document.querySelector<HTMLButtonElement>(".dialog.empty-required .primary")!.click());
    expect(onAnswer).toHaveBeenCalledTimes(1);
    expect(onAnswer.mock.calls[0][1]).toEqual([["", "", ""]]);
    expect(onAnswer.mock.calls[0][3]).toBe(false);
  });

  it("still closes without anything filled", () => {
    const onAnswer = vi.fn();
    mount(<ChoiceCard card={form("req-4")} agents={[]} asker={null} onAnswer={onAnswer} />);
    click(".choice-x");
    act(() => document.querySelector<HTMLButtonElement>(".close-card-actions .primary")!.click());
    expect(onAnswer).toHaveBeenCalledTimes(1);
    expect(onAnswer.mock.calls[0][3]).toBe(true);
  });

  it("goes to the first question left open on a stack, and reds its dot", () => {
    const onAnswer = vi.fn();
    const card: ChoiceCardData = {
      id: "req-5",
      state: "pending",
      questions: [
        { question: "어느 쪽?", options: [{ id: "a", label: "왼쪽" }, { id: "b", label: "오른쪽" }] },
        { question: "알릴 곳", optional: true, options: [{ id: "m", label: "메일" }] },
      ],
    };
    mount(<ChoiceCard card={card} agents={[]} asker={null} onAnswer={onAnswer} />);
    expect(host!.querySelector(".choice-q:not(.is-away) .choice-title .choice-opt")).toBeNull();
    click(".choice-step.is-next");
    expect(host!.querySelector(".choice-q:not(.is-away) .choice-title")?.textContent).toBe("알릴 곳(선택)");
    click(".choice-step.is-next");
    expect([...host!.querySelectorAll(".choice-sum-a")].map((el) => el.textContent)).toEqual(["아직 안 정함", "(비움)"]);
    click(".choice-submit");
    expect(onAnswer).not.toHaveBeenCalled();
    expect(host!.querySelector(".choice-q:not(.is-away) .choice-title")?.textContent).toBe("이렇게 보낼게요.");
    expect(document.querySelector(".dialog.empty-required")).not.toBeNull();
    act(() => document.querySelector<HTMLButtonElement>(".dialog.empty-required .ghost")!.click());
    const front = host!.querySelector(".choice-q:not(.is-away)")!;
    expect(front.querySelector(".choice-title")?.textContent).toBe("어느 쪽?*필수");
    expect(front.querySelector(".choice-list.is-need")).not.toBeNull();
    expect(front.querySelector(".choice-need")?.textContent).toBe("필수 항목이에요.");
    expect(host!.querySelector(".choice-dot")?.classList.contains("is-bad")).toBe(true);
    expect(document.activeElement).toBe(front.querySelector(".choice-option"));
    click(".choice-q:not(.is-away) .choice-option");
    click(".choice-step.is-next");
    click(".choice-submit");
    expect(onAnswer).toHaveBeenCalledTimes(1);
    expect(onAnswer.mock.calls[0][0]).toEqual([["a"], []]);
  });

  it("sends a stack's empty required question when the user goes on, and an answered card says 답 없음", () => {
    const onAnswer = vi.fn();
    const card: ChoiceCardData = {
      id: "req-6",
      state: "pending",
      questions: [
        { question: "어느 쪽?", options: [{ id: "a", label: "왼쪽" }] },
        { question: "알릴 곳", optional: true, options: [{ id: "m", label: "메일" }] },
      ],
    };
    mount(<ChoiceCard card={card} agents={[]} asker={null} onAnswer={onAnswer} />);
    click(".choice-step.is-next");
    click(".choice-step.is-next");
    click(".choice-submit");
    act(() => document.querySelector<HTMLButtonElement>(".dialog.empty-required .primary")!.click());
    expect(onAnswer).toHaveBeenCalledTimes(1);
    expect(onAnswer.mock.calls[0][0]).toEqual([[], []]);
    expect(onAnswer.mock.calls[0][3]).toBe(false);
    act(() => root?.unmount());
    mount(
      <ChoiceCard
        card={{
          id: "req-7",
          state: "answered",
          questions: [
            { question: "어느 쪽?", options: [{ id: "a", label: "왼쪽" }], selected: [] },
            {
              question: "배포",
              options: [],
              fields: [
                { id: "b", label: "브랜치", value: "" },
                { id: "n", label: "메모", value: "나중에", optional: true },
              ],
            },
          ],
        }}
        agents={[]}
        asker={null}
      />,
    );
    expect(host!.querySelector(".choice-no-answer")?.textContent).toBe("답 없음");
    const fields = [...host!.querySelectorAll(".choice-field")].map((el) => el.textContent);
    expect(fields[0]).toBe("브랜치답 없음");
    expect(fields[1]).toContain("메모");
    expect(fields[1]).not.toContain("답 없음");
  });
});

describe("a question card's compare table", () => {
  const field = (key: string, value: string) => ({ key, value });
  const table = (id: string, multi = false): ChoiceCardData => ({
    id,
    state: "pending",
    questions: [
      {
        question: "결제 모듈을 어떻게 할까요?",
        multi,
        options: [
          { id: "a", label: "지금 구조 다듬기", fields: [field("시간", "3일"), field("위험", "낮음")] },
          { id: "b", label: "새로 짜기", recommended: true, fields: [field("시간", "2주"), field("비용", "없음")] },
          { id: "c", label: "외부 결제 서비스", fields: [field("위험", "높음")] },
        ],
      },
    ],
  });
  const cells = () =>
    [...host!.querySelectorAll(".choice-cmp tbody tr")].map((tr) => [...tr.children].map((c) => c.textContent));
  const onCols = () => [...host!.querySelectorAll(".choice-cmp thead .is-on .choice-cmp-name")].map((el) => el.textContent);

  it("draws options as columns and their rows in first-seen order, with — where one has none", () => {
    mount(<ChoiceCard card={table("cmp-1")} agents={[]} asker={null} onAnswer={vi.fn()} />);
    expect(host!.querySelector(".choice-list .choice-option:not(.choice-other)")).toBeNull();
    expect(cells()).toEqual([
      ["시간", "3일", "2주", "—"],
      ["위험", "낮음", "—", "높음"],
      ["비용", "—", "없음", "—"],
    ]);
    expect(host!.querySelectorAll(".choice-cmp thead .choice-rec")).toHaveLength(1);
    // The typed answer stays under the table.
    expect(host!.querySelector(".choice-other-input")).not.toBeNull();
  });

  it("picks a column from its head or any cell, and sends it at once", () => {
    const acts: [string, () => void, string[]][] = [
      ["head", () => click(".choice-cmp thead th:nth-child(3) .choice-cmp-head"), ["b"]],
      [
        "cell",
        () =>
          act(() => {
            host!.querySelector<HTMLElement>(".choice-cmp tbody tr:nth-child(2) td:nth-child(4)")!.click();
          }),
        ["c"],
      ],
    ];
    for (const [name, run, want] of acts) {
      const onAnswer = vi.fn();
      mount(<ChoiceCard card={table(`cmp-2-${name}`)} agents={[]} asker={null} onAnswer={onAnswer} />);
      run();
      expect(onAnswer, name).toHaveBeenCalledTimes(1);
      expect(onAnswer.mock.calls[0][0], name).toEqual([want]);
      act(() => root?.unmount());
      host?.remove();
    }
  });

  it("only selects on a letter key, and sends on Enter", () => {
    const onAnswer = vi.fn();
    mount(<ChoiceCard card={table("cmp-2-key")} agents={[]} asker={null} onAnswer={onAnswer} />);
    const key = (code: string, k: string) =>
      act(() => {
        host!.querySelector(".choice-card")!.dispatchEvent(new KeyboardEvent("keydown", { code, key: k, bubbles: true, cancelable: true }));
      });
    key("KeyA", "a");
    expect(onAnswer).not.toHaveBeenCalled();
    click(".choice-submit");
    expect(onAnswer).toHaveBeenCalledTimes(1);
    expect(onAnswer.mock.calls[0][0]).toEqual([["a"]]);
  });


  it("toggles columns on a multi question, and keeps the list for an answered card", () => {
    mount(<ChoiceCard card={table("cmp-3", true)} agents={[]} asker={null} onAnswer={vi.fn()} />);
    click(".choice-cmp thead th:nth-child(2) .choice-cmp-head");
    click(".choice-cmp thead th:nth-child(4) .choice-cmp-head");
    expect(onCols()).toEqual(["지금 구조 다듬기", "외부 결제 서비스"]);
    click(".choice-cmp thead th:nth-child(2) .choice-cmp-head");
    expect(onCols()).toEqual(["외부 결제 서비스"]);
    act(() => root?.unmount());
    const answered = { ...table("cmp-4"), state: "answered" as const };
    answered.questions = [{ ...answered.questions[0], selected: ["b"] }];
    mount(<ChoiceCard card={answered} agents={[]} asker={null} />);
    expect(host!.querySelector(".choice-cmp")).toBeNull();
    expect(host!.querySelector(".choice-picked .choice-label")?.textContent).toBe("새로 짜기 추천");
  });

  it("keeps a short name whole on a multi question, with the list's square mark", () => {
    mount(
      <ChoiceCard
        card={{
          id: "cmp-short",
          state: "pending",
          questions: [
            {
              question: "어디로 알릴까요?",
              multi: true,
              options: [
                { id: "a", label: "푸시", description: "앱을 켠 사람에게", recommended: true, fields: [field("비용", "없음")] },
                { id: "b", label: "이메일", description: "가입한 모두에게", fields: [field("비용", "적음")] },
              ],
            },
          ],
        }}
        agents={[]}
        asker={null}
        onAnswer={vi.fn()}
      />,
    );
    expect([...host!.querySelectorAll(".choice-cmp-name")].map((el) => el.textContent)).toEqual(["푸시", "이메일"]);
    expect(host!.querySelector(".choice-cmp .choice-badge")).toBeNull();
    expect(host!.querySelector(".choice-desc")?.textContent).toBe("앱을 켠 사람에게");
    expect(host!.querySelectorAll(".cmp-mark.is-box")).toHaveLength(2);
    expect(host!.querySelector(".cmp-mark:not(.is-box)")).toBeNull();
  });

  it("rings one column with an empty circle, and drops the circle when it cannot be answered", () => {
    mount(<ChoiceCard card={table("cmp-circle")} agents={[]} asker={null} onAnswer={vi.fn()} />);
    expect(host!.querySelectorAll(".choice-badge").length).toBe(3);
    expect(host!.querySelector(".choice-badge")?.textContent).toBe("A");
    expect(host!.querySelectorAll(".cmp-mark:not(.is-box)")).toHaveLength(3);
    expect(host!.querySelector(".cmp-mark.is-box")).toBeNull();
    expect(host!.querySelector(".choice-cmp-wrap")?.classList.contains("is-off")).toBe(false);
    act(() => root?.unmount());
    host?.remove();
    mount(<ChoiceCard card={table("cmp-off")} agents={[]} asker={null} />);
    expect(host!.querySelector(".choice-cmp-wrap")?.classList.contains("is-off")).toBe(true);
    expect(host!.querySelectorAll(".choice-cmp-head:disabled")).toHaveLength(3);
  });

  it("draws the keyboard ring around every cell of the focused column", () => {
    mount(<ChoiceCard card={table("cmp-focus")} agents={[]} asker={null} onAnswer={vi.fn()} />);
    const heads = [...host!.querySelectorAll<HTMLButtonElement>(".choice-cmp-head")];
    const orig = HTMLElement.prototype.matches;
    HTMLElement.prototype.matches = function (this: HTMLElement, sel: string) {
      if (sel === ":focus-visible") return this === heads[1];
      return orig.call(this, sel);
    };
    try {
      act(() => {
        heads[1].focus();
        heads[1].dispatchEvent(new FocusEvent("focus", { bubbles: false }));
      });
    } finally {
      HTMLElement.prototype.matches = orig;
    }
    const on = [...host!.querySelectorAll(".choice-cmp-col.is-focus, .choice-cmp-cell.is-focus")];
    expect(on.map((el) => el.textContent)).toEqual([
      expect.stringContaining("새로 짜기"),
      "2주",
      "—",
      "없음",
    ]);
    act(() => {
      heads[1].blur();
    });
    expect(host!.querySelector(".is-focus")).toBeNull();
  });
});

describe("answer later", () => {
  let n = 0;
  const card = (over: Partial<ChoiceCardData> = {}): ChoiceCardData => ({
    id: `later-${++n}`,
    state: "pending",
    title: "회고 정하기",
    questions: [{ question: "회고는 언제?", options: [{ id: "a", label: "목요일 오후" }, { id: "b", label: "금요일 오전" }] }],
    ...over,
  });

  it("puts the card off from its head", () => {
    const onSnooze = vi.fn();
    mount(<ChoiceCard card={card()} agents={[]} asker={null} onAnswer={vi.fn()} onSnooze={onSnooze} />);
    menu("나중에 다시 묻기");
    const rows = [...document.querySelectorAll<HTMLElement>(".snooze-row")];
    expect(rows.map((r) => r.textContent)).toContain(rows[rows.length - 1].textContent);
    act(() => rows[0].click());
    expect(onSnooze).toHaveBeenCalledTimes(1);
    const [until, when] = onSnooze.mock.calls[0];
    expect(until).toBeGreaterThan(Date.now());
    expect(when).toMatch(/오늘|내일/);
  });

  it("folds to one line while put off, and comes back now", () => {
    const onSnooze = vi.fn();
    mount(<ChoiceCard card={card({ snoozed_until: Date.now() + 3_600_000 })} agents={[]} asker={null} onAnswer={vi.fn()} onSnooze={onSnooze} />);
    expect(host!.querySelector(".choice-card.is-snoozed .choice-title")?.textContent).toBe("회고 정하기");
    expect(host!.querySelector(".choice-option")).toBeNull();
    expect(host!.textContent).toContain("에 다시 알려요.");
    click(".choice-status-btn:not(.is-plain)");
    expect(onSnooze).toHaveBeenCalledWith(null, "");
  });

  it("says a card is back from being put off", () => {
    mount(<ChoiceCard card={card({ resurfaced: true })} agents={[]} asker={null} onAnswer={vi.fn()} onSnooze={vi.fn()} />);
    expect(host!.querySelector(".choice-back-tag")?.getAttribute("title")).toBe("미뤘던 질문");
  });
});

describe("hand a card to another bot", () => {
  let n = 0;
  const card = (over: Partial<ChoiceCardData> = {}): ChoiceCardData => ({
    id: `hand-${++n}`,
    state: "pending",
    title: "로그인 오류 원인",
    questions: [{ question: "원인이 뭘까요?", options: [{ id: "a", label: "토큰 만료" }, { id: "b", label: "쿠키 도메인" }] }],
    ...over,
  });
  const bots = [
    { id: "asker", name: "설계자" },
    { id: "dbg", name: "디버거" },
    { id: "rev", name: "리뷰어" },
  ] as unknown as Parameters<typeof ChoiceCard>[0]["agents"];
  const status = () => host!.querySelector(".choice-status")?.textContent || "";
  function type(el: HTMLInputElement, value: string) {
    const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
    act(() => {
      set.call(el, value);
      el.dispatchEvent(new Event("input", { bubbles: true }));
    });
  }

  it("lists the other bots, and hands the card to the one picked with a note", () => {
    const onHandOff = vi.fn();
    mount(<ChoiceCard card={card()} agents={bots} asker="asker" onAnswer={vi.fn()} onHandOff={onHandOff} />);
    menu("다른 봇에게 넘기기");
    const names = () => [...host!.querySelectorAll(".choice-hand .mention-name")].map((e) => e.textContent);
    expect(names()).toEqual(["디버거", "리뷰어"]);
    type(host!.querySelector<HTMLInputElement>(".choice-hand input")!, "디버");
    expect(names()).toEqual(["디버거"]);
    act(() => {
      host!.querySelector(".choice-hand .mention-item")!.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
    });
    expect(host!.querySelector(".choice-hand-to")?.textContent).toContain("디버거에게 넘겨요.");
    const note = host!.querySelector<HTMLInputElement>(".choice-hand-note")!;
    type(note, "로그 보고 판단해 줘");
    act(() => {
      note.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    });
    expect(onHandOff).toHaveBeenCalledWith("dbg", "로그 보고 판단해 줘");
    expect(host!.querySelector(".choice-hand")).toBeNull();
  });

  it("offers no hand-off on a card Crew asks itself", () => {
    mount(<ChoiceCard card={card({ crew_only: true })} agents={bots} asker="asker" onAnswer={vi.fn()} onHandOff={vi.fn()} />);
    expect(host!.querySelector(".choice-more")).toBeNull();
  });

  it("offers no putting off on a card Crew asks itself", () => {
    mount(<ChoiceCard card={card({ crew_only: true })} agents={bots} asker="asker" onAnswer={vi.fn()} onSnooze={vi.fn()} />);
    expect(host!.querySelector(".choice-more")).toBeNull();
    mount(<ChoiceCard card={card()} agents={bots} asker="asker" onAnswer={vi.fn()} onSnooze={vi.fn()} />);
    expect(host!.querySelector(".choice-more")).not.toBeNull();
  });

  it("goes back to the list from the note step", () => {
    const onHandOff = vi.fn();
    mount(<ChoiceCard card={card()} agents={bots} asker="asker" onAnswer={vi.fn()} onHandOff={onHandOff} />);
    menu("다른 봇에게 넘기기");
    act(() => {
      host!.querySelectorAll(".choice-hand .mention-item")[1].dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
    });
    click(".choice-hand .choice-status-btn.is-plain");
    expect(host!.querySelector(".choice-hand .mention-menu")).not.toBeNull();
    expect(onHandOff).not.toHaveBeenCalled();
  });

  it("rests the options while handed, and takes it back", () => {
    const onHandOff = vi.fn();
    const onAnswer = vi.fn();
    mount(<ChoiceCard card={card({ handed_to: "dbg" })} agents={bots} asker="asker" onAnswer={onAnswer} onHandOff={onHandOff} />);
    expect(host!.querySelector(".choice-card.is-handed")).not.toBeNull();
    expect(status()).toContain("디버거에게 넘겼어요.");
    expect(status()).toContain("디버거의 답이 설계자에게 바로 가요.");
    expect(host!.querySelector(".choice-hand-btn")).toBeNull();
    expect(host!.querySelector(".choice-later")).toBeNull();
    expect(host!.querySelector(".choice-submit")).toBeNull();
    expect(host!.querySelector(".choice-q")?.hasAttribute("inert")).toBe(true);
    const buttons = [...host!.querySelectorAll<HTMLButtonElement>(".choice-status-btn")];
    expect(buttons.map((b) => b.textContent)).toEqual(["넘기기 취소", "내가 답하기"]);
    act(() => buttons[0].click());
    act(() => buttons[1].click());
    expect(onHandOff).toHaveBeenNthCalledWith(1, "", "");
    expect(onHandOff).toHaveBeenNthCalledWith(2, "", "");
    expect(onAnswer).not.toHaveBeenCalled();
  });

  it("says a card came back, with why, and is open again", () => {
    mount(
      <ChoiceCard
        card={card({ declined: { by: "dbg", reason: "로그 권한이 없어요" } })}
        agents={bots}
        asker="asker"
        onAnswer={vi.fn()}
        onHandOff={vi.fn()}
      />,
    );
    expect(status()).toContain("디버거가 답변하지 못했어요.");
    expect(host!.querySelector(".choice-status small")?.textContent).toBe("로그 권한이 없어요");
    expect(host!.querySelector(".choice-card.is-handed")).toBeNull();
    expect(host!.querySelector(".choice-more")).not.toBeNull();
  });

  it("says which bot answered it", () => {
    const open = vi.fn();
    mount(
      <ChoiceCard
        card={card({ state: "answered", answered_by: "dbg", questions: [{ question: "원인이 뭘까요?", options: [{ id: "b", label: "쿠키 도메인" }], selected: ["b"] }] })}
        agents={bots}
        asker="asker"
        onAnswer={vi.fn()}
        onHandOff={vi.fn()}
        onOpenAgent={open}
      />,
    );
    expect(host!.textContent).toContain("디버거의 답을 설계자에게 보냈어요.");
    // Both bots are their mention chips, and a chip opens that bot's chat.
    const chips = [...host!.querySelectorAll<HTMLButtonElement>(".choice-status .mention-chip")];
    expect(chips.map((c) => c.dataset.mention)).toEqual(["dbg", "asker"]);
    act(() => chips[0].click());
    expect(open).toHaveBeenCalledWith("dbg");
  });
});

describe("the keys hint", () => {
  it("sits inside the card, over its foot, so it takes the card's width", () => {
    mount(<ChoiceCard card={{ ...pending([{ question: "어느 쪽?", multi: true, options: [{ id: "a", label: "다듬기" }, { id: "b", label: "새로 짜기" }] }]), id: "hint-1" }} agents={[]} asker={null} onAnswer={vi.fn()} />);
    const hint = host!.querySelector(".choice-keys")!;
    expect(hint.closest(".choice-card")).not.toBeNull();
    expect(hint.nextElementSibling?.classList.contains("choice-foot")).toBe(true);
  });

  it("sits inside a stack's card too", () => {
    mount(
      <ChoiceCard
        card={{
          ...pending([
            { question: "1?", options: [{ id: "a", label: "다듬기" }, { id: "b", label: "새로 짜기" }] },
            { question: "2?", options: [{ id: "c", label: "오늘 오후" }, { id: "d", label: "내일 아침" }] },
          ]),
          id: "hint-2",
        }}
        agents={[]}
        asker={null}
        onAnswer={vi.fn()}
      />,
    );
    const hint = host!.querySelector(".choice-keys")!;
    expect(hint.closest(".choice-card")).not.toBeNull();
    expect(hint.nextElementSibling?.classList.contains("choice-foot")).toBe(true);
  });
});

describe("the keys hint while typing", () => {
  it("goes while a text box on the card has the keys, and comes back with Esc", () => {
    mount(<ChoiceCard card={{ ...pending([{ question: "어느 쪽?", options: [{ id: "a", label: "다듬기" }, { id: "b", label: "새로 짜기" }] }]), id: "typing-1" }} agents={[]} asker={null} onAnswer={vi.fn()} />);
    const card = host!.querySelector(".choice-card")!;
    const box = host!.querySelector<HTMLElement>(".choice-other-input")!;
    act(() => box.focus());
    expect(card.classList.contains("is-typing")).toBe(true);
    act(() => {
      box.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", code: "Escape", bubbles: true, cancelable: true }));
    });
    expect(document.activeElement).toBe(card);
    expect(card.classList.contains("is-typing")).toBe(false);
  });
});

describe("an answered card shown read only (the answer line's modal)", () => {
  const answered: ChoiceCardData = {
    id: "ask-9",
    state: "answered",
    title: "배포 순서",
    about: "이번 주 배포를 정해요",
    delivery: "queued",
    questions: [
      {
        question: "어느 쪽으로 갈까요?",
        options: [
          { id: "A", label: "첫째" },
          { id: "B", label: "둘째" },
        ],
        selected: ["B"],
      },
      {
        question: "접속 정보",
        options: [],
        fields: [
          { id: "u", label: "아이디", value: "deploy-bot" },
          { id: "p", label: "비밀번호", value: "hunter2", secret: true },
        ],
      },
    ],
  };

  it("shows its head, every question and option, marks the pick, hides secrets, and takes nothing", () => {
    mount(<ChoiceCard card={answered} agents={[]} asker={null} />);
    const text = host!.textContent ?? "";
    expect(text).toContain("배포 순서");
    expect(text).toContain("이번 주 배포를 정해요");
    expect(text).toContain("어느 쪽으로 갈까요?");
    expect(text).toContain("접속 정보");
    expect(text).toContain("첫째");
    expect(text).toContain("둘째");
    expect(text).not.toContain("hunter2");
    // The secret stays a password field; nothing on the card is live: no
    // field to type in, no way to change or send it.
    const secret = host!.querySelector<HTMLInputElement>("#ask-9-1-p");
    expect(secret?.type).toBe("password");
    expect(secret?.disabled).toBe(true);
    expect(host!.querySelector("#ask-9-1-u")?.getAttribute("contenteditable")).toBe("false");
    expect(host!.querySelector("input:not([disabled]), textarea:not([disabled])")).toBeNull();
    expect(host!.querySelector(".choice-submit")).toBeNull();
  });

  it("says an answer still in the bot's line waits, not that it was read", () => {
    mount(<ChoiceCard card={answered} agents={[]} asker={null} answerWaiting />);
    expect(host!.textContent).not.toContain("이제 고칠 수 없어요");
  });
});

describe("an answered one-question card", () => {
  const one: ChoiceCardData = {
    id: "ask-10",
    state: "answered",
    questions: [
      {
        question: "어느 쪽?",
        options: [
          { id: "A", label: "첫째" },
          { id: "B", label: "둘째" },
          { id: "C", label: "셋째" },
        ],
        selected: ["B"],
      },
    ],
  };

  it("keeps only the pick in the chat", () => {
    mount(<ChoiceCard card={one} agents={[]} asker={null} />);
    const text = host!.textContent ?? "";
    expect(text).toContain("둘째");
    expect(text).not.toContain("첫째");
    expect(text).not.toContain("셋째");
  });

  it("shows every option with the pick marked when asked to (the answer's modal)", () => {
    mount(<ChoiceCard card={one} agents={[]} asker={null} showAllOptions />);
    const text = host!.textContent ?? "";
    for (const label of ["첫째", "둘째", "셋째"]) expect(text).toContain(label);
    const on = [...host!.querySelectorAll(".choice-option.is-on")].map((el) => el.textContent ?? "");
    expect(on).toHaveLength(1);
    expect(on[0]).toContain("둘째");
  });
});

describe("an answered card in the chat", () => {
  let n = 0;
  const answered = (over: Partial<ChoiceCardData> = {}): ChoiceCardData => ({
    id: `fold-${++n}`,
    state: "answered",
    title: "결제 모듈 · 방식 정하기",
    questions: [{ question: "어떻게 고칠까요?", options: [{ id: "a", label: "다듬기" }, { id: "b", label: "새로 짜기" }], selected: ["b"] }],
    ...over,
  });
  const fold = () => host!.querySelector<HTMLButtonElement>(".choice-fold");

  it("folds to one line with its title and what was answered, and opens and folds on a press", () => {
    const card = answered();
    mount(<ChoiceCard card={card} agents={[]} asker={null} onAnswer={vi.fn()} foldable />);
    expect(fold()?.getAttribute("aria-expanded")).toBe("false");
    expect(fold()?.textContent).toContain("결제 모듈 · 방식 정하기");
    expect(fold()?.textContent).toContain("‘새로 짜기’로 답했어요.");
    expect(host!.querySelector(".choice-card")?.classList.contains("is-folded")).toBe(true);
    click(".choice-fold");
    expect(fold()?.getAttribute("aria-expanded")).toBe("true");
    expect(host!.querySelector(".choice-card")?.classList.contains("is-folded")).toBe(false);
    // Kept per card: drawn again, it is still open.
    act(() => root?.unmount());
    root = createRoot(host!);
    act(() => root?.render(<ChoiceCard card={card} agents={[]} asker={null} onAnswer={vi.fn()} foldable />));
    expect(fold()?.getAttribute("aria-expanded")).toBe("true");
    click(".choice-fold");
    expect(fold()?.getAttribute("aria-expanded")).toBe("false");
  });

  it("says how many questions a card had", () => {
    mount(
      <ChoiceCard
        card={answered({ title: undefined, questions: [
          { question: "1?", options: [{ id: "a", label: "다듬기" }], selected: ["a"] },
          { question: "2?", options: [{ id: "b", label: "오늘 오후" }], selected: ["b"] },
          { question: "3?", options: [{ id: "c", label: "나만" }], selected: ["c"] },
        ] })}
        agents={[]}
        asker={null}
        onAnswer={vi.fn()}
        foldable
      />,
    );
    expect(fold()?.textContent).toContain("1?");
    expect(fold()?.textContent).toContain("3개의 질문 모두 답했어요.");
  });

  it("keeps an answer sent with no wait open with its sent line, then folds", () => {
    vi.useFakeTimers();
    try {
      const card = answered({ delivery: "read" });
      const agents = [{ id: "bot-1", name: "설계자" }] as never;
      const draw = (c: ChoiceCardData) =>
        act(() => root?.render(<ChoiceCard card={c} agents={agents} asker="bot-1" onAnswer={vi.fn()} foldable />));
      mount(<ChoiceCard card={{ ...card, state: "pending", delivery: undefined }} agents={agents} asker="bot-1" onAnswer={vi.fn()} foldable />);
      draw(card);
      expect(fold()).toBeNull();
      expect(host!.querySelector(".choice-status")?.textContent).toBe("설계자에게 전달했어요.");
      act(() => void vi.advanceTimersByTime(2500));
      expect(host!.querySelector(".choice-card")?.classList.contains("is-folded")).toBe(true);

      // One the user saw held folds as soon as it goes, as before.
      const next = answered({ delivery: "held", held_until: Date.now() + 3000, hold_ms: 3000 });
      act(() => root?.unmount());
      root = createRoot(host!);
      draw(next);
      draw({ ...next, delivery: "read", held_until: undefined, hold_ms: undefined });
      expect(host!.querySelector(".choice-card")?.classList.contains("is-folded")).toBe(true);
    } finally {
      vi.useRealTimers();
    }
  });

  it("empties the held ring over the wait the card was held for", () => {
    vi.useFakeTimers();
    try {
      const ring = () => {
        const { animationDuration, animationDelay } = host!.querySelector<HTMLElement>(".choice-hold-ring")!.style;
        return `${animationDuration} ${animationDelay}`;
      };
      mount(<ChoiceCard card={answered({ delivery: "held", held_until: Date.now() + 1500, hold_ms: 3000 })} agents={[]} asker={null} />);
      expect(ring()).toBe("3000ms -1500ms");
      // A card from a daemon that sends no length was held ten seconds.
      act(() => root?.unmount());
      root = createRoot(host!);
      act(() => root?.render(<ChoiceCard card={answered({ delivery: "held", held_until: Date.now() + 2500 })} agents={[]} asker={null} />));
      expect(ring()).toBe("10000ms -7500ms");
    } finally {
      vi.useRealTimers();
    }
  });

  it("counts the held seconds on their boundaries, and redraws the ring only for a window come back", () => {
    vi.useFakeTimers();
    try {
      mount(<ChoiceCard card={answered({ delivery: "held", held_until: Date.now() + 2500, hold_ms: 3000 })} agents={[]} asker={null} />);
      const text = () => host!.querySelector(".choice-status-text")!.textContent;
      const ring = () => host!.querySelector<HTMLElement>(".choice-hold-ring")!;
      const first = ring();
      expect(text()).toContain("3");
      act(() => void vi.advanceTimersByTime(499));
      expect(text()).toContain("3");
      act(() => void vi.advanceTimersByTime(1));
      expect(text()).toContain("2");
      act(() => void vi.advanceTimersByTime(1000));
      expect(text()).toContain("1");
      // The count does not touch the ring: its animation runs on by itself.
      expect(ring()).toBe(first);
      expect(ring().style.animationDelay).toBe("-500ms");
      act(() => void window.dispatchEvent(new Event("focus")));
      expect(ring()).not.toBe(first);
      expect(ring().style.animationDelay).toBe("-2000ms");
    } finally {
      vi.useRealTimers();
    }
  });

  describe("whose answer waits in the bot's line", () => {
    const agents = [{ id: "bot-1", name: "설계자" }] as never;
    const waiting = (over: Partial<ChoiceCardData> = {}) => answered({ delivery: "queued", answer_row: "r1", ...over });
    const view = (card: ChoiceCardData, onAnswer = vi.fn(), wait = true) => (
      <ChoiceCard card={card} agents={agents} asker="bot-1" onAnswer={onAnswer} foldable answerWaiting={wait} />
    );
    const draw = (card: ChoiceCardData, onAnswer = vi.fn(), wait = true) => act(() => root?.render(view(card, onAnswer, wait)));
    const isFolded = () => !!host!.querySelector(".choice-card.is-folded");
    const button = (label: string) => [...host!.querySelectorAll("button")].find((b) => b.textContent === label);
    const press = (label: string) => act(() => button(label)!.click());

    it("folds to the same line, with the waiting note and its button outside the fold", () => {
      mount(view(waiting()));
      expect(isFolded()).toBe(true);
      expect(fold()?.textContent).toContain("‘새로 짜기’로 답했어요.");
      expect(host!.querySelector(".choice-status")?.textContent).toContain("진행 중인 작업이 완료되면 질문 카드를 확인할게요.");
      expect(host!.querySelectorAll(".choice-status")).toHaveLength(1);
      expect(button("수정")!.closest("[inert]")).toBeNull();
      click(".choice-fold");
      expect(isFolded()).toBe(false);
      expect(button("수정")!.closest("[inert]")).toBeNull();
      click(".choice-fold");
      expect(isFolded()).toBe(true);
    });

    it("folds as soon as the answer is given", () => {
      const card = waiting();
      mount(view({ ...card, state: "pending", delivery: undefined, answer_row: undefined }));
      expect(fold()).toBeNull();
      draw(card);
      expect(isFolded()).toBe(true);
    });

    it("opens to change the answer, and folds again when it is kept or sent", async () => {
      const onAnswer = vi.fn(async () => undefined);
      const card = waiting();
      mount(view(card, onAnswer));
      press("수정");
      expect(fold()).toBeNull();
      expect(host!.querySelector("[inert]")).toBeNull();
      press("그대로 두기");
      expect(isFolded()).toBe(true);
      press("수정");
      await act(async () => host!.querySelector<HTMLElement>(".choice-option")!.click());
      if (!onAnswer.mock.calls.length) await act(async () => host!.querySelector<HTMLElement>(".choice-submit")!.click());
      expect(onAnswer).toHaveBeenCalledTimes(1);
      expect(isFolded()).toBe(true);
    });

    it("grows no taller than it was on its way to one line", async () => {
      vi.useFakeTimers();
      const height = vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(320);
      try {
        const card = waiting();
        const cap = () => host!.querySelector<HTMLElement>(".choice-card")!.style.maxHeight;
        mount(view({ ...card, state: "pending", delivery: undefined, answer_row: undefined }));
        expect(cap()).toBe("");
        await act(async () => host!.querySelector<HTMLElement>(".choice-option")!.click());
        await act(async () => host!.querySelector<HTMLElement>(".choice-submit")?.click());
        expect(cap()).toBe("320px");
        draw(card);
        expect(cap()).toBe("320px");
        act(() => void vi.advanceTimersByTime(300));
        expect(cap()).toBe("");
        // Held, or gone at once, it says so at its full height.
        for (const delivery of ["held", "read"] as const) {
          const next = waiting();
          act(() => root?.unmount());
          root = createRoot(host!);
          draw({ ...next, state: "pending", delivery: undefined, answer_row: undefined });
          await act(async () => host!.querySelector<HTMLElement>(".choice-option")!.click());
          await act(async () => host!.querySelector<HTMLElement>(".choice-submit")?.click());
          draw({ ...next, delivery, held_until: delivery === "held" ? Date.now() + 3000 : undefined });
          expect(cap()).toBe("");
        }
      } finally {
        height.mockRestore();
        vi.useRealTimers();
      }
    });

    it("stays folded when the answer goes, and its note slides away", () => {
      vi.useFakeTimers();
      try {
        const card = waiting();
        mount(view({ ...card, state: "pending", delivery: undefined }));
        draw(card);
        draw({ ...card, delivery: "read" }, vi.fn(), false);
        expect(isFolded()).toBe(true);
        const tail = host!.querySelector(".choice-fold-tail")!;
        expect(tail.hasAttribute("inert")).toBe(true);
        act(() => void vi.advanceTimersByTime(20));
        expect(tail.classList.contains("is-leaving")).toBe(true);
        expect(tail.textContent).toContain("진행 중인 작업이");
        act(() => void vi.advanceTimersByTime(300));
        expect(host!.querySelector(".choice-fold-tail")).toBeNull();
        expect(isFolded()).toBe(true);
      } finally {
        vi.useRealTimers();
      }
    });

    it("leaves a card the user opened open when the answer goes", () => {
      const card = waiting();
      mount(view(card));
      click(".choice-fold");
      draw({ ...card, delivery: "read" }, vi.fn(), false);
      expect(isFolded()).toBe(false);
      expect(host!.querySelector(".choice-status")?.textContent).toBe("설계자에게 전달했어요.");
    });
  });

  it("does not fold while held, nor outside the chat", () => {
    mount(<ChoiceCard card={answered({ delivery: "held", held_until: Date.now() + 8000 })} agents={[]} asker={null} onAnswer={vi.fn()} foldable />);
    expect(fold()).toBeNull();
    act(() => root?.render(<ChoiceCard card={answered()} agents={[]} asker={null} showAllOptions />));
    expect(fold()).toBeNull();
    act(() => root?.render(<ChoiceCard card={{ ...answered(), state: "pending" }} agents={[]} asker={null} onAnswer={vi.fn()} foldable />));
    expect(fold()).toBeNull();
  });
});

describe("a held answer sent now", () => {
  let n = 0;
  const one = (over: Partial<ChoiceCardData> = {}): ChoiceCardData => ({
    id: `now-${++n}`,
    state: "pending",
    questions: [{ question: "어느 쪽?", options: [{ id: "a", label: "다듬기" }, { id: "b", label: "새로 짜기" }] }],
    ...over,
  });

  it("offers 바로 보내기 as the main button beside 수정, and sends now on a press", () => {
    const onSendNow = vi.fn();
    const onUndo = vi.fn();
    mount(<ChoiceCard card={one({ state: "answered", delivery: "held", held_until: Date.now() + 8000, questions: [{ question: "어느 쪽?", options: [{ id: "b", label: "새로 짜기" }], selected: ["b"] }] })} agents={[]} asker={null} onAnswer={vi.fn()} onUndo={onUndo} onSendNow={onSendNow} />);
    const now = host!.querySelector<HTMLButtonElement>(".choice-status-btn.is-primary")!;
    expect(now.textContent).toBe("바로 보내기");
    act(() => now.click());
    expect(onSendNow).toHaveBeenCalledTimes(1);
    expect(onUndo).not.toHaveBeenCalled();
  });

  it("gives the keys to 바로 보내기 when the answer went with Enter", () => {
    const card = one();
    mount(<ChoiceCard card={card} agents={[]} asker={null} onAnswer={vi.fn()} onUndo={vi.fn()} onSendNow={vi.fn()} />);
    const el = host!.querySelector(".choice-card")!;
    act(() => {
      el.dispatchEvent(new KeyboardEvent("keydown", { code: "KeyB", key: "b", bubbles: true, cancelable: true }));
    });
    act(() => {
      el.dispatchEvent(new KeyboardEvent("keydown", { code: "Enter", key: "Enter", bubbles: true, cancelable: true }));
    });
    act(() =>
      root?.render(
        <ChoiceCard
          card={{ ...card, state: "answered", delivery: "held", held_until: Date.now() + 9000, questions: [{ ...card.questions[0], selected: ["b"] }] }}
          agents={[]}
          asker={null}
          onAnswer={vi.fn()}
          onUndo={vi.fn()}
          onSendNow={vi.fn()}
        />,
      ),
    );
    expect(document.activeElement?.textContent).toBe("바로 보내기");
  });
});

describe("an input beside options", () => {
  it("may stay empty once an option is picked, and says (선택)", () => {
    const onAnswer = vi.fn();
    mount(
      <ChoiceCard
        card={{
          id: "beside-1",
          state: "pending",
          questions: [
            {
              question: "키를 어떻게 할까요?",
              options: [{ id: "a", label: "그대로 쓰기" }, { id: "b", label: "새로 만들기" }],
              fields: [{ id: "k", label: "새 Key ID(새로 만들었을 때만)", value: "" }],
            },
          ],
        }}
        agents={[]}
        asker={null}
        onAnswer={onAnswer}
      />,
    );
    expect(host!.textContent).toContain("(선택)");
    click(".choice-option:not(.choice-other)");
    const submit = host!.querySelector<HTMLButtonElement>(".choice-submit")!;
    expect(submit.getAttribute("aria-disabled")).toBeNull();
    expect(host!.textContent).not.toContain("필수 1칸 남음");
    click(".choice-submit");
    expect(onAnswer).toHaveBeenCalledTimes(1);
  });
});

describe("the card's head and the single pick", () => {
  const rec = (id: string, label: string) => ({ id, label, recommended: true });
  let n = 0;
  const card = (questions: ChoiceCardData["questions"], over: Partial<ChoiceCardData> = {}) => ({
    ...pending(questions),
    id: `head-${++n}`,
    ...over,
  });

  it("keeps two buttons, ⋯ and close, with the menu's words in the title, and no answer-as-recommended", () => {
    mount(
      <ChoiceCard
        card={card([{ question: "어느 쪽?", options: [rec("a", "첫째")] }], { resurfaced: true })}
        agents={[]}
        asker={null}
        onAnswer={vi.fn()}
        onSnooze={vi.fn()}
        onHandOff={vi.fn()}
      />,
    );
    const tools = [...host!.querySelectorAll<HTMLElement>(".choice-tools > *")];
    expect(tools.map((el) => el.title)).toEqual(["미뤘던 질문", "더 보기 메뉴", "선택지 닫기"]);
    expect(host!.querySelector(".choice-rec-btn")).toBeNull();
    click(".choice-more");
    expect([...document.querySelectorAll(".snooze-row")].map((el) => el.textContent)).toEqual([
      "다른 봇에게 넘기기",
      "나중에 다시 묻기",
    ]);
  });

  it("has no ⋯ when there is nothing to put in it", () => {
    mount(<ChoiceCard card={card([{ question: "어느 쪽?", options: [rec("a", "첫째")] }])} agents={[]} asker={null} onAnswer={vi.fn()} />);
    expect(host!.querySelector(".choice-more")).toBeNull();
    expect(host!.querySelector(".choice-x")).not.toBeNull();
  });

  it("sends a single pick at once, with no send button", () => {
    const onAnswer = vi.fn();
    mount(<ChoiceCard card={card([{ question: "어느 쪽?", options: [rec("a", "첫째"), { id: "b", label: "둘째" }] }])} agents={[]} asker={null} onAnswer={onAnswer} />);
    expect(host!.querySelector(".choice-submit")).toBeNull();
    expect(host!.querySelector(".choice-foot")).toBeNull();
    click(".choice-option:nth-child(2)");
    expect(onAnswer).toHaveBeenCalledTimes(1);
    expect(onAnswer.mock.calls[0][0]).toEqual([["b"]]);
  });

  it("sends the words typed on the direct line with its arrow, or Enter", () => {
    const onAnswer = vi.fn();
    mount(<ChoiceCard card={card([{ question: "어느 쪽?", options: [rec("a", "첫째")] }])} agents={[]} asker={null} onAnswer={onAnswer} />);
    expect(host!.querySelector<HTMLButtonElement>(".choice-direct-send")!.disabled).toBe(true);
    act(() => {
      const box = host!.querySelector<HTMLElement>(".choice-other-input")!;
      box.focus();
      box.textContent = "다른 방법";
      box.dispatchEvent(new InputEvent("input", { bubbles: true }));
    });
    click(".choice-direct-send");
    expect(onAnswer).toHaveBeenCalledTimes(1);
    expect(onAnswer.mock.calls[0][0]).toEqual([[]]);
    expect(onAnswer.mock.calls[0][2]).toEqual(["다른 방법"]);
  });

  it("keeps 보내기 on a multi question, and does not send on a pick", () => {
    const onAnswer = vi.fn();
    mount(<ChoiceCard card={card([{ question: "무엇?", multi: true, options: [rec("a", "가"), { id: "b", label: "나" }] }])} agents={[]} asker={null} onAnswer={onAnswer} />);
    click(".choice-option:nth-child(1)");
    expect(onAnswer).not.toHaveBeenCalled();
    click(".choice-submit");
    expect(onAnswer.mock.calls[0][0]).toEqual([["a"]]);
  });

  it("shows what is left inside 보내기, with no line of its own", () => {
    mount(
      <ChoiceCard
        card={card([{ question: "무엇?", multi: true, options: [{ id: "a", label: "가" }], fields: [{ id: "m", label: "메모", value: "", optional: false }] }])}
        agents={[]}
        asker={null}
        onAnswer={vi.fn()}
      />,
    );
    expect(host!.querySelector(".choice-submit .choice-left")?.textContent).toBe("1개의 질문이 남았어요.");
    expect(host!.querySelectorAll(".choice-left")).toHaveLength(1);
  });

  it("counts the questions left, not the empty fields", () => {
    const two = (id: string) => [
      { id: id + "-a", label: "하나", value: "", optional: false },
      { id: id + "-b", label: "둘", value: "", optional: false },
    ];
    mount(
      <ChoiceCard
        card={card([{ question: "무엇?", options: [], fields: two("x") }, { question: "언제?", options: [], fields: two("y") }])}
        agents={[]}
        asker={null}
        onAnswer={vi.fn()}
      />,
    );
    // The send button waits on the review page, after both questions.
    click(".choice-step.is-next");
    click(".choice-step.is-next");
    expect(host!.querySelector(".choice-left")?.textContent).toBe("2개의 질문이 남았어요.");
  });
});

describe("a text box beside the options", () => {
  let n = 0;
  const card = (field: Record<string, unknown>): ChoiceCardData => ({
    ...pending([
      {
        question: "어느 쪽?",
        options: [{ id: "a", label: "이대로" }, { id: "b", label: "고칠 점 있음" }],
        fields: [{ id: "note", label: "고칠 점", ...field }],
      },
    ]),
    id: `free-${++n}`,
  });
  const write = (value: string) => {
    const box = host!.querySelector<HTMLTextAreaElement>(".choice-free textarea")!;
    const set = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!;
    act(() => {
      set.call(box, value);
      box.dispatchEvent(new Event("input", { bubbles: true }));
    });
  };

  it("sits under the options in place of 직접 입력, and takes the files", () => {
    const spy = watchFileInput();
    mount(<ChoiceCard card={card({ kind: "long" })} agents={[]} asker={null} onAnswer={() => {}} />);
    expect(host!.querySelector(".choice-direct")).toBeNull();
    const list = host!.querySelector(".choice-list")!;
    const box = host!.querySelector(".choice-fields")!;
    expect(list.compareDocumentPosition(box) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    click(".choice-free .choice-attach");
    expect(spy).toHaveBeenCalledTimes(1);
  });

  it("answers the question with words alone, no option picked", () => {
    const onAnswer = vi.fn();
    mount(<ChoiceCard card={card({ kind: "long" })} agents={[]} asker={null} onAnswer={onAnswer} />);
    write("파일 목록은 빼 주세요");
    click(".choice-submit");
    expect(onAnswer).toHaveBeenCalledTimes(1);
    expect(onAnswer.mock.calls[0][0]).toEqual([[]]);
    expect(onAnswer.mock.calls[0][1]).toEqual([["파일 목록은 빼 주세요"]]);
  });

  it("is where a slash goes", () => {
    mount(<ChoiceCard card={card({})} agents={[]} asker={null} onAnswer={() => {}} />);
    act(() => {
      host!.querySelector(".choice-card")!.dispatchEvent(new KeyboardEvent("keydown", { code: "Slash", key: "/", bubbles: true, cancelable: true }));
    });
    expect(document.activeElement?.closest(".choice-free")).not.toBeNull();
  });

  it("leaves 직접 입력 where the box cannot hold a free answer", () => {
    for (const field of [{ kind: "date" }, { kind: "number" }, { secret: true }]) {
      mount(<ChoiceCard card={card(field)} agents={[]} asker={null} onAnswer={() => {}} />);
      expect(host!.querySelector(".choice-direct"), JSON.stringify(field)).not.toBeNull();
      expect(host!.querySelector(".choice-free")).toBeNull();
      act(() => root?.unmount());
      host?.remove();
    }
  });
});

describe("a question asked for another bot's work", () => {
  const bots = [
    { id: "lead", name: "설계자" },
    { id: "dev", name: "개발자" },
  ] as unknown as Parameters<typeof ChoiceCard>[0]["agents"];
  const card = (over: Partial<ChoiceCardData> = {}): ChoiceCardData => ({
    id: "route-1",
    state: "pending",
    title: "배포 순서 정하기",
    questions: [{ question: "어느 쪽부터 할까요?", options: [{ id: "a", label: "서버" }, { id: "b", label: "앱" }] }],
    handed_to: "lead",
    routed: { to: "lead" },
    ...over,
  });
  const line = () => host!.querySelector(".route-line")?.textContent || "";

  it("shows one line where it went, not a card to answer", () => {
    mount(<ChoiceCard card={card()} agents={bots} asker="dev" onAnswer={vi.fn()} />);
    expect(line()).toContain("설계자에게 물었어요.");
    expect(line()).toContain("배포 순서 정하기");
    expect(host!.querySelector(".choice-card")).toBeNull();
    expect(host!.querySelector(".choice-option")).toBeNull();
  });

  it("says when the lead put it to the user, and how it ended", () => {
    mount(<ChoiceCard card={card({ routed: { to: "lead", copy: "copy-1" } })} agents={bots} asker="dev" />);
    expect(line()).toContain("설계자의 채팅에서 사용자에게 물어요.");
    act(() => root?.render(<ChoiceCard card={card({ state: "answered", answered_by: "lead" })} agents={bots} asker="dev" />));
    expect(line()).toContain("설계자가 답했어요.");
    act(() => root?.render(<ChoiceCard card={card({ state: "answered" })} agents={bots} asker="dev" />));
    expect(line()).toContain("사용자가 답했어요.");
    act(() => root?.render(<ChoiceCard card={card({ state: "closed", closed_by_bot: { reason: "다른 길" } })} agents={bots} asker="dev" />));
    expect(line()).toContain("질문을 취소했어요.");
  });

  it("is a card again once the lead sent it back", () => {
    mount(<ChoiceCard card={card({ routed: undefined, handed_to: undefined, declined: { by: "lead", reason: "모르겠어요" } })} agents={bots} asker="dev" onAnswer={vi.fn()} />);
    expect(host!.querySelector(".route-line")).toBeNull();
    expect(host!.querySelector(".choice-card")).not.toBeNull();
  });

  it("tags the user's copy in the lead's chat with whose question it is", () => {
    mount(
      <ChoiceCard
        card={card({ id: "copy-1", routed: undefined, handed_to: undefined, for_bot: { bot: "dev", card: "route-1" } })}
        agents={bots}
        asker="lead"
        onAnswer={vi.fn()}
      />,
    );
    expect(host!.querySelector(".route-tag")?.textContent).toContain("개발자의 질문");
    expect(host!.querySelector(".choice-card")).not.toBeNull();
    expect(host!.querySelector(".choice-option")).not.toBeNull();
  });
});
