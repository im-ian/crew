/**
 * @vitest-environment happy-dom
 */
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import { MOBILE_QUERY } from "../mobile";
import { COMPACT_STRIP, FULL_STRIP, LIST_ROOM, pictureLayout, SIDE_QUERY, stripSize } from "../selectPictures";
import type { ChoiceCard as ChoiceCardData, ChoiceImage } from "../types";
import { ChoiceCard } from "./ChatThread";
import { MediaPreview } from "./MediaPreview";
import { SelectSheet, type SheetOption } from "./SelectSheet";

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

/** Which of the queries the window answers yes to. */
let answers: string[] = [];
const listeners = new Set<() => void>();
function screen(...yes: string[]) {
  answers = yes;
  window.matchMedia = ((query: string) => ({
    get matches() {
      return answers.includes(query);
    },
    media: query,
    addEventListener: (_: string, fn: () => void) => listeners.add(fn),
    removeEventListener: (_: string, fn: () => void) => listeners.delete(fn),
  })) as unknown as typeof window.matchMedia;
}
/** The window changes size under an open sheet. */
function resize(...yes: string[]) {
  answers = yes;
  act(() => listeners.forEach((fn) => fn()));
}
const phone = () => screen(MOBILE_QUERY);
const narrow = () => screen();
const roomy = () => screen(SIDE_QUERY);

let root: Root | undefined;
let host: HTMLDivElement | undefined;

function mount(node: ReactNode) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(node));
}

beforeEach(roomy);
afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
  document.documentElement.className = "";
  listeners.clear();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const click = (el: Element | null | undefined) => {
  if (!el) throw new Error("nothing to click");
  act(() => {
    (el as HTMLElement).click();
  });
};
const $ = <T extends Element = HTMLElement>(s: string) => document.querySelector<T>(s);
const $$ = (s: string) => [...document.querySelectorAll<HTMLElement>(s)];

const pic = (n: number, w = 600, h = 800): ChoiceImage => ({ path: `/h/asks/1/${n}.png`, w, h });
const broken: ChoiceImage = { url: "https://x.example/c.png", error: "HTTP 404" };
const options: SheetOption[] = Array.from({ length: 9 }, (_, i) => ({
  value: `o${i}`,
  label: `모양 ${i}`,
  badge: String.fromCharCode(65 + i),
}));

function sheet(images: ChoiceImage[] | null, onOpen: (i: number) => void = () => {}) {
  return (
    <SelectSheet
      open
      choice
      multi
      title="어떤 모양을 넣을까요?"
      options={options}
      value=""
      picked={[]}
      onChange={() => {}}
      onPickMany={() => {}}
      onClose={() => {}}
      pictures={images ? { images, pending: true, onOpen } : undefined}
    />
  );
}

