/**
 * @vitest-environment happy-dom
 */
import { act, useState, type ReactNode, type RefObject } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { api } from "../api";
import type { Steer } from "../deliveryPref";
import { translate } from "../i18n";
import { setPreviewSubject } from "../previewNote";
import { withReply } from "../reply";
import type { AgentInfo } from "../types";
import { attachMarkdown, Composer, type ComposerHandle } from "./Composer";
import { MediaPreview, type Shot, type ShotPick } from "./MediaPreview";

vi.mock("../clipboard", () => ({
  writeClipboardImage: vi.fn(async () => {}),
  canWriteClipboardImage: () => true,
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

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const PATH = "/Users/me/a.png";
const NOTE = "여기 봐";
const bots = [{ id: "a", name: "개발자", status: "idle", cmd: [], cwd: "", routines: [] } as unknown as AgentInfo];

let root: Root | undefined;
let host: HTMLDivElement | undefined;

function device(phone: boolean) {
  window.matchMedia = ((q: string) => ({
    matches: q.includes("hover: none") || q.includes("max-width") ? phone : false,
    media: q,
    addEventListener() {},
    removeEventListener() {},
  })) as never;
}

function mount(node: ReactNode) {
  host = document.createElement("div");
  host.id = "root";
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root?.render(node));
}

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  document.body.innerHTML = "";
  setPreviewSubject(null);
});

const picture = { src: "/a.png", alt: "a.png", kind: "image" as const, path: PATH };

function recordSend(ok = true) {
  return vi.fn(async (_raw: string, _steer: Steer) => ok);
}

function pictured(note: string, path = PATH, name = "a.png") {
  return withReply([note, attachMarkdown({ name, path, image: true })].join("\n\n"), [], { ref: path }, false);
}

function Chat({
  onSend,
  onEdit,
  shots = [picture],
  pick,
  reply,
  composerRef,
}: {
  onSend: (raw: string, steer: Steer) => Promise<boolean>;
  onEdit?: (id: string, raw: string) => Promise<"saved">;
  shots?: Shot[];
  pick?: ShotPick;
  reply?: boolean;
  composerRef?: RefObject<ComposerHandle | null>;
}) {
  const [open, setOpen] = useState(true);
  return (
    <>
      <Composer ref={composerRef} agents={bots} selected="a" selectedKind="agent" placeholder="메시지" onSend={onSend} onEdit={onEdit} />
      {open ? (
        <MediaPreview shots={shots} start={0} pick={pick} reply={reply} onClose={() => setOpen(false)} />
      ) : null}
    </>
  );
}

