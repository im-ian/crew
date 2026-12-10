import { readFileSync } from "node:fs";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { translate } from "../i18n";
import type { IslandNotice } from "../island";
import type { AgentInfo } from "../types";
import { goFromPile, Island, IslandPile, questionTitle } from "./Island";

// The app's provider reads the laptop's settings, which a server render has not got.
vi.mock("../LocaleContext", () => {
  const t = (key: Parameters<typeof translate>[1], vars?: Parameters<typeof translate>[2]) =>
    translate("ko", key, vars);
  return { useLocale: () => ({ locale: "ko", t }), useT: () => t };
});

const bot = (id: string, name: string): AgentInfo =>
  ({ id, name, status: "idle", cmd: [], cwd: "", routines: [] }) as unknown as AgentInfo;
const agents = [bot("arch", "설계자"), bot("dbg", "디버거"), bot("dev", "개발자")];
const about = (seq: number, botId: string, kind: IslandNotice["kind"]): IslandNotice =>
  ({ seq, stays: true, piled: true, kind, botId }) as IslandNotice;

function pile(notices: IslandNotice[], open = false) {
  return renderToStaticMarkup(
    <IslandPile
      notices={notices}
      agents={agents}
      onOpenBot={() => {}}
      open={open}
      onToggle={() => {}}
      onClear={() => {}}
    />,
  );
}

describe("IslandPile", () => {
  it("shows the most pressing notice, how many more, and its Go", () => {
    const html = pile([about(3, "dev", "success"), about(2, "arch", "question"), about(1, "dbg", "blocked")]);
    expect(html).toContain("설계자가");
    expect(html).toMatch(/island-more[^>]*>외 2개</);
    expect(html).toContain("island-go");
  });

  it("shows a pile of one as that notice, with no count", () => {
    const html = pile([about(1, "dev", "success")]);
    expect(html).not.toContain("island-more");
    expect(html).toContain("island-go");
  });
});

describe("IslandPile laid out", () => {
  it("says how many it holds, so the list under it shows nothing twice", () => {
    const html = pile(
      [about(3, "dev", "success"), about(2, "arch", "question"), about(1, "dbg", "blocked")],
      true,
    );
    expect(html).toContain("알림 3개");
    expect(html).not.toContain("island-more");
    expect(html).not.toContain("island-go");
    expect(html).not.toContain("설계자가");
  });
});

describe("Island pile", () => {
  it("leaves an app phrase out, including one already folded in", () => {
    const err: IslandNotice = {
      seq: 1,
      stays: true,
      piled: true,
      kind: "error",
      text: "이름을 입력하세요",
    };
    const html = renderToStaticMarkup(
      <Island
        notices={[err, about(2, "arch", "question")]}
        agents={agents}
        onOpenBot={() => {}}
        onClose={() => {}}
        onClearPile={() => {}}
        onHold={() => {}}
        onRelease={() => {}}
      />,
    );
    expect(html).not.toContain("이름을 입력하세요");
    expect(html).toContain("설계자가");
    expect(html).not.toContain("island-more");
  });
});

describe("the Go shortcut's hint", () => {
  const island = (notices: IslandNotice[]) =>
    renderToStaticMarkup(
      <Island
        notices={notices}
        agents={agents}
        onOpenBot={() => {}}
        onClose={() => {}}
        onClearPile={() => {}}
        onHold={() => {}}
        onRelease={() => {}}
      />,
    );
  const keys = (html: string) => html.match(/<kbd class="island-key">⌘G<\/kbd>/g) ?? [];

  it("sits on the pile's Go when the pile holds the notice the key takes", () => {
    const html = pile([about(3, "dev", "success"), about(2, "arch", "question")]);
    // The pile alone says nothing: the hint comes from the Island that knows the whole stack.
    expect(keys(html)).toHaveLength(0);
    const withPile = island([about(3, "dev", "success"), about(2, "arch", "question")]);
    expect(keys(withPile)).toHaveLength(1);
    expect(withPile).toMatch(/island-go[^>]*>바로가기<kbd class="island-key">⌘G/);
  });

  it("shows nothing for an app phrase, which has no Go", () => {
    const phrase: IslandNotice = { seq: 1, stays: false, piled: false, kind: "ok", text: "복사했어요" };
    expect(keys(island([phrase]))).toHaveLength(0);
  });
});

describe("goFromPile", () => {
  it("opens the bot without laying the pile out", () => {
    const stop = vi.fn();
    const open = vi.fn();
    goFromPile({ stopPropagation: stop }, "arch", open);
    expect(stop).toHaveBeenCalledOnce();
    expect(open).toHaveBeenCalledWith("arch");
  });
});

describe("a question notice names the card", () => {
  const asking = (title?: string): AgentInfo =>
    ({ ...bot("arch", "설계자"), asking: true, ask_title: title }) as AgentInfo;
  const onePile = (b: AgentInfo, kind: IslandNotice["kind"] = "question") =>
    renderToStaticMarkup(
      <IslandPile
        notices={[about(1, b.id, kind)]}
        agents={[b]}
        onOpenBot={() => {}}
        open={false}
        onToggle={() => {}}
        onClear={() => {}}
      />,
    );

  it("says the bot and the card's title instead of that it asked", () => {
    const html = onePile(asking("스플래시 끝 장면 정하기"));
    expect(html).toContain("<b>설계자</b> <span>· 스플래시 끝 장면 정하기</span>");
    expect(html).not.toContain("질문을 남겼어요");
    expect(html).toContain('title="설계자 · 스플래시 끝 장면 정하기"');
  });

  it("keeps the sentence when the card has nothing to go by", () => {
    const html = onePile(asking(undefined));
    expect(html).toContain("설계자가");
    expect(html).toContain("질문을 남겼어요");
    expect(onePile(asking("   "))).toContain("질문을 남겼어요");
  });

  it("leaves the other notices as they were", () => {
    const html = onePile(asking("스플래시 끝 장면 정하기"), "blocked");
    expect(html).toContain("승인을 기다려요");
    expect(html).not.toContain("스플래시 끝 장면 정하기");
  });

  it("reads a title only while a card is open, on one line", () => {
    expect(questionTitle({ asking: true, ask_title: "  두 줄\n제목 " })).toBe("두 줄 제목");
    expect(questionTitle({ asking: false, ask_title: "지난 카드" })).toBe("");
    expect(questionTitle(null)).toBe("");
  });

  it("cuts a long title in the row and keeps it whole in the tooltip", () => {
    const long = "아주 긴 카드 제목 ".repeat(12).trim();
    const html = onePile(asking(long));
    expect(html).toContain(`title="설계자 · ${long}"`);
    const css = readFileSync(new URL("../styles.css", import.meta.url), "utf8");
    expect(css).toMatch(/\.island-words\s*\{[^}]*text-overflow:\s*ellipsis/);
  });
});