describe("a question's pictures in its choice sheet", () => {
  it("is as it was for a question without pictures", () => {
    mount(sheet(null));
    expect($(".sheet-pictures")).toBeNull();
    expect($(".dialog")?.className).not.toMatch(/has-side|has-wide/);
  });

  it("is a row above the search on a phone, and a press opens the right picture", () => {
    phone();
    const open = vi.fn();
    mount(sheet([pic(1), broken, pic(2)], open));
    const strip = $(".sheet-pictures.is-strip")!;
    expect(strip.querySelectorAll(".choice-media")).toHaveLength(3);
    // The one that could not be fetched reads as on the card, with its link.
    expect(strip.querySelector(".choice-media.is-broken a")?.getAttribute("href")).toBe("https://x.example/c.png");
    // Above the search, under the lede, and 모두 선택 stays on the lede.
    expect(strip.previousElementSibling?.className).toBe("select-lede");
    expect(strip.nextElementSibling?.className).toBe("select-search-box");
    expect($(".select-lede .choice-all")).not.toBeNull();
    // The second good picture is the second the big view has.
    click(strip.querySelectorAll("button.choice-media")[1]);
    expect(open).toHaveBeenCalledWith(1);
  });

  it("is beside the list in a wide window, stepped by arrows and small pictures", () => {
    const open = vi.fn();
    mount(sheet([pic(1), pic(2), pic(3)], open));
    expect($(".dialog")?.classList.contains("has-side")).toBe(true);
    expect($(".dialog > .sheet-pictures.is-side")).not.toBeNull();
    expect($(".dialog > .select-list")).not.toBeNull();
    const shown = () => $(".sheet-picture-stage img")?.getAttribute("src");
    const count = () => $(".sheet-picture-stage .choice-count")?.textContent;
    expect([shown(), count()]).toEqual(["asset://localhost/h/asks/1/1.png", "1/3"]);
    expect($<HTMLButtonElement>(".sheet-picture-step.is-prev")?.disabled).toBe(true);
    click($(".sheet-picture-step.is-next"));
    expect([shown(), count()]).toEqual(["asset://localhost/h/asks/1/2.png", "2/3"]);
    click($$(".sheet-picture-thumb")[2]);
    expect(count()).toBe("3/3");
    expect($$(".sheet-picture-thumb")[2].getAttribute("aria-pressed")).toBe("true");
    expect($<HTMLButtonElement>(".sheet-picture-step.is-next")?.disabled).toBe(true);
    click($(".sheet-picture-stage button.choice-media"));
    expect(open).toHaveBeenCalledWith(2);
  });

  it("has no arrows or small pictures for one picture, and is a row where nothing fits beside", () => {
    mount(sheet([pic(1)]));
    expect($(".sheet-picture-step")).toBeNull();
    expect($(".sheet-picture-thumbs")).toBeNull();
    act(() => root?.unmount());
    document.body.innerHTML = "";
    narrow();
    mount(sheet([pic(1), pic(2)]));
    expect($(".sheet-pictures.is-strip")).not.toBeNull();
    expect($(".dialog")?.className).not.toMatch(/has-side|has-wide/);
  });

  it("puts a single wide picture across the top, and a tall one beside its words on a phone", () => {
    mount(sheet([pic(1, 1600, 500)]));
    expect($(".dialog")?.classList.contains("has-wide")).toBe(true);
    expect($(".sheet-pictures.is-wide.is-broad")).not.toBeNull();
    expect($(".sheet-pictures-note")).toBeNull();
    act(() => root?.unmount());
    document.body.innerHTML = "";
    phone();
    mount(sheet([pic(1, 1600, 500)]));
    expect($(".sheet-pictures.is-strip.is-broad")).not.toBeNull();
    act(() => root?.unmount());
    document.body.innerHTML = "";
    mount(sheet([pic(1, 500, 1600)]));
    expect($(".sheet-pictures-note")?.textContent).toBe("그림 1장누르면 크게 볼 수 있어요.");
  });

  it("gets small while the phone's keyboard is up, and back when it goes", async () => {
    phone();
    mount(sheet([pic(1), pic(2)]));
    expect($(".sheet-pictures")?.classList.contains("is-compact")).toBe(false);
    await act(async () => {
      document.documentElement.classList.add("kb-open");
    });
    expect($(".sheet-pictures")?.classList.contains("is-compact")).toBe(true);
    await act(async () => {
      document.documentElement.classList.remove("kb-open");
    });
    expect($(".sheet-pictures")?.classList.contains("is-compact")).toBe(false);
  });

  it("chooses the layout by the screen and the pictures", () => {
    expect(pictureLayout([pic(1)], true, true)).toBe("strip");
    expect(pictureLayout([pic(1, 1600, 500)], false, false)).toBe("wide");
    expect(pictureLayout([pic(1, 1600, 500), pic(2)], false, true)).toBe("side");
    expect(pictureLayout([pic(1)], false, false)).toBe("strip");
    // A picture whose size is unknown is not taken for a wide one.
    expect(pictureLayout([{ path: "/a.png" }], false, true)).toBe("side");
  });

  it("shrinks the row, then puts it away, as the list runs out of room", () => {
    expect(stripSize(FULL_STRIP + LIST_ROOM, false)).toBe("full");
    expect(stripSize(FULL_STRIP + LIST_ROOM - 1, false)).toBe("compact");
    expect(stripSize(COMPACT_STRIP + LIST_ROOM - 1, false)).toBe("hidden");
    // The keyboard gets the small one at most.
    expect(stripSize(500, true)).toBe("compact");
    expect(stripSize(94, true)).toBe("hidden");
    // Where the height cannot be told, the strip is as the keyboard says.
    expect(stripSize(null, false)).toBe("full");
    expect(stripSize(null, true)).toBe("compact");
  });

  it("closes only the big view on Escape, leaving the sheet as it was", () => {
    const shut = vi.fn();
    const view = vi.fn();
    mount(
      <>
        <SelectSheet open choice multi title="질문" options={options} value="" picked={["o1"]} onChange={() => {}} onClose={shut} pictures={{ images: [pic(1)], pending: true, onOpen: () => {} }} />
        <MediaPreview shots={[{ src: "asset://localhost/a.png", alt: "a", kind: "image", path: "/a.png" }]} start={0} onClose={view} />
      </>,
    );
    act(() => {
      document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    });
    expect(view).toHaveBeenCalledTimes(1);
    expect(shut).not.toHaveBeenCalled();
  });
});

