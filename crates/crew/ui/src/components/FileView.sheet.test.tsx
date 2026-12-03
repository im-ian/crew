/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { SheetBook } from "../sheet";

const disk = { names: ["월", "화", "수"], mtime: 1 };
const reads = vi.fn();

vi.mock("../api", () => ({
  api: {
    fileStamp: () => Promise.resolve({ exists: true, size: 9, mtimeMs: disk.mtime }),
    openPath: () => Promise.resolve(),
  },
}));
vi.mock("../sheet", async (real) => ({
  ...(await real<typeof import("../sheet")>()),
  readSheet: async (): Promise<SheetBook> => {
    reads();
    return {
      sheets: disk.names.map((name) => ({
        name,
        rows: [[`${name} 칸`]],
        looks: [[undefined]],
        merges: [],
        widths: [],
        heights: [],
        cut: false,
      })),
    };
  },
}));
vi.mock("../transport", async (real) => ({
  ...(await real<typeof import("../transport")>()),
  fileSrc: (path: string) => `asset://localhost${path}`,
}));
vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

import { FileView } from "./FileView";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLElement | undefined;

beforeEach(() => {
  vi.useFakeTimers();
  reads.mockClear();
  Object.assign(disk, { names: ["월", "화", "수"], mtime: 1 });
  vi.stubGlobal("fetch", async () => ({ ok: true, status: 200, arrayBuffer: async () => new ArrayBuffer(8) }));
});

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

function view(path: string) {
  return (
    <FileView files={[{ path }]} at={0} onPick={() => {}} onCloseTab={() => {}} onClose={() => {}} />
  );
}

async function mount(path = "/tmp/live/book.xlsx") {
  host = document.createElement("main");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root?.render(view(path));
    await vi.advanceTimersByTimeAsync(0);
  });
}

/** The file is written again; time passes until the panel has looked and read. */
async function rewrite(names: string[]) {
  disk.names = names;
  disk.mtime += 1;
  await act(async () => {
    await vi.advanceTimersByTimeAsync(1000 + 300 + 50);
  });
}

const tabs = () => [...host!.querySelectorAll<HTMLElement>(".file-sheets [role=tab]")];
const active = () => tabs().find((t) => t.getAttribute("aria-selected") === "true")?.textContent;
const cell = () => host!.querySelector("td")?.textContent;

async function pick(name: string) {
  await act(async () => {
    tabs().find((t) => t.textContent === name)!.click();
  });
}

describe("a spreadsheet that changes while it is open", () => {
  it("opens on the first sheet", async () => {
    await mount();
    expect(active()).toBe("월");
  });

  it("stays on the sheet the reader was on when the file is read again", async () => {
    await mount();
    await pick("화");
    await rewrite(["월", "화", "수"]);
    expect(reads).toHaveBeenCalledTimes(2);
    expect(active()).toBe("화");
    expect(cell()).toBe("화 칸");
  });

  it("follows the sheet by its name when the sheets are reordered", async () => {
    await mount();
    await pick("수");
    await rewrite(["수", "월", "화"]);
    expect(active()).toBe("수");
    expect(tabs().map((t) => t.textContent)).toEqual(["수", "월", "화"]);
    expect(cell()).toBe("수 칸");
  });

  it("goes to the first sheet when the one that was open was dropped or renamed", async () => {
    await mount();
    await pick("화");
    await rewrite(["월", "수"]);
    expect(active()).toBe("월");
    await pick("수");
    await rewrite(["월", "수 (새)"]);
    expect(active()).toBe("월");
  });

  it("does not go back to a sheet that returns after it was dropped", async () => {
    await mount();
    await pick("화");
    await rewrite(["월", "수"]);
    await rewrite(["월", "화", "수"]);
    expect(active()).toBe("월");
  });

  it("opens another file on its first sheet", async () => {
    await mount("/tmp/live/book.xlsx");
    await pick("수");
    await act(async () => {
      root?.render(view("/tmp/live/other.xlsx"));
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(active()).toBe("월");
  });

  it("puts the view back at the top when it falls to the first sheet, and keeps it on the same one", async () => {
    await mount();
    const body = host!.querySelector<HTMLElement>(".file-body")!;
    await pick("화");
    body.scrollTop = 120;
    await rewrite(["월", "화"]);
    expect(body.scrollTop).toBe(120);
    await rewrite(["월", "수"]);
    expect(body.scrollTop).toBe(0);
  });
});