function typeNote() {
  const box = document.querySelector<HTMLElement>(".composer-input")!;
  act(() => {
    box.textContent = NOTE;
    box.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

async function send(phone: boolean) {
  if (phone) {
    await act(async () => {
      document.querySelector<HTMLButtonElement>("button[type='submit']")!.click();
    });
    return;
  }
  const box = document.querySelector<HTMLElement>(".composer-input")!;
  await act(async () => {
    box.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
  });
}

const quoted = pictured(NOTE);

describe("a picture closes when its note is sent", () => {
  it.each([
    ["phone", true],
    ["desktop", false],
  ] as const)("closes on a %s after the note is taken, and the note still quotes the picture", async (_name, phone) => {
    device(phone);
    const onSend = vi.fn(async () => true);
    mount(<Chat onSend={onSend} />);
    typeNote();
    expect(document.querySelector(".img-preview")).not.toBeNull();
    await send(phone);
    expect(onSend).toHaveBeenCalledWith(quoted, false);
    expect(document.querySelector(".img-preview")).toBeNull();
  });

  it.each([
    ["phone", true],
    ["desktop", false],
  ] as const)("stays open on a %s when the send is refused", async (_name, phone) => {
    device(phone);
    const onSend = vi.fn(async () => false);
    mount(<Chat onSend={onSend} />);
    typeNote();
    await send(phone);
    expect(onSend).toHaveBeenCalledWith(quoted, false);
    expect(document.querySelector(".img-preview")).not.toBeNull();
    expect(document.querySelector(".composer-input")?.textContent).toContain(NOTE);
  });

  it("stays open while the note is only typed, including a phone's return", async () => {
    device(true);
    const onSend = vi.fn(async () => true);
    mount(<Chat onSend={onSend} />);
    typeNote();
    const box = document.querySelector<HTMLElement>(".composer-input")!;
    await act(async () => {
      box.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    });
    expect(onSend).not.toHaveBeenCalled();
    expect(document.querySelector(".img-preview")).not.toBeNull();
  });

  it("stays open on a desktop when the field only has text", () => {
    device(false);
    const onSend = vi.fn(async () => true);
    mount(<Chat onSend={onSend} />);
    typeNote();
    expect(onSend).not.toHaveBeenCalled();
    expect(document.querySelector(".img-preview")).not.toBeNull();
  });

  it("sends only the picture on screen when several were opened", async () => {
    device(false);
    const other = "/Users/me/b.png";
    const onSend = recordSend();
    mount(
      <Chat
        onSend={onSend}
        shots={[picture, { src: "/b.png", alt: "b.png", kind: "image", path: other }]}
      />,
    );
    act(() => document.querySelector<HTMLButtonElement>("[aria-label='다음 이미지']")!.click());
    typeNote();
    await send(false);
    expect(onSend).toHaveBeenCalledWith(pictured(NOTE, other, "b.png"), false);
    expect(onSend.mock.calls[0][0]).not.toContain(PATH);
  });

  it("leaves a video, a bare name, a question's picture, and a page address as a quote", async () => {
    device(false);
    const cases: { shots: Shot[]; pick?: ShotPick; ref: string }[] = [
      { shots: [{ src: "/a.mp4", alt: "a.mp4", kind: "video", path: "/Users/me/a.mp4" }], ref: "/Users/me/a.mp4" },
      { shots: [{ src: "sunset", alt: "노을", kind: "image" }], ref: "노을" },
      {
        shots: [picture],
        pick: { label: "고르기", can: () => true, onPick: () => {} },
        ref: PATH,
      },
      { shots: [{ src: "https://x.example/a.png/view", alt: "view", kind: "image" }], ref: "https://x.example/a.png/view" },
    ];
    for (const next of cases) {
      const onSend = recordSend();
      mount(<Chat onSend={onSend} shots={next.shots} pick={next.pick} />);
      typeNote();
      await send(false);
      expect(onSend).toHaveBeenCalledWith(withReply(NOTE, [], { ref: next.ref }, false), false);
      expect(onSend.mock.calls[0][0]).not.toContain("![");
      act(() => root?.unmount());
      host?.remove();
      root = undefined;
      host = undefined;
    }
  });

  it("attaches a web picture the bubble can draw", async () => {
    device(false);
    const url = "https://x.example/a.png";
    const onSend = recordSend();
    mount(<Chat onSend={onSend} shots={[{ src: url, alt: "a.png", kind: "image" }]} />);
    typeNote();
    await send(false);
    expect(onSend).toHaveBeenCalledWith(pictured(NOTE, url), false);
  });

  it("keeps a spaced, parenthesized, or percent-encoded name as the file to open", async () => {
    device(false);
    const spaced = "/Users/me/사진 (1).png";
    const encoded = "/Users/me/My%20Photo.png";
    const onSend = recordSend();
    mount(<Chat onSend={onSend} shots={[{ src: "/a.png", alt: "사진 (1).png", kind: "image", path: spaced }]} />);
    typeNote();
    await send(false);
    expect(onSend.mock.calls[0][0]).toContain(`![사진 (1).png](<${spaced}>)`);
    act(() => root?.unmount());
    host?.remove();
    root = undefined;
    host = undefined;
    const again = recordSend();
    mount(<Chat onSend={again} shots={[{ src: "/a.png", alt: "My%20Photo.png", kind: "image", path: encoded }]} />);
    typeNote();
    await send(false);
    expect(again.mock.calls[0][0]).toContain(`![My%20Photo.png](${encoded})`);
    expect(again.mock.calls[0][0]).not.toContain("My Photo.png");
  });

  it("does not attach a picture that is already in the draft", async () => {
    device(false);
    vi.spyOn(api, "pathKinds").mockResolvedValue(["file"]);
    const handle = { current: null } as RefObject<ComposerHandle | null>;
    const onSend = recordSend();
    mount(<Chat onSend={onSend} composerRef={handle} />);
    await act(async () => handle.current!.attachPaths([PATH]));
    typeNote();
    await send(false);
    const raw = onSend.mock.calls[0][0];
    expect(raw.split(`![a.png](${PATH})`).length - 1).toBe(1);
    expect(raw.startsWith("[crew reply:")).toBe(true);
  });

  it("sends a command with nothing from the picture", async () => {
    device(false);
    const onSend = vi.fn(async () => true);
    mount(<Chat onSend={onSend} />);
    const box = document.querySelector<HTMLElement>(".composer-input")!;
    act(() => {
      box.textContent = "/compact";
      box.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await send(false);
    expect(onSend).toHaveBeenCalledWith("/compact", false);
  });

  it("puts the typed draft back without the picture when the send is refused", async () => {
    device(false);
    const onSend = vi.fn(async () => false);
    mount(<Chat onSend={onSend} />);
    typeNote();
    await send(false);
    expect(onSend).toHaveBeenCalledWith(quoted, false);
    expect(document.querySelector(".composer-input")?.textContent).toContain(NOTE);
    expect(document.querySelector(".composer-input")?.textContent).not.toContain("![");
    expect(document.querySelector(".attach-photos, .attach-chip")).toBeNull();
    expect(document.querySelector(".img-preview")).not.toBeNull();
  });

  it("does not add the picture again when a sent note is edited", async () => {
    device(false);
    const handle = { current: null } as RefObject<ComposerHandle | null>;
    const onEdit = vi.fn(async (_id: string, _raw: string) => "saved" as const);
    mount(<Chat onSend={async () => true} onEdit={onEdit} composerRef={handle} />);
    const body = pictured(NOTE);
    await act(async () => handle.current!.edit("m1", body, []));
    await send(false);
    expect(onEdit).toHaveBeenCalledWith("m1", body);
    const edited = onEdit.mock.calls[0][1];
    expect(edited.split(`![a.png](${PATH})`).length - 1).toBe(1);
  });

  it("does not attach a thumbnail that has no chat bar", async () => {
    device(false);
    const onSend = vi.fn(async () => true);
    mount(<Chat onSend={onSend} reply={false} />);
    typeNote();
    await send(false);
    expect(onSend).toHaveBeenCalledWith(NOTE, false);
  });
});