/** A sheet at most `max` tall whose head, lede, search and foot take what a phone's do. */
function layoutOf(max: number) {
  const heights: Record<string, number> = { "dialog-head": 56, "select-lede": 24, "select-search-box": 56, "select-foot": 70 };
  vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockImplementation(function (this: HTMLElement) {
    return Object.entries(heights).find(([name]) => this.classList.contains(name))?.[1] ?? 0;
  });
  vi.stubGlobal("getComputedStyle", (el: Element) => ({
    maxHeight: el.classList.contains("dialog") ? `${max}px` : "",
    paddingTop: el.classList.contains("dialog") ? "12px" : "0px",
    paddingBottom: el.classList.contains("dialog") ? "16px" : "0px",
    marginTop: "0px",
    marginBottom: "0px",
  }));
}

describe("the fixes from review", () => {
  it("makes the row small on a short screen without any keyboard, and puts it away where even that leaves no list", () => {
    phone();
    // A phone on its side, 390px tall: 234 is fixed, 148 is left for the row and the list.
    layoutOf(382);
    mount(sheet([pic(1), pic(2)]));
    expect($(".sheet-pictures")?.classList.contains("is-compact")).toBe(false);
    expect($<HTMLElement>(".sheet-pictures")?.hidden).toBe(true);
    act(() => root?.unmount());
    document.body.innerHTML = "";
    // 430px tall: the small row and a list of a row and a half.
    layoutOf(420);
    mount(sheet([pic(1), pic(2)]));
    expect($(".sheet-pictures")?.classList.contains("is-compact")).toBe(true);
    expect($<HTMLElement>(".sheet-pictures")?.hidden).toBe(false);
    act(() => root?.unmount());
    document.body.innerHTML = "";
    // A tall phone keeps it whole.
    layoutOf(836);
    mount(sheet([pic(1), pic(2)]));
    expect($(".sheet-pictures")?.classList.contains("is-compact")).toBe(false);
    expect($<HTMLElement>(".sheet-pictures")?.hidden).toBe(false);
  });

  it("does not shut the sheet on an Escape typed while its big view is up", () => {
    const shut = vi.fn();
    mount(
      <SelectSheet open choice multi title="질문" options={options} value="" picked={[]} onChange={() => {}} onClose={shut} pictures={{ images: [pic(1)], pending: true, onOpen: () => {}, viewing: true }} />,
    );
    const note = document.createElement("textarea");
    document.body.appendChild(note);
    act(() => {
      note.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    });
    expect(shut).not.toHaveBeenCalled();
  });

  it("keeps the foot and the search where they are beside the pictures", () => {
    mount(sheet([pic(1), pic(2)]));
    // The foot's line and space are its rule on the sheet's own child.
    expect($(".dialog > .select-foot")).not.toBeNull();
    expect($(".dialog > .select-search-box")).not.toBeNull();
  });

  it("keeps the search field and the list when the window crosses the side layout's width", () => {
    mount(sheet([pic(1), pic(2)]));
    const search = $<HTMLInputElement>(".select-search")!;
    const list = $<HTMLElement>(".select-list")!;
    act(() => search.focus());
    list.scrollTop = 120;
    resize();
    expect($(".dialog")?.classList.contains("has-side")).toBe(false);
    expect($(".select-search")).toBe(search);
    expect($(".select-list")).toBe(list);
    expect(document.activeElement).toBe(search);
    expect(list.scrollTop).toBe(120);
    resize(SIDE_QUERY);
    expect($(".dialog")?.classList.contains("has-side")).toBe(true);
    expect($(".select-search")).toBe(search);
  });

  it("lays the search box and the pictures over 모두 선택's wider press area", () => {
    const css = readFileSync(resolve(__dirname, "../styles.css"), "utf8");
    const over = /\.select-sheet\.is-choice > :is\(\.sheet-pictures, \.select-search-box\) \{[^}]*position: relative;[^}]*z-index: 2;/;
    expect(css).toMatch(over);
    // Above the 1 the press area has.
    expect(css).toMatch(/\.select-lede \.choice-all \{ position: relative; z-index: 1; \}/);
  });
});

