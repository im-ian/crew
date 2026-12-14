/**
 * @vitest-environment happy-dom
 */
import { describe, expect, it } from "vitest";
import type { AgentInfo, ChatMessage } from "./types";
import { chatAlbum, peekAlbum, placeInAlbum } from "./pictureAlbum";
import type { Shot } from "./components/MediaPreview";

function msg(partial: Partial<ChatMessage> & Pick<ChatMessage, "id" | "text">): ChatMessage {
  return { role: "assistant", from: "bot", ts: 1, ...partial };
}

const none = { agents: [] as AgentInfo[], current: null, sideNotes: false };

describe("chat album", () => {
  it("lists pictures in message order, media blocks before the words, and skips video", () => {
    const album = chatAlbum(
      [
        msg({
          id: "u",
          role: "user",
          from: "user",
          text: "![](https://example.com/a.png)",
        }),
        msg({
          id: "b",
          text: "hello ![](https://example.com/c.png) there\n\n![](https://example.com/d.png)\n\n[v](https://example.com/v.mp4 \"video\")",
        }),
      ],
      none,
    );
    expect(album.shots.map((shot) => shot.src)).toEqual([
      "https://example.com/a.png",
      "https://example.com/d.png",
      "https://example.com/c.png",
    ]);
  });

  it("leaves a side-chat note out of the open conversation, and keeps a room note", () => {
    const note = msg({
      id: "n",
      role: "system",
      from: "bot-a",
      kind: "received",
      text: "![](https://example.com/n.png)",
    });
    const agents = [{ id: "bot-a" } as AgentInfo];
    expect(chatAlbum([note], { agents, current: null, sideNotes: true }).shots).toHaveLength(0);
    expect(chatAlbum([note], { agents, current: null, sideNotes: false }).shots).toHaveLength(1);
    const room = msg({
      id: "r",
      role: "system",
      from: "#room",
      kind: "received",
      text: "![](https://example.com/r.png)",
    });
    expect(chatAlbum([room], { agents: [], current: null, sideNotes: true }).shots.map((s) => s.src)).toEqual([
      "https://example.com/r.png",
    ]);
  });

  it("keeps the side chat in paragraph order", () => {
    const row = msg({
      id: "p",
      text: "hello ![](https://example.com/c.png) there\n\n![](https://example.com/d.png)",
    });
    const album = peekAlbum([row], () => undefined);
    expect(album.shots.map((shot) => shot.src)).toEqual([
      "https://example.com/c.png",
      "https://example.com/d.png",
    ]);
  });

  it("falls back to the bubble's own pictures when the click is not in the album", () => {
    const local: Shot[] = [{ src: "https://example.com/only.png", alt: "", kind: "image" }];
    const album = chatAlbum([msg({ id: "a", text: "![](https://example.com/a.png)" })], none);
    expect(placeInAlbum(album, "missing", local, 0, 0).shots).toBe(local);
    expect(placeInAlbum(null, "a\0media-0", local, 0, 0).shots).toBe(local);
  });
});
