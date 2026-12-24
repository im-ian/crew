import { describe, expect, it } from "vitest";
import { translate } from "./i18n";
import { asleepLine, asleepOf, clockAt, coveredLine, coveredOf, holdQuestion, restTag, wokeBots } from "./rest";
import type { AgentInfo } from "./types";

const ko = (key: Parameters<typeof translate>[1], vars?: Record<string, string | number>) =>
  translate("ko", key, vars);
const en = (key: Parameters<typeof translate>[1], vars?: Record<string, string | number>) =>
  translate("en", key, vars);

function bot(over: Partial<AgentInfo> = {}): AgentInfo {
  return { id: "b", name: "b", status: "idle", cmd: [], cwd: "", routines: [], ...over };
}

/** 2026-11-14 10:00 on this machine's clock. */
const NOW = new Date(2026, 10, 14, 10, 0, 0);
const secs = (d: Date) => Math.floor(d.getTime() / 1000);
const TODAY_3PM = secs(new Date(2026, 10, 14, 15, 0, 0));
const TOMORROW_9AM = secs(new Date(2026, 10, 15, 9, 5, 0));

describe("clockAt", () => {
  it("says the time alone for today and adds the day for another", () => {
    expect(clockAt(TODAY_3PM, NOW)).toBe("15:00");
    expect(clockAt(TOMORROW_9AM, NOW)).toBe("11/15 09:05");
  });
});

describe("the line for a bot that is out of its plan", () => {
  it("says which AI and when its limit ends", () => {
    expect(asleepLine({ cli: "grok", until: TODAY_3PM }, ko, NOW)).toBe("잠듦 · grok 한도 · 15:00에 풀림");
    expect(asleepLine({ cli: "grok", until: TODAY_3PM }, en, NOW)).toBe("Asleep · grok limit · back at 15:00");
  });

  it("says it is checking when the reset time is not known", () => {
    expect(asleepLine({ cli: "grok" }, ko, NOW)).toBe("잠듦 · grok 한도 · 풀리는 시각 확인 중");
    expect(asleepLine({ cli: "claude" }, en, NOW)).toBe("Asleep · claude limit · checking when it resets");
  });

  it("names the AI standing in, with the particle Korean takes", () => {
    expect(coveredLine({ from: "grok", to: "claude" }, ko)).toBe("Grok 한도가 차서 Claude가 대신 답하고 있어요.");
    expect(coveredLine({ from: "claude", to: "agy" }, ko)).toBe("Claude 한도가 차서 Antigravity가 대신 답하고 있어요.");
    expect(coveredLine({ from: "codex", to: "grok" }, ko)).toBe("Codex 한도가 차서 Grok이 대신 답하고 있어요.");
    expect(coveredLine({ from: "grok", to: "claude" }, en)).toBe("Grok hit its limit, so Claude is answering instead");
  });

  it("says when the bot's own CLI is the one on an API key", () => {
    expect(asleepLine({ cli: "claude", key: "TEAM_KEY", until: TODAY_3PM }, ko, NOW)).toBe(
      "잠듦 · claude(API 키) 한도 · 15:00에 풀림",
    );
    expect(asleepLine({ cli: "claude", key: "TEAM_KEY" }, en, NOW)).toBe(
      "Asleep · claude (API key) limit · checking when it resets",
    );
    expect(coveredLine({ from: "claude", from_key: "TEAM_KEY", to: "claude" }, ko)).toBe(
      "Claude(API 키) 한도가 차서 Claude가 대신 답하고 있어요.",
    );
    expect(coveredLine({ from: "claude", from_key: "K", to: "grok", via_key: "G" }, en)).toBe(
      "Claude (API key) hit its limit, so Grok is answering on an API key",
    );
  });

  it("asks before keeping a line, with the time when it is known", () => {
    expect(holdQuestion({ cli: "grok", until: TODAY_3PM }, ko, NOW)).toBe(
      "grok 한도가 15:00에 풀려요. 풀리면 전달해 둘까요?",
    );
    expect(holdQuestion({ cli: "grok" }, ko, NOW)).toContain("풀리는 시각은 아직 몰라요");
  });
});

