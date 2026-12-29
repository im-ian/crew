/**
 * @vitest-environment happy-dom
 */
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import { regionNote, type PictureRegion } from "../pictureRegions";
import { wrapReplies } from "../reply";
import type { AgentInfo, ChatMessage } from "../types";
import { ChatThread } from "./ChatThread";

vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});
vi.mock("../transport", async (real) => ({
  ...(await real<typeof import("../transport")>()),
  fileSrc: (path: string) => `asset://localhost${encodeURI(path)}`,
  knownFileSrc: (path: string) => `asset://localhost${encodeURI(path)}`,
  invoke: async () => [],
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | undefined;
let host: HTMLDivElement | undefined;
afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  host?.remove();
});

const agent = {
  id: "a",
  name: "설계자",
  cli: "claude",
  status: "idle",
  cmd: [],
  cwd: "/tmp",
  routines: [],
} as unknown as AgentInfo;

function mount(node: ReactNode) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root!.render(node));
}

function image(path: string): string {
  return `![order.png](${/[\s()]/.test(path) ? `<${path}>` : path})`;
}

function message(opts: {
  path: string;
  texts: string[];
  comment?: string;
  attach?: string | null;
  queued?: boolean;
  id?: string;
}): ChatMessage {
  const regions: PictureRegion[] = opts.texts.map((text) => ({ x: 1, y: 1, w: 8, h: 8, text }));
  const note = regionNote(40, 20, regions, "/tmp/marked.png");
  const attached = opts.attach === null ? "" : image(opts.attach ?? opts.path);
  const body = [opts.comment ?? "", attached].filter(Boolean).join("\n\n");
  return {
    id: opts.id ?? "m1",
    role: "user",
    from: "user",
    ts: 1,
    queued: opts.queued,
    text: wrapReplies(body, [{ id: "", from: "picture", snippet: opts.path, regions: note }]),
  };
}

function draw(messages: ChatMessage[], onEditQueued = vi.fn()) {
  mount(
    <ChatThread
      messages={messages}
      agents={[agent]}
      selected="a"
      selectedKind="agent"
      currentAgent={agent}
      stick
      onStick={() => {}}
      onEditQueued={onEditQueued}
    />,
  );
  return onEditQueued;
}

const lines = () => [...(host?.querySelectorAll(".region-note-text") ?? [])].map((el) => el.textContent);

describe("sent region notes", () => {
  it("puts the words under the attached picture and hides the quote chip", async () => {
    draw([message({ path: "/tmp/a b.png", attach: "/tmp/a%20b.png", texts: ["버튼이 작아요."], comment: "전체적으로" })]);
    await act(async () => {});
    expect(host?.querySelector(".reply-quote")).toBeNull();
    expect(host?.querySelector(".region-count")).toBeNull();
    expect(lines()).toEqual(["버튼이 작아요."]);
    expect(host?.querySelector(".bubble")?.textContent).toContain("전체적으로");
  });

  it("shows a count instead of a list when every box is only a mark", () => {
    draw([message({ path: "/tmp/화면 (1).png", texts: ["", "  ", ""], comment: "색을 맞춰 주세요." })]);
    expect(host?.querySelector(".reply-quote")).toBeNull();
    expect(host?.querySelector(".region-notes")).toBeNull();
    expect(host?.querySelector(".region-count")?.textContent).toBe("영역 3개");
    expect(host?.querySelector(".bubble")?.textContent).toContain("색을 맞춰 주세요.");
  });

  it("keeps the chip when the picture was not attached", () => {
    draw([message({ path: "/tmp/a.png", attach: null, texts: ["여기"], comment: "봐 주세요." })]);
    expect(host?.querySelector(".reply-quote.is-picture")).not.toBeNull();
    expect(lines()).toEqual(["여기"]);
  });

  it("keeps a video quote as a chip", () => {
    const note = regionNote(40, 20, [{ x: 1, y: 1, w: 8, h: 8, text: "여기" }], "/tmp/marked.png");
    draw([
      {
        id: "v",
        role: "user",
        from: "user",
        ts: 1,
        text: wrapReplies('[clip](/tmp/a.mp4 "video")\n\n봐 주세요', [
          { id: "", from: "picture", snippet: "/tmp/a.mp4", regions: note },
        ]),
      },
    ]);
    expect(host?.querySelector(".reply-quote.is-picture")).not.toBeNull();
  });

  it("folds the fourth note, then opens every line including an empty mark", () => {
    draw([
      message({
        path: "/tmp/a.png",
        texts: ["하나", "둘", "셋", "", "다섯", "여섯"],
        comment: "다시 찍어 주세요.",
      }),
    ]);
    expect(lines()).toEqual(["하나", "둘", "셋"]);
    const more = host?.querySelector<HTMLButtonElement>(".region-fold");
    expect(more?.textContent).toContain("3개 더 보기");
    act(() => more?.click());
    expect(lines()).toEqual(["하나", "둘", "셋", "표시만 했어요.", "다섯", "여섯"]);
    expect(host?.querySelector(".region-note-group")?.className).toContain("is-open");
    const less = host?.querySelector<HTMLButtonElement>(".region-fold");
    expect(less?.textContent).toContain("접기");
    act(() => less?.click());
    expect(lines()).toEqual(["하나", "둘", "셋"]);
  });

  it("splits several pictures and puts a thumbnail on each group", () => {
    const first = regionNote(40, 20, [{ x: 1, y: 1, w: 4, h: 4, text: "첫째" }], "/tmp/m1.png");
    const second = regionNote(40, 20, [{ x: 2, y: 2, w: 4, h: 4, text: "둘째" }], "/tmp/m2.png");
    draw([
      {
        id: "two",
        role: "user",
        from: "user",
        ts: 1,
        text: wrapReplies(`${image("/tmp/a.png")}\n${image("/tmp/b.png")}`, [
          { id: "", from: "picture", snippet: "/tmp/a.png", regions: first },
          { id: "", from: "picture", snippet: "/tmp/b.png", regions: second },
        ]),
      },
    ]);
    expect(host?.querySelector(".reply-quote")).toBeNull();
    expect(host?.querySelectorAll(".region-note-thumb")).toHaveLength(2);
    expect(lines()).toEqual(["첫째", "둘째"]);
  });

  it("still hands the picture quote back when the message is edited", () => {
    const onEdit = draw([
      message({ path: "/tmp/a.png", texts: ["버튼이 작아요."], comment: "전체적으로", queued: true }),
    ]);
    expect(host?.querySelector(".reply-quote")).toBeNull();
    const edit = [...(host?.querySelectorAll("button") ?? [])].find((button) => button.textContent === "수정");
    act(() => edit?.click());
    const replies = onEdit.mock.calls[0]?.[2] as { from: string; regions?: { boxes: { text: string }[] } }[];
    expect(replies[0]?.from).toBe("picture");
    expect(replies[0]?.regions?.boxes[0]?.text).toBe("버튼이 작아요.");
  });
});
