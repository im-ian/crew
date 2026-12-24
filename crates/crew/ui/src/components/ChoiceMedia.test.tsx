/**
 * @vitest-environment happy-dom
 */
import { act, useState, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { ChoiceQuestion } from "../types";
import { AnswerImages, ChoiceImages, ChoiceThumb, FileChip, questionShots } from "./ChoiceMedia";
import { MediaPreview } from "./MediaPreview";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string, args?: { paths?: string[] }) =>
    cmd === "file_states" ? (args?.paths ?? []).map((p) => (p.includes("gone") ? "missing" : "exists")) : null,
  ),
  convertFileSrc: (path: string) => `asset://localhost${encodeURI(path)}`,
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

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
});

const q: ChoiceQuestion = {
  question: "숙소",
  images: [{ path: "/h/uploads/asks/1/1.png", w: 960, h: 540 }],
  options: [
    { id: "A", label: "사월 호텔", description: "강남", image: { path: "/h/uploads/asks/1/2.jpg" } },
    { id: "B", label: "단색" },
    { id: "C", label: "웹", image: { url: "https://x.example/c.png", error: "HTTP 404" } },
  ],
};

describe("pictures on a question card", () => {
  it("steps through the question's picture, then each option's, and knows whose", () => {
    const { shots, ids } = questionShots(q, (i) => ({ title: q.options[i].label, sub: q.options[i].description || "" }));
    expect(ids).toEqual([null, "A"]);
    expect(shots[1]).toMatchObject({ alt: "사월 호텔", caption: "강남", src: "asset://localhost/h/uploads/asks/1/2.jpg" });
  });

  it("draws an option's picture only as an img, and opens it without picking the row", () => {
    const open = vi.fn();
    const pick = vi.fn();
    mount(
      <button type="button" onClick={pick}>
        <ChoiceThumb img={q.options[0].image} badge="A" pending onOpen={open} />
      </button>,
    );
    const thumb = host!.querySelector(".choice-thumb")!;
    expect(thumb.querySelector("img")?.getAttribute("src")).toBe("asset://localhost/h/uploads/asks/1/2.jpg");
    expect(host!.querySelector("object, iframe, embed, svg image")).toBeNull();
    act(() => (thumb as HTMLElement).click());
    expect(open).toHaveBeenCalledTimes(1);
    expect(pick).not.toHaveBeenCalled();
  });

  it("holds the letter for an option without a picture, and a quiet tile for one that failed", () => {
    mount(
      <>
        <ChoiceThumb img={null} badge="B" pending />
        <ChoiceThumb img={q.options[2].image} badge="C" pending />
      </>,
    );
    expect(host!.querySelector(".choice-thumb.is-none .choice-badge")?.textContent).toBe("B");
    expect(host!.querySelector(".choice-thumb.is-broken")?.getAttribute("title")).toBe("이미지를 불러오지 못했어요.");
  });

  it("says a done card's picture was cleared when its copy is gone", () => {
    mount(<ChoiceImages images={[{ path: "/h/uploads/asks/1/1.png" }]} pending={false} onOpen={() => {}} />);
    act(() => {
      host!.querySelector("img")!.dispatchEvent(new Event("error"));
    });
    expect(host!.querySelector(".choice-media.is-broken")?.textContent).toContain("이미지 삭제됨");
  });

  it("links a picture from the web that could not be fetched", () => {
    mount(<ChoiceImages images={[{ url: "https://x.example/a.png", error: "HTTP 404" }]} pending onOpen={() => {}} />);
    const a = host!.querySelector("a.choice-media-link")!;
    expect(a.getAttribute("href")).toBe("https://x.example/a.png");
    expect(a.getAttribute("rel")).toContain("noopener");
  });

  it("slides several pictures and counts them", () => {
    const open = vi.fn();
    mount(
      <ChoiceImages
        images={[{ path: "/a.png" }, { url: "https://x.example/b.png", error: "x" }, { path: "/c.png" }]}
        pending
        onOpen={open}
      />,
    );
    expect(host!.querySelector(".choice-gallery")).not.toBeNull();
    expect([...host!.querySelectorAll(".choice-count")].map((c) => c.textContent)).toEqual(["1/3", "3/3"]);
    // The third picture is the second the big view can show.
    act(() => (host!.querySelectorAll("button.choice-media")[1] as HTMLElement).click());
    expect(open).toHaveBeenCalledWith(1);
  });

  it("picks from the big view, only for a picture of an option", () => {
    const onPick = vi.fn();
    const onClose = vi.fn();
    const shots = [
      { src: "/q.png", alt: "숙소", kind: "image" as const },
      { src: "/a.png", alt: "A · 사월 호텔", caption: "강남", kind: "image" as const },
    ];
    const ids = [null, "A"];
    mount(<MediaPreview shots={shots} start={1} onClose={onClose} pick={{ label: "이걸로 고르기", can: (i) => ids[i] != null, onPick }} />);
    expect(document.querySelector(".img-preview-name")?.textContent).toBe("A · 사월 호텔");
    expect(document.querySelector(".img-preview-foot p")?.textContent).toBe("강남");
    act(() => (document.querySelector(".img-preview-pick") as HTMLElement).click());
    expect(onPick).toHaveBeenCalledWith(1);
    expect(onClose).toHaveBeenCalled();
    expect(document.querySelector(".img-preview-pick")?.hasAttribute("aria-pressed")).toBe(false);
  });

  it("toggles a multi pick without closing, and the next picture has its own state", () => {
    const onClose = vi.fn();
    const ids = [null, "A", "B"];
    const shots = [
      { src: "/q.png", alt: "숙소", kind: "image" as const },
      { src: "/a.png", alt: "A · 사월 호텔", caption: "강남", kind: "image" as const },
      { src: "/b.png", alt: "B · 단색", caption: "바다", kind: "image" as const },
    ];
    function Harness() {
      const [on, setOn] = useState<string[]>([]);
      return (
        <MediaPreview
          shots={shots}
          start={1}
          onClose={onClose}
          pick={{
            label: "선택하기",
            onLabel: "선택됨",
            can: (i) => ids[i] != null,
            pressed: (i) => {
              const id = ids[i];
              return !!id && on.includes(id);
            },
            onPick: (i) => {
              const id = ids[i];
              if (!id) return;
              setOn((prev) => (prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id]));
            },
          }}
        />
      );
    }
    mount(<Harness />);
    const pick = () => document.querySelector(".img-preview-pick") as HTMLButtonElement;
    expect(pick().textContent).toBe("선택하기");
    expect(pick().getAttribute("aria-pressed")).toBe("false");
    expect(pick().classList.contains("is-on")).toBe(false);
    act(() => pick().click());
    expect(onClose).not.toHaveBeenCalled();
    expect(pick().textContent).toBe("선택됨");
    expect(pick().getAttribute("aria-pressed")).toBe("true");
    expect(pick().classList.contains("is-on")).toBe(true);
    expect(pick().querySelector("svg")).not.toBeNull();
    act(() => pick().click());
    expect(pick().textContent).toBe("선택하기");
    expect(pick().getAttribute("aria-pressed")).toBe("false");
    act(() => pick().click());
    act(() => (document.querySelector(".img-preview-edge.is-next") as HTMLElement).click());
    expect(document.querySelector(".img-preview-name")?.textContent).toBe("B · 단색");
    expect(pick().textContent).toBe("선택하기");
    expect(pick().getAttribute("aria-pressed")).toBe("false");
    act(() => pick().click());
    act(() => (document.querySelector(".img-preview-edge.is-prev") as HTMLElement).click());
    expect(pick().textContent).toBe("선택됨");
    expect(onClose).not.toHaveBeenCalled();
  });

  it("keeps the photos an answer came with, small, and opens them big", () => {
    mount(<AnswerImages images={[{ path: "/h/uploads/asks/2/1.png" }, { path: "" }]} />);
    const tiles = host!.querySelectorAll(".choice-answer-photo");
    expect(tiles).toHaveLength(2);
    expect(tiles[0].querySelector("img")?.getAttribute("src")).toBe("asset://localhost/h/uploads/asks/2/1.png");
    expect(tiles[1].classList.contains("is-broken")).toBe(true);
    act(() => (tiles[0] as HTMLElement).click());
    expect(document.querySelector(".img-preview img")?.getAttribute("src")).toBe("asset://localhost/h/uploads/asks/2/1.png");
  });

  it("shows a file that is not a picture as a chip that opens it", () => {
    const open = vi.fn();
    const remove = vi.fn();
    mount(<FileChip name="보고서.pdf" size={1.25 * 1024 * 1024} onOpen={open} onRemove={remove} />);
    expect(host!.querySelector(".attach-file")?.textContent).toBe("PDF");
    expect(host!.querySelector(".choice-file-size")?.textContent).toBe("1.3 MB");
    act(() => (host!.querySelector(".choice-file-open") as HTMLElement).click());
    act(() => (host!.querySelector(".attach-remove") as HTMLElement).click());
    expect(open).toHaveBeenCalledTimes(1);
    expect(remove).toHaveBeenCalledTimes(1);
  });

  it("keeps an answer's files as chips, and says when one was cleared", async () => {
    const open = vi.fn();
    mount(
      <AnswerImages
        images={[
          { path: "/h/uploads/asks/3/1-a.pdf", file: true, name: "a.pdf", size: 2048 },
          { path: "/h/uploads/asks/3/gone/2-b.zip", file: true, name: "b.zip", size: 10 },
        ]}
        onOpenFile={open}
      />,
    );
    await act(async () => {
      await new Promise((r) => setTimeout(r, 0));
    });
    const chips = host!.querySelectorAll(".choice-file-chip");
    expect(chips).toHaveLength(2);
    expect(chips[1].classList.contains("is-gone")).toBe(true);
    expect(chips[1].querySelector(".choice-file-size")?.textContent).toBe("삭제됨");
    act(() => (chips[0].querySelector(".choice-file-open") as HTMLElement).click());
    expect(open).toHaveBeenCalledWith("/h/uploads/asks/3/1-a.pdf");
    expect(host!.querySelectorAll(".choice-answer-photo")).toHaveLength(0);
  });
});
