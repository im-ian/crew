import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

// The face is the app's Avatar; here it only has to show up, with its bot.
vi.mock("./Avatar", () => ({
  Avatar: ({ className, id }: { className?: string; id: string }) => (
    <span className={className} data-bot={id} />
  ),
}));
import { LocaleProvider } from "../LocaleContext";
import type { AgentInfo } from "../types";
import { ReplyQuote, namedQuotes, quoteFrom } from "./ReplyQuote";

const echo = { id: "bot-echo", name: "에코" } as AgentInfo;

function draw(agent: AgentInfo | null, who: string, snippet: string, named = true) {
  return renderToStaticMarkup(
    <LocaleProvider>
      <ReplyQuote agent={agent} who={who} snippet={snippet} named={named} />
    </LocaleProvider>,
  );
}

describe("ReplyQuote", () => {
  it("shows the bot's face and its name in bold, then the words", () => {
    const html = draw(echo, "에코", "**안녕하세요!** 반가워요");
    expect(html).toContain('class="reply-quote"');
    expect(html).toContain('<span class="reply-quote-face" data-bot="bot-echo"></span>');
    expect(html).toContain('<b class="reply-quote-who">에코</b>');
    expect(html).toContain('<span class="reply-quote-text">안녕하세요! 반가워요</span>');
  });

  it("has no face for the user's own message", () => {
    const html = draw(null, "민수", "내가 한 말");
    expect(html).not.toContain("reply-quote-face");
    expect(html).toContain('<b class="reply-quote-who is-kept">민수</b>');
    // Nothing else would say whose it is, so it stays after another of theirs.
    expect(draw(null, "민수", "내가 한 말", false)).toContain("민수</b>");
  });

  it("says whose it is in the tooltip and to a screen reader when only the face shows", () => {
    const html = draw(echo, "에코", "반가워요", false);
    expect(html).not.toContain("reply-quote-who");
    expect(html).toContain('title="에코에게 답장: 반가워요"');
    expect(html).toContain('aria-label="에코에게 답장: 반가워요 (원문 보기)"');
  });
});

describe("namedQuotes", () => {
  it("names the first of each run from the same bot", () => {
    expect(namedQuotes(["a", "a", "b", "picture", "a", "a"])).toEqual([true, false, true, true, true, false]);
  });
});

describe("quoteFrom", () => {
  it("is no bot for the user, and the bot a message went to otherwise", () => {
    expect(quoteFrom("user")).toBeNull();
    expect(quoteFrom("bot-echo")).toBe("bot-echo");
  });
});