describe("asleepOf and coveredOf", () => {
  const asleep = { cli: "grok", until: TODAY_3PM };
  it("only an idle bot of this PC rests", () => {
    expect(asleepOf(bot({ asleep }))).toEqual(asleep);
    for (const status of ["working", "blocked", "exited"] as const) {
      expect(asleepOf(bot({ asleep, status }))).toBeNull();
    }
    expect(asleepOf(bot({ asleep, remote: "acme" }))).toBeNull();
    expect(asleepOf(bot())).toBeNull();
    expect(asleepOf(null)).toBeNull();
  });

  it("a covered bot is not asleep, and the other way round", () => {
    const covered = { from: "grok", to: "claude" };
    expect(coveredOf(bot({ covered }))).toEqual(covered);
    expect(asleepOf(bot({ covered }))).toBeNull();
    expect(coveredOf(bot({ asleep }))).toBeNull();
    expect(coveredOf(bot({ covered, status: "working" }))).toBeNull();
  });
});

describe("restTag", () => {
  it("is the short word a list row carries", () => {
    expect(restTag(bot({ asleep: { cli: "grok", until: TODAY_3PM } }), ko, NOW)).toBe("15:00에 풀림");
    expect(restTag(bot({ asleep: { cli: "grok" } }), ko, NOW)).toBe("한도 소진");
    expect(restTag(bot({ covered: { from: "grok", to: "claude" } }), ko, NOW)).toBe("claude로 대체");
    expect(restTag(bot(), ko, NOW)).toBeNull();
  });
});

describe("wokeBots", () => {
  const asleep = (id: string, cli: string) => bot({ id, asleep: { cli, until: TODAY_3PM } });

  it("says nothing the first time it sees a list, even with sleepers in it", () => {
    const { woke, next } = wokeBots(new Map(), [asleep("a", "grok"), asleep("b", "grok")]);
    expect(woke).toEqual([]);
    expect([...next]).toEqual([["a", "grok"], ["b", "grok"]]);
  });

  it("counts the bots of one AI that woke together", () => {
    const prev = new Map([["a", "grok"], ["b", "grok"], ["c", "claude"]]);
    const { woke, next } = wokeBots(prev, [bot({ id: "a" }), bot({ id: "b" }), asleep("c", "claude")]);
    expect(woke).toEqual([{ cli: "grok", n: 2 }]);
    expect([...next]).toEqual([["c", "claude"]]);
  });

  it("does not count a bot that stays asleep, one that left, or one that is only busy or covered", () => {
    const prev = new Map([["gone", "grok"], ["busy", "grok"], ["out", "grok"], ["cov", "grok"], ["still", "grok"]]);
    const { woke } = wokeBots(prev, [
      bot({ id: "busy", status: "working" }),
      bot({ id: "out", status: "exited" }),
      bot({ id: "cov", covered: { from: "grok", to: "claude" } }),
      asleep("still", "grok"),
    ]);
    expect(woke).toEqual([]);
  });

  it("is said once per list: the next list has no sleepers left to wake", () => {
    const first = wokeBots(new Map([["a", "grok"]]), [bot({ id: "a" })]);
    expect(first.woke).toEqual([{ cli: "grok", n: 1 }]);
    expect(wokeBots(first.next, [bot({ id: "a" })]).woke).toEqual([]);
  });

  it("names the API key when a turn runs on one", () => {
    const c = { from: "claude", to: "claude", via_key: "WORK_KEY" };
    expect(coveredLine(c, ko)).toBe("Claude 한도가 차서 Claude API 키로 대신 답하고 있어요.");
    expect(coveredLine(c, en)).toBe("Claude hit its limit, so Claude is answering on an API key");
    expect(restTag(bot({ covered: c }), ko)).toBe("claude(API 키)로 대체");
  });
});
