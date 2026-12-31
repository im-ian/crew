import { describe, expect, it } from "vitest";
import { enterOnWaiting, stepQueuePick, waitingAnswer, waitingEdit, waitingIds } from "./queuePick";
import { makeT, type TFn } from "./i18n";

const ids = ["a", "b", "c"];

describe("waitingIds", () => {
  it("keeps user lines that are still waiting, oldest first", () => {
    expect(
      waitingIds([
        { id: "a", role: "user", queued: true },
        { id: "b", role: "assistant", queued: true },
        { id: "c", role: "user" },
        { id: "d", role: "user", queued: true },
      ]),
    ).toEqual(["a", "d"]);
  });
});

describe("stepQueuePick", () => {
  it("starts at the newest and walks toward the older ones", () => {
    expect(stepQueuePick(ids, null, "prev")).toBe("c");
    expect(stepQueuePick(ids, "c", "prev")).toBe("b");
    expect(stepQueuePick(ids, "b", "prev")).toBe("a");
    expect(stepQueuePick(ids, "a", "prev")).toBe("a");
  });

  it("walks back toward the newest and clears past it", () => {
    expect(stepQueuePick(ids, "a", "next")).toBe("b");
    expect(stepQueuePick(ids, "b", "next")).toBe("c");
    expect(stepQueuePick(ids, "c", "next")).toBeNull();
    expect(stepQueuePick(ids, null, "next")).toBeNull();
  });

  it("treats a line that already left as no selection", () => {
    expect(stepQueuePick(ids, "gone", "prev")).toBe("c");
    expect(stepQueuePick(ids, "gone", "next")).toBeNull();
    expect(stepQueuePick([], "a", "prev")).toBeNull();
  });
});

describe("waitingEdit", () => {
  const t = ((key: string) => (key === "thread.you" ? "나" : key)) as TFn;

  it("opens the body and keeps a reply quote", () => {
    const text = "[crew reply:m1 from:bot-a]\n앞서 한 말\n\n고친 문장";
    expect(waitingEdit(text, [{ id: "bot-a", name: "에이" } as never], t)).toEqual({
      body: "고친 문장",
      forwards: [],
      replies: [{ id: "m1", from: "bot-a", who: "에이", text: "앞서 한 말" }],
    });
  });

  it("names the user's own quoted line by the name they set", () => {
    const text = "[crew reply:m2 from:user]\n내가 한 말\n\n고친 문장";
    expect(waitingEdit(text, [], makeT("ko")).replies[0]?.who).toBe("나");
    expect(waitingEdit(text, [], makeT("ko", "민수")).replies[0]?.who).toBe("민수");
  });

  it("leaves a line with no quote as its own text", () => {
    expect(waitingEdit("그냥", [], t)).toEqual({ body: "그냥", forwards: [], replies: [] });
  });
});

describe("waitingEdit of several quotes", () => {
  it("opens them all, dragged words as dragged words", () => {
    const t = makeT("ko", "나", false) as TFn;
    const text = "[crew reply:m1 from:user part]\n가\n\n나\n[/crew reply]\n[crew reply:pic-1 from:picture]\n/a.png\n\n고친 문장";
    expect(waitingEdit(text, [], t)).toEqual({
      body: "고친 문장",
      forwards: [],
      replies: [
        { id: "m1", from: "user", who: "나", text: "가\n\n나", partial: true },
        { id: "pic-1", from: "picture", who: "", text: "/a.png" },
      ],
    });
  });
});

describe("waitingEdit of a reply to a picture", () => {
  it("opens it with the picture's quote on it, to be sent as it was", () => {
    const t = makeT("ko", "나", false) as TFn;
    const text = "[crew reply:pic-1 from:picture]\n/Users/me/a.png\n\n여기 고쳐 줘";
    expect(waitingEdit(text, [], t)).toEqual({
      body: "여기 고쳐 줘",
      forwards: [],
      replies: [{ id: "pic-1", from: "picture", who: "", text: "/Users/me/a.png" }],
    });
  });
});

describe("what Enter does in an empty box while lines wait", () => {
  const lines = [
    { id: "a", role: "user", queued: true },
    { id: "r1", role: "user", queued: true, answer: true },
    { id: "b", role: "user", queued: true },
    { id: "r2", role: "user", queued: true, answer: true },
    { id: "done", role: "user", answer: true },
    { id: "bot", role: "assistant", queued: true, answer: true },
  ];

  it("finds the newest card answer still waiting", () => {
    expect(waitingAnswer(lines)).toBe("r2");
    expect(waitingAnswer(lines.slice(0, 3))).toBe("r1");
    expect(waitingAnswer([lines[0], lines[4], lines[5]])).toBeNull();
    expect(waitingAnswer([])).toBeNull();
  });

  it("sends the newest waiting card answer when nothing is picked", () => {
    expect(enterOnWaiting(lines, null)).toEqual({ act: "send", id: "r2" });
  });

  it("leaves Enter alone when only ordinary lines wait", () => {
    expect(enterOnWaiting([lines[0], lines[2]], null)).toBeNull();
  });

  it("sends a picked card answer, whose words are the card's, and edits any other line", () => {
    expect(enterOnWaiting(lines, "r1")).toEqual({ act: "send", id: "r1" });
    expect(enterOnWaiting(lines, "a")).toEqual({ act: "edit", id: "a" });
    expect(enterOnWaiting(lines.slice(0, 1), "a")).toEqual({ act: "edit", id: "a" });
  });
});
