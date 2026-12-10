/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";

const disk: { text: string; exists: boolean; mtime: number; only?: Record<string, string> } = {
  text: "",
  exists: true,
  mtime: 1,
};
const reads = vi.fn();
const stamps = vi.fn();
const locate = vi.fn();

vi.mock("../api", () => ({
  api: {
    readTextFile: (path: string) => {
      reads(path);
      // `only`: the files there are, by path; any other is not found.
      if (disk.only) {
        if (!(path in disk.only)) return Promise.reject("not found: " + path);
        const text = disk.only[path];
        return Promise.resolve({ path, text, size: text.length, truncated: false });
      }
      if (!disk.exists) return Promise.reject("not found: " + path);
      return Promise.resolve({ path, text: disk.text, size: disk.text.length, truncated: false });
    },
    fileStamp: (path: string) => {
      stamps(path);
      return Promise.resolve({ exists: disk.exists, size: disk.text.length, mtimeMs: disk.mtime });
    },
    openPath: () => Promise.resolve(),
    locateFile: (agent: string, rel: string, base?: string) => Promise.resolve(locate(agent, rel, base)),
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
// The colors are not under test.
vi.mock("../highlight", () => ({ highlightLines: async () => null, langFor: () => null }));

import { FileView } from "./FileView";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLElement | undefined;

beforeEach(() => {
  vi.useFakeTimers();
  reads.mockClear();
  stamps.mockClear();
  Object.assign(disk, { text: "", exists: true, mtime: 1, only: undefined });
  locate.mockReset();
  Object.defineProperty(HTMLElement.prototype, "offsetTop", {
    configurable: true,
    get(this: HTMLElement) {
      const n = Number(this.getAttribute("data-line"));
      return n ? (n - 1) * 20 : 0;
    },
  });
  Object.defineProperty(HTMLElement.prototype, "offsetHeight", { configurable: true, get: () => 20 });
});

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
  vi.useRealTimers();
});

const numbered = (n: number, edit: (i: number) => string = (i) => `line ${i}`) =>
  Array.from({ length: n }, (_, i) => edit(i + 1)).join("\n") + "\n";

async function mount(path = "/tmp/live/a.ts") {
  host = document.createElement("main");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root?.render(
      <FileView files={[{ path }]} at={0} onPick={() => {}} onCloseTab={() => {}} onClose={() => {}} />,
    );
    await vi.advanceTimersByTimeAsync(0);
  });
}

/** The file changes on disk; time passes until the panel has looked and read. */
async function change(edit: () => void) {
  edit();
  disk.mtime += 1;
  await act(async () => {
    await vi.advanceTimersByTimeAsync(1000 + 300 + 50);
  });
}

const body = () => host!.querySelector<HTMLElement>(".file-body")!;
const rows = () => [...host!.querySelectorAll<HTMLElement>(".file-row")];
const text = () => rows().map((r) => r.querySelector(".file-src")?.textContent);

