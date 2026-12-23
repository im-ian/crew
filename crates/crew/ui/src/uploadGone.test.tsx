/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "./i18n";

vi.mock("./LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

const dir = "/Users/me/Library/Application Support/crew/uploads";
const deleted = new Set<string>();
const locked: string[] = [];
const fileStates = vi.fn(async (paths: string[]) =>
  Object.fromEntries(paths.map((p) => [p, deleted.has(p) ? "missing" : "exists"])),
);
vi.mock("./api", () => ({
  api: {
    fileStates: (paths: string[]) => fileStates(paths),
    fileLocks: async () => [...locked],
    setFileLock: async (path: string, on: boolean) => {
      if (on) locked.push(path);
      else locked.splice(locked.indexOf(path), 1);
      return [...locked];
    },
    mediaPaths: async (paths: string[]) => paths.map((path) => ({ path })),
  },
  errMsg: (e: unknown) => String(e),
}));

import { MdBody } from "./components/MdBody";
import { resetFileLocks, setFileLock } from "./fileLocks";
import { uploadsCleared } from "./uploadGone";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;

async function mount(text: string) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root?.render(<MdBody text={text} agents={[]} />);
  });
  return host;
}

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  deleted.clear();
  locked.length = 0;
  resetFileLocks();
  fileStates.mockClear();
});

describe("a deleted file Crew kept", () => {
  it("shows the gone mark in place of the picture and the link once cleared", async () => {
    await mount(`![shot](<${dir}/a-shot_png>)\n\n[spec.pdf](<${dir}/a-spec_pdf>)`);
    expect(host!.querySelector(".md-missing")).toBeNull();
    deleted.add(`${dir}/a-shot_png`);
    deleted.add(`${dir}/a-spec_pdf`);
    await act(async () => uploadsCleared());
    const notes = host!.querySelectorAll(".md-missing");
    expect(notes).toHaveLength(1);
    expect(notes[0].textContent).toContain("파일 없음");
    expect(notes[0].querySelector("svg")).not.toBeNull();
    const chip = host!.querySelector(".file-chip.is-gone");
    expect(chip?.querySelector(".file-chip-name")?.textContent).toBe("spec.pdf");
    expect(chip?.textContent).toContain("파일 없음");
    expect(host!.querySelector("img")).toBeNull();
  });

  it("never asks about a file elsewhere", async () => {
    await mount("[notes](/Users/me/project/notes.md)");
    expect(fileStates).not.toHaveBeenCalled();
  });
});

describe("a file link", () => {
  it("is a square chip, and leaves a web link, a picture and a code path alone", async () => {
    const long = "이슈_접수_구매팀 2차 20261223.xlsx";
    await mount(
      `[견적서.pdf](<${dir}/a-quote_pdf>)\n\n[${long}](<${dir}/a-sheet_png>)\n\n[화면 캡처.zip](/tmp/화면 캡처.zip)\n\n[워크허브에서 보기](https://example.com/t/1)\n\n![로고](/tmp/로고.png)\n\n\`src/components/MdBody.tsx:700\``,
    );
    const chips = [...host!.querySelectorAll(".file-chip")];
    expect(chips.map((chip) => chip.querySelector(".file-chip-name")?.textContent)).toEqual([
      "견적서.pdf",
      long,
      "화면 캡처.zip",
    ]);
    expect(chips[0].getAttribute("title")).toBe("견적서.pdf");
    expect(chips[0].getAttribute("data-file-label")).toBe("견적서.pdf");
    expect(chips[1].querySelector(".file-chip-tail")?.textContent).toBe("20261223");
    expect(chips[1].querySelector(".file-chip-ext")?.textContent).toBe(".xlsx");
    expect(chips[1].querySelector(".file-chip-stem")?.textContent).toBe("이슈_접수_구매팀 2차 ");
    expect(chips[0].querySelector(".file-chip-ico")?.innerHTML).toContain("M10 9H8");
    expect(chips[1].querySelector(".file-chip-ico")?.innerHTML).toContain("M8 13h2");
    expect(chips[2].querySelector(".file-chip-ico")?.innerHTML).toContain("M13.659 22H18");
    expect(host!.querySelector("a[href='https://example.com/t/1']")?.classList.contains("file-chip")).toBe(false);
    expect(host!.querySelector("img")).not.toBeNull();
    expect(host!.querySelector("img")?.closest(".file-chip")).toBeNull();
    const code = [...host!.querySelectorAll("code")].find((el) => el.textContent === "src/components/MdBody.tsx:700");
    expect(code).toBeTruthy();
    expect(code?.classList.contains("file-chip")).toBe(false);
  });
});

describe("a locked file", () => {
  it("wears a lock on its picture and its link, until unlocked", async () => {
    locked.push(`${dir}/a-shot_png`);
    await mount(`![shot](<${dir}/a-shot_png>)\n\n[spec.pdf](<${dir}/a-spec_pdf>)`);
    expect(host!.querySelectorAll(".lock-mark")).toHaveLength(1);
    expect(host!.querySelector(".md-locked img")).not.toBeNull();
    await act(async () => setFileLock(`${dir}/a-spec_pdf`, true));
    expect(host!.querySelectorAll(".lock-mark")).toHaveLength(2);
    await act(async () => setFileLock(`${dir}/a-shot_png`, false));
    expect(host!.querySelector(".md-locked")).toBeNull();
    expect(host!.querySelectorAll(".lock-mark")).toHaveLength(1);
  });
});
