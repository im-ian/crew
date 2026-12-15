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
    expect(notes).toHaveLength(2);
    notes.forEach((note) => {
      expect(note.textContent).toContain("없어졌어요");
      expect(note.querySelector("svg")).not.toBeNull();
    });
    // The link keeps its own words, not the name the file was saved under.
    expect(notes[1].textContent).toBe("spec.pdf없어졌어요");
    expect(host!.querySelector("img")).toBeNull();
  });

  it("never asks about a file elsewhere", async () => {
    await mount("[notes](/Users/me/project/notes.md)");
    expect(fileStates).not.toHaveBeenCalled();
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