describe("a file that changes while it is open", () => {
  it("reads it again by itself and shows the new text", async () => {
    disk.text = "one\ntwo\n";
    await mount();
    expect(text()).toEqual(["one", "two"]);
    await change(() => (disk.text = "one\ntwo\nthree\n"));
    expect(text()).toEqual(["one", "two", "three"]);
    expect(reads).toHaveBeenCalledTimes(2);
  });

  it("does not read again while nothing changed", async () => {
    disk.text = "one\n";
    await mount();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(5000);
    });
    expect(reads).toHaveBeenCalledTimes(1);
    expect(stamps.mock.calls.length).toBeGreaterThanOrEqual(4);
  });

  it("marks the lines that changed for a moment, then lets go", async () => {
    disk.text = numbered(6);
    await mount();
    await change(() => (disk.text = numbered(6, (i) => (i === 3 ? "THREE" : `line ${i}`))));
    expect(rows().map((r) => r.classList.contains("is-changed"))).toEqual([false, false, true, false, false, false]);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2000);
    });
    expect(host!.querySelector(".is-changed")).toBeNull();
  });

  it("marks a removal by a cut line, and no row as changed", async () => {
    disk.text = numbered(5);
    await mount();
    await change(() => (disk.text = "line 1\nline 2\nline 5\n"));
    expect(host!.querySelector(".is-changed")).toBeNull();
    expect(rows().map((r) => r.classList.contains("is-cut"))).toEqual([false, false, true]);
  });

  it("keeps the line the reader was on when lines are added above it", async () => {
    disk.text = numbered(60);
    await mount();
    // Line 21 is at the top of the view, 5px under its edge.
    body().scrollTop = 20 * 20 + 5;
    await change(() => (disk.text = "new a\nnew b\nnew c\n" + numbered(60)));
    // Line 21 is now line 24: the view moved down by three rows and the 5px stayed.
    expect(body().scrollTop).toBe(20 * 20 + 5 + 3 * 20);
  });

  it("stays at the top when the reader is at the top", async () => {
    disk.text = numbered(10);
    await mount();
    await change(() => (disk.text = "first\n" + numbered(10)));
    expect(body().scrollTop).toBe(0);
    expect(text()[0]).toBe("first");
  });

  it("says the file was deleted, keeps what was shown, and recovers when it is back", async () => {
    disk.text = "one\ntwo\n";
    await mount();
    await change(() => (disk.exists = false));
    expect(host!.textContent).toContain("파일이 삭제됐어요");
    expect(text()).toEqual(["one", "two"]);
    await change(() => {
      disk.exists = true;
      disk.text = "one\ntwo\nback\n";
    });
    expect(host!.textContent).not.toContain("파일이 삭제됐어요");
    expect(text()).toEqual(["one", "two", "back"]);
  });

  it("loads a picture again from a new address when it changes", async () => {
    await mount("/tmp/live/a.png");
    const src = () => host!.querySelector("img")!.getAttribute("src");
    expect(src()).toBe("asset://localhost/tmp/live/a.png");
    await change(() => {});
    expect(src()).toBe("asset://localhost/tmp/live/a.png?v=1");
    expect(reads).not.toHaveBeenCalled();
  });

  it("says a file that was never there is not found, where it looked, and not that it was deleted", async () => {
    disk.exists = false;
    host = document.createElement("main");
    document.body.appendChild(host);
    root = createRoot(host);
    await act(async () => {
      root?.render(
        <FileView
          files={[{ path: "/Users/me/GitHub/images/a.ts", base: "/Users/me/GitHub", rel: "images/a.ts" }]}
          at={0}
          onPick={() => {}}
          onCloseTab={() => {}}
          onClose={() => {}}
        />,
      );
      await vi.advanceTimersByTimeAsync(3000);
    });
    expect(host.textContent).toContain("파일을 찾을 수 없어요");
    expect(host.textContent).not.toContain("파일이 삭제됐어요");
    const places = [...host.querySelectorAll(".file-looked li")].map((li) => li.textContent);
    expect(places).toEqual(["~/GitHub/images/a.ts", "~/GitHub 아래 폴더들"]);
    // It turns up later: it is read, with no word of a deletion.
    await change(() => {
      disk.exists = true;
      disk.text = "here\n";
    });
    expect(text()).toEqual(["here"]);
    expect(host.textContent).not.toContain("파일이 삭제됐어요");
  });

  it("does not call a picture that was never there deleted", async () => {
    disk.exists = false;
    await mount("/tmp/live/never.png");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(3000);
    });
    expect(host!.textContent).not.toContain("파일이 삭제됐어요");
  });

  describe("a relative path that is not under the bot's folder", () => {
    const written = { path: "/Users/me/GitHub/images/a.ts", base: "/Users/me/GitHub", rel: "images/a.ts" };
    async function open() {
      host = document.createElement("main");
      document.body.appendChild(host);
      root = createRoot(host);
      await act(async () => {
        root?.render(
          <FileView agent="pm" files={[written]} at={0} onPick={() => {}} onCloseTab={() => {}} onClose={() => {}} />,
        );
        await vi.advanceTimersByTimeAsync(0);
      });
    }
    const dirLine = () => host!.querySelector(".file-dir")?.textContent;

    it("is looked for from the bot's other folders, and opened where it is found, its real path in the head", async () => {
      disk.only = { "/Users/me/GitHub/wt/art/images/a.ts": "found\n" };
      locate.mockReturnValue({ found: ["/Users/me/GitHub/wt/art/images/a.ts"], looked: ["~/GitHub", "~/GitHub/wt/art"] });
      await open();
      expect(locate).toHaveBeenCalledWith("pm", "images/a.ts", "/Users/me/GitHub");
      expect(text()).toEqual(["found"]);
      expect(dirLine()).toBe("~/GitHub/wt/art/images");
      expect(host!.textContent).not.toContain("찾을 수 없어요");
    });

    it("lets the user pick when it is in more than one place", async () => {
      disk.only = { "/tmp/b/images/a.ts": "from b\n" };
      locate.mockReturnValue({ found: ["/tmp/a/images/a.ts", "/tmp/b/images/a.ts"], looked: ["/tmp/a", "/tmp/b"] });
      await open();
      const picks = [...host!.querySelectorAll<HTMLButtonElement>(".file-found button")];
      expect(picks.map((b) => b.textContent)).toEqual(["/tmp/a/images/a.ts", "/tmp/b/images/a.ts"]);
      await act(async () => {
        picks[1].click();
        await vi.advanceTimersByTimeAsync(0);
      });
      expect(text()).toEqual(["from b"]);
      expect(dirLine()).toBe("/tmp/b/images");
      expect(locate).toHaveBeenCalledTimes(1);
    });

    it("says where it looked when it is nowhere it may be shown from", async () => {
      disk.only = {};
      locate.mockReturnValue({ found: [], looked: ["~/GitHub", "~/GitHub/wt/art"] });
      await open();
      expect(host!.textContent).toContain("파일을 찾을 수 없어요");
      const places = [...host!.querySelectorAll(".file-looked li")].map((li) => li.textContent);
      expect(places).toEqual(["~/GitHub/images/a.ts", "~/GitHub 아래 폴더들", "~/GitHub/wt/art 아래 폴더들"]);
      expect(host!.textContent).not.toContain("파일이 삭제됐어요");
    });

    it("is not looked for when the bot wrote it absolute", async () => {
      disk.only = {};
      await mount("/tmp/live/missing.ts");
      expect(locate).not.toHaveBeenCalled();
    });
  });

  it("stops looking when the panel is closed", async () => {
    disk.text = "one\n";
    await mount();
    act(() => root?.unmount());
    root = undefined;
    stamps.mockClear();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(5000);
    });
    expect(stamps).not.toHaveBeenCalled();
  });

  it("does not look while the window is hidden, and looks as it comes back", async () => {
    disk.text = "one\n";
    await mount();
    Object.defineProperty(document, "hidden", { configurable: true, get: () => true });
    stamps.mockClear();
    disk.text = "one\ntwo\n";
    disk.mtime += 1;
    await act(async () => {
      await vi.advanceTimersByTimeAsync(3000);
    });
    expect(stamps).not.toHaveBeenCalled();
    Object.defineProperty(document, "hidden", { configurable: true, get: () => false });
    await act(async () => {
      document.dispatchEvent(new Event("visibilitychange"));
      await vi.advanceTimersByTimeAsync(400);
    });
    expect(text()).toEqual(["one", "two"]);
  });
});
