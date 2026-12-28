/**
 * @vitest-environment happy-dom
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { api } from "./api";
import type { PathKind } from "./dropAttach";
import type { AgentInfo, ChatMessage } from "./types";
import { chatAlbum, mediaKey, peekAlbum, PictureAlbumProvider, placeInAlbum, rememberLocalSpelling, usePictureAlbum } from "./pictureAlbum";
import type { Album } from "./pictureAlbum";
import type { Shot } from "./components/MediaPreview";

vi.mock("./transport", async (real) => ({
  ...(await real<typeof import("./transport")>()),
  fileSrc: (path: string) => `asset://localhost${path}`,
}));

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

  it("steps onto the written name when that file is the one the bubble shows", () => {
    const album = chatAlbum(
      [msg({ id: "b", text: "![하나](/tmp/a%20b.png)\n\n![둘](/tmp/c.png)" })],
      none,
    );
    rememberLocalSpelling("/tmp/a%20b.png", "/tmp/a%20b.png");
    const local: Shot[] = [
      { src: "asset://localhost/tmp/a%20b.png", alt: "", kind: "image", path: "/tmp/a%20b.png" },
    ];
    const placed = placeInAlbum(album, mediaKey("b", 0), local, 0, 0);
    expect(placed.shots.map((shot) => shot.path)).toEqual(["/tmp/a%20b.png", "/tmp/c.png"]);
    expect(placed.shots.map((shot) => shot.src)).toEqual([
      "asset://localhost/tmp/a%20b.png",
      "asset://localhost/tmp/c.png",
    ]);
    expect(placed.index).toBe(0);
  });

  it("keeps the spelled space when no file is named with %20", () => {
    const album = chatAlbum([msg({ id: "b", text: "![하나](/tmp/gap%20name.png)" })], none);
    rememberLocalSpelling("/tmp/gap%20name.png", "/tmp/gap name.png");
    const local: Shot[] = [
      { src: "asset://localhost/tmp/gap name.png", alt: "", kind: "image", path: "/tmp/gap name.png" },
    ];
    const placed = placeInAlbum(album, mediaKey("b", 0), local, 0, 0);
    expect(placed.shots.map((shot) => shot.path)).toEqual(["/tmp/gap name.png"]);
  });
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

describe("the album picks the same spelling the bubble shows", () => {
  let root: Root | undefined;
  let host: HTMLDivElement | undefined;

  afterEach(() => {
    act(() => root?.unmount());
    host?.remove();
    root = undefined;
    host = undefined;
    vi.restoreAllMocks();
  });

  async function shownPaths(text: string, kinds: PathKind[]): Promise<(string | undefined)[]> {
    vi.spyOn(api, "pathKinds").mockResolvedValue(kinds);
    const album = chatAlbum(
      [
        msg({ id: "on", text: "![옆](/tmp/c.png)" }),
        msg({ id: "off", text }),
      ],
      none,
    );
    const sink: { current: Album | null } = { current: null };
    function Read() {
      sink.current = usePictureAlbum();
      return null;
    }
    host = document.createElement("div");
    document.body.appendChild(host);
    root = createRoot(host);
    await act(async () => {
      root!.render(
        <PictureAlbumProvider album={album}>
          <Read />
        </PictureAlbumProvider>,
      );
    });
    return sink.current?.shots.map((shot) => shot.path) ?? [];
  }

  it("uses the written name for a picture that is not on screen", async () => {
    expect(await shownPaths("![하나](/tmp/off%20screen.png)", ["file"])).toEqual([
      "/tmp/c.png",
      "/tmp/off%20screen.png",
    ]);
  });

  it("uses the spelled space when that written name is not a file", async () => {
    expect(await shownPaths("![하나](/tmp/off%20missing.png)", ["missing"])).toEqual([
      "/tmp/c.png",
      "/tmp/off missing.png",
    ]);
  });
});
