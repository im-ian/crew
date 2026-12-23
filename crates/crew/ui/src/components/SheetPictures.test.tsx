/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import { MOBILE_QUERY } from "../mobile";
import { COMPACT_STRIP, LIST_ROOM, pictureLayout, SIDE_QUERY, stripFits } from "../selectPictures";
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
function screen(...yes: string[]) {
  window.matchMedia = ((query: string) => ({
    matches: yes.includes(query),
    media: query,
    addEventListener() {},
    removeEventListener() {},
  })) as unknown as typeof window.matchMedia;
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
    expect($(".select-split")).toBeNull();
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
    const split = $(".select-split")!;
    expect(split.firstElementChild?.classList.contains("is-side")).toBe(true);
    expect(split.querySelector(".select-col .select-list")).not.toBeNull();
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
    expect($(".sheet-pictures-note")?.textContent).toBe("그림 1장누르면 크게 볼 수 있어요");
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

  it("puts the small row away when it would leave the list no room", () => {
    // 390x664 with the keyboard up: 364px of sheet, about 270 of it fixed.
    expect(stripFits(364, 270)).toBe(false);
    // 390x844: 508px.
    expect(stripFits(508, 270)).toBe(true);
    expect(stripFits(270 + COMPACT_STRIP + LIST_ROOM, 270)).toBe(true);
    expect(stripFits(270 + COMPACT_STRIP + LIST_ROOM - 1, 270)).toBe(false);
    // A sheet with no height limit known is not judged.
    expect(stripFits(0, 270)).toBe(true);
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
  });
});
