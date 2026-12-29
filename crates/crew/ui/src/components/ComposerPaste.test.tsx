/**
 * @vitest-environment happy-dom
 */
import { act, createRef } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Steer } from "../deliveryPref";
import { FileOpenContext } from "../fileRef";
import { translate } from "../i18n";
import type { AgentInfo } from "../types";
import { Composer, type ComposerHandle } from "./Composer";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

const { savePaste, saveUpload, readClipboard } = vi.hoisted(() => ({
  savePaste: vi.fn<(text: string) => Promise<string>>(),
  saveUpload: vi.fn(async (name: string) => `/w/uploads/${name}`),
  readClipboard: vi.fn(async () => ""),
}));
vi.mock("../api", async (load) => {
  const real = await load<typeof import("../api")>();
  return { ...real, api: { ...real.api, savePaste, saveUpload, listSkills: vi.fn(async () => []) } };
});
vi.mock("../clipboard", async (load) => ({ ...(await load<typeof import("../clipboard")>()), readClipboard }));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const bots = ["a", "b"].map((id) => ({ id, name: id, status: "idle", cmd: [], cwd: "", routines: [] }) as unknown as AgentInfo);
const LONG = ["오류 기록", ...Array.from({ length: 41 }, (_, i) => `줄 ${i + 2}`)].join("\n");
const LINK = "[붙여넣은 글 · 오류 기록.txt](/w/uploads/pasted.txt)";

let root: Root;
let handle: React.RefObject<ComposerHandle | null>;
const onSend = vi.fn(async (_raw: string, _steer: Steer) => true);
const onEdit = vi.fn(async () => "saved" as const);
const open = vi.fn();

function show(selected: string) {
  act(() =>
    root.render(
      <FileOpenContext.Provider value={{ open, current: null }}>
        <Composer ref={handle} agents={bots} selected={selected} selectedKind="agent" placeholder="메시지" onSend={onSend} onEdit={onEdit} />
      </FileOpenContext.Provider>,
    ),
  );
}

const box = () => document.querySelector<HTMLElement>(".composer-input")!;
const chips = () => document.querySelectorAll(".attach-chip.is-paste").length;
const alertText = () => document.querySelector(".attach-error")?.textContent ?? "";
const press = (label: string) => act(async () => document.querySelector<HTMLElement>(`[aria-label="${label}"]`)!.click());
const send = () => act(async () => document.querySelector("form")!.requestSubmit());

async function paste(text: string, extra: { html?: string; files?: File[] } = {}) {
  const e = new Event("paste", { bubbles: true, cancelable: true });
  const getData = (type: string) => (type === "text/plain" ? text : type === "text/html" ? extra.html ?? "" : "");
  Object.defineProperty(e, "clipboardData", { value: { files: extra.files ?? [], getData } });
  await act(async () => void box().dispatchEvent(e));
}

/** A save that ends when the test says so. */
function slowSave() {
  let done!: (path: string) => void;
  let fail!: (err: unknown) => void;
  savePaste.mockImplementationOnce(() => new Promise((yes, no) => ((done = yes), (fail = no))));
  return { done: () => act(async () => done("/w/uploads/pasted.txt")), fail: (err: unknown) => act(async () => fail(err)) };
}

beforeEach(() => {
  savePaste.mockReset().mockResolvedValue("/w/uploads/pasted.txt");
  // happy-dom has no execCommand; the text goes at the end, as with the caret there.
  document.execCommand = ((cmd: string, _ui: boolean, text: string) => {
    if (cmd === "insertText") {
      box().append(text);
      box().dispatchEvent(new Event("input", { bubbles: true }));
    }
    return true;
  }) as typeof document.execCommand;
  handle = createRef<ComposerHandle>();
  root = createRoot(document.body.appendChild(document.createElement("div")));
  show("a");
});

afterEach(() => {
  act(() => root.unmount());
  document.body.innerHTML = "";
  vi.clearAllMocks();
});