describe("a question card with many options and pictures", () => {
  const card: ChoiceCardData = {
    id: "ask-p",
    state: "pending",
    questions: [
      {
        question: "어떤 모양을 넣을까요?",
        multi: true,
        images: [pic(1), pic(2)],
        options: Array.from({ length: 9 }, (_, i) => ({ id: `o${i}`, label: `모양 ${i}` })),
      },
    ],
  };

  it("shows them in the sheet, opens the card's big view over it, and keeps the picks", () => {
    mount(<ChoiceCard card={card} agents={[]} asker={null} onAnswer={() => {}} />);
    click($(".answer-trigger"));
    expect($(".select-sheet .sheet-pictures")).not.toBeNull();
    click($$(".select-sheet .select-row")[2]);
    click($(".sheet-picture-stage button.choice-media"));
    expect($(".img-preview")).not.toBeNull();
    expect($(".img-preview img")?.getAttribute("src")).toContain("1.png");
    // The sheet steps aside: on a phone it would lie over the big view.
    expect($(".select-sheet")?.classList.contains("is-behind")).toBe(true);
    act(() => {
      document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    });
    expect($(".img-preview")).toBeNull();
    expect($(".select-sheet")).not.toBeNull();
    expect($(".select-sheet")?.classList.contains("is-behind")).toBe(false);
    expect($$(".select-sheet .select-row.on")).toHaveLength(1);
    expect($(".answer-trigger-value")?.textContent).toBe("선택지 9개 중 1개 선택");
    expect($$(".answer-chip")).toHaveLength(1);
  });

  it("counts the same on the card and in the sheet after the picture closes", () => {
    mount(<ChoiceCard card={{ ...card, id: "ask-count" }} agents={[]} asker={null} onAnswer={() => {}} />);
    click($(".answer-trigger"));
    click($$(".select-sheet .select-row")[1]);
    click($$(".select-sheet .select-row")[4]);
    expect($$(".select-sheet .select-row.on").map((el) => el.textContent)).toEqual(["B모양 1", "E모양 4"]);
    click($(".sheet-picture-stage button.choice-media"));
    // A question's own picture is not an option, so it offers no pick.
    expect($(".img-preview-pick")).toBeNull();
    expect($$(".select-sheet .select-row.on")).toHaveLength(2);
    click($(".img-preview-close"));
    expect($(".img-preview")).toBeNull();
    expect($$(".select-sheet .select-row.on").map((el) => el.textContent)).toEqual(["B모양 1", "E모양 4"]);
    expect($(".select-foot .primary")?.textContent).toBe("2개 선택 · 완료");
    expect($(".answer-trigger-value")?.textContent).toBe("선택지 9개 중 2개 선택");
    expect($$(".answer-chip")).toHaveLength(2);
  });
});

describe("picking from an option's picture", () => {
  const img = (n: number): ChoiceImage => ({ path: `/h/asks/1/${n}.png`, w: 800, h: 500 });

  it("toggles several from the card and leaves the picture open", () => {
    const card: ChoiceCardData = {
      id: "ask-toggle",
      state: "pending",
      questions: [
        {
          question: "어느 쪽?",
          multi: true,
          images: [img(0)],
          options: [
            { id: "a", label: "왼쪽", description: "강남", image: img(1) },
            { id: "b", label: "오른쪽", description: "바다", image: img(2) },
          ],
        },
      ],
    };
    mount(<ChoiceCard card={card} agents={[]} asker={null} onAnswer={() => {}} />);
    click($("button.choice-media"));
    expect($(".img-preview-pick")).toBeNull();
    click($(".img-preview-edge.is-next"));
    const pick = () => $(".img-preview-pick")!;
    expect(pick().textContent).toBe("선택하기");
    expect(pick().getAttribute("aria-pressed")).toBe("false");
    click(pick());
    expect($(".img-preview")).not.toBeNull();
    expect(pick().textContent).toBe("선택됨");
    expect(pick().getAttribute("aria-pressed")).toBe("true");
    expect(pick().classList.contains("is-on")).toBe(true);
    click(pick());
    expect(pick().textContent).toBe("선택하기");
    click(pick());
    click($(".img-preview-edge.is-next"));
    expect(pick().textContent).toBe("선택하기");
    expect(pick().getAttribute("aria-pressed")).toBe("false");
    click(pick());
    click($(".img-preview-edge.is-prev"));
    expect(pick().textContent).toBe("선택됨");
    click($(".img-preview-close"));
    expect($(".img-preview")).toBeNull();
    expect($$(".choice-option.is-on")).toHaveLength(2);
  });

  it("still closes one pick, with the same words", () => {
    const onAnswer = vi.fn();
    const card: ChoiceCardData = {
      id: "ask-one",
      state: "pending",
      questions: [
        {
          question: "어느 쪽?",
          options: [
            { id: "a", label: "왼쪽", description: "강남", image: img(1) },
            { id: "b", label: "오른쪽", image: img(2) },
          ],
        },
      ],
    };
    mount(<ChoiceCard card={card} agents={[]} asker={null} onAnswer={onAnswer} />);
    click($(".choice-thumb"));
    const pick = $(".img-preview-pick")!;
    expect(pick.textContent).toBe("이걸로 고르기");
    expect(pick.hasAttribute("aria-pressed")).toBe(false);
    click(pick);
    expect($(".img-preview")).toBeNull();
    expect(onAnswer).toHaveBeenCalledTimes(1);
    expect(onAnswer.mock.calls[0][0][0]).toEqual(["a"]);
  });
});