describe("a long paste in the chat box", () => {
  it("is an attachment, and goes as a link after the words", async () => {
    box().textContent = "이거 봐 줘";
    await paste(LONG);
    expect(box().textContent).toBe("이거 봐 줘");
    expect(document.querySelector(".is-paste")!.textContent).toBe("오류 기록42줄");
    expect(savePaste).toHaveBeenCalledWith(LONG);
    await send();
    expect(onSend.mock.calls).toEqual([[`이거 봐 줘\n\n${LINK}`, false]]);
    expect(chips()).toBe(0);
  });

  it("is saved letter for letter", async () => {
    const text = "`notes`의 <br> 글\r\n\n\n**굵게** &lt;b&gt;\t끝 \n" + "- 줄 <2초\n".repeat(30) + "\n\n";
    await paste(text);
    expect(savePaste.mock.calls).toEqual([[text]]);
  });

  it("can be one of several, sent in the order they came", async () => {
    savePaste.mockReset().mockResolvedValueOnce("/w/uploads/1.txt").mockResolvedValueOnce("/w/uploads/2.txt");
    box().textContent = "두 개예요";
    await paste("`notes`의 QA 목록\n" + LONG);
    await paste("## 담당 나누기\n" + LONG);
    expect([...document.querySelectorAll(".is-paste .attach-name")].map((el) => el.textContent)).toEqual(["notes의 QA 목록", "담당 나누기"]);
    await send();
    expect(onSend.mock.calls[0][0]).toBe(
      "두 개예요\n\n[붙여넣은 글 · notes의 QA 목록.txt](/w/uploads/1.txt)\n[붙여넣은 글 · 담당 나누기.txt](/w/uploads/2.txt)",
    );
  });

  it("opens beside the chat", async () => {
    await paste(LONG);
    await act(async () => document.querySelector<HTMLElement>(".attach-paste-open")!.click());
    expect(open).toHaveBeenCalledWith({ path: "/w/uploads/pasted.txt" });
  });

  it("goes back to words in the box", async () => {
    box().textContent = "먼저";
    await paste(LONG);
    await press("입력창에 글로 펼쳐요.");
    expect(chips()).toBe(0);
    await send();
    expect(onSend.mock.calls[0][0]).toBe(`먼저\n${LONG}`);
  });

  it("leaves short words, links and files as they were", async () => {
    await paste("짧은 글");
    expect(box().textContent).toBe("짧은 글");
    const range = document.createRange();
    range.selectNodeContents(box());
    range.collapse(false);
    getSelection()!.removeAllRanges();
    getSelection()!.addRange(range);
    await paste("문서", { html: '<a href="https://example.com/">문서</a>' });
    expect(box().querySelector("[data-link]")).not.toBeNull();
    await paste(LONG, { files: [new File(["x"], "a.pdf")] });
    await vi.waitFor(async () => {
      await act(async () => {});
      expect(document.querySelector(".attach-chip:not(.is-paste)")?.textContent).toBe("PDFa");
    });
    expect(savePaste).not.toHaveBeenCalled();
  });

  it("stays words after a /command and while a sent message is changed", async () => {
    box().textContent = "/goal ";
    await paste(LONG);
    expect(box().textContent).toBe("/goal " + LONG);
    await act(async () => handle.current!.edit("m1", "고칠 글", []));
    await paste(LONG);
    expect(box().textContent).toBe("고칠 글" + LONG);
    expect(savePaste).not.toHaveBeenCalled();
  });

  it("is words on ⌘⇧V", async () => {
    readClipboard.mockResolvedValueOnce(LONG);
    const key = new KeyboardEvent("keydown", { code: "KeyV", key: "v", metaKey: true, shiftKey: true, bubbles: true, cancelable: true });
    await act(async () => void box().dispatchEvent(key));
    expect(key.defaultPrevented).toBe(true);
    expect(box().textContent).toBe(LONG);
    expect(savePaste).not.toHaveBeenCalled();
  });
});

describe("saving a long paste", () => {
  it("puts the words in the box when it fails, and says so", async () => {
    savePaste.mockRejectedValueOnce("disk full");
    await paste(LONG);
    expect(chips()).toBe(0);
    expect(alertText()).toContain("입력창에 그대로 넣었어요. disk full");
    await send();
    expect(onSend.mock.calls[0][0]).toBe(LONG);
  });

  it("names the secret that stopped it", async () => {
    savePaste.mockRejectedValueOnce("secret-in-text:FAKE_PW");
    await paste(LONG);
    expect(chips()).toBe(0);
    expect(alertText()).toContain("시크릿 FAKE_PW의 값");
    expect(box().textContent).toContain("오류 기록");
  });

  it("holds a send until it is saved, then sends once", async () => {
    const save = slowSave();
    box().textContent = "봐 줘";
    await paste(LONG);
    await send();
    await send();
    expect(onSend).not.toHaveBeenCalled();
    await save.done();
    expect(onSend.mock.calls).toEqual([[`봐 줘\n\n${LINK}`, false]]);
  });

  it("drops the held send when it fails, with nothing lost", async () => {
    const save = slowSave();
    box().textContent = "봐 줘";
    await paste(LONG);
    await send();
    await save.fail("disk full");
    expect(onSend).not.toHaveBeenCalled();
    await send();
    expect(onSend.mock.calls[0][0]).toBe(`봐 줘\n${LONG}`);
  });

  it("drops the held send when it is taken off", async () => {
    const save = slowSave();
    box().textContent = "봐 줘";
    await paste(LONG);
    await send();
    await press("오류 기록 첨부 빼기");
    await save.done();
    expect(onSend).not.toHaveBeenCalled();
    expect(chips()).toBe(0);
  });

  it("stays in the chat it was pasted in, and is not sent from another", async () => {
    const save = slowSave();
    await paste(LONG);
    await send();
    show("b");
    box().textContent = "다른 채팅";
    await save.done();
    expect(chips()).toBe(0);
    expect(onSend).not.toHaveBeenCalled();
    show("a");
    expect(chips()).toBe(1);
    await send();
    expect(onSend.mock.calls).toEqual([[LINK, false]]);
  });

  it("puts the words in the chat it was pasted in when it fails after a move", async () => {
    const save = slowSave();
    box().textContent = "봐 줘";
    await paste(LONG);
    show("b");
    await save.fail("disk full");
    expect(box().textContent).toBe("");
    expect(alertText()).toBe("");
    show("a");
    expect(chips()).toBe(0);
    await send();
    expect(onSend.mock.calls[0][0]).toBe(`봐 줘\n${LONG}`);
  });

  it("finds its place in what an edit put aside", async () => {
    const save = slowSave();
    await paste(LONG);
    await act(async () => handle.current!.edit("m1", "고칠 글", []));
    await save.done();
    expect(chips()).toBe(0);
    await send();
    expect(onEdit).toHaveBeenCalledWith("m1", "고칠 글");
    expect(chips()).toBe(1);
    await send();
    expect(onSend.mock.calls).toEqual([[LINK, false]]);
  });

  it("comes back as it was when the message is refused", async () => {
    onSend.mockResolvedValueOnce(false);
    await paste(LONG);
    await send();
    expect(chips()).toBe(1);
    await press("입력창에 글로 펼쳐요.");
    expect(box().textContent).toBe(LONG);
  });
});
